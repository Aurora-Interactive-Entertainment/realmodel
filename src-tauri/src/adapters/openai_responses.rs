use std::collections::BTreeMap;
use std::time::Instant;

use futures_util::StreamExt;
use serde_json::{json, Value};

use crate::adapters::{compute_stream_timing, is_retryable_status, AdapterCallError};
use crate::models::{
    CanonicalProbeRequest, CanonicalTrace, EphemeralEndpointConfig, NormalizedToolCall, TokenUsage,
};

fn build_responses_url(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.ends_with("/responses") {
        trimmed.to_string()
    } else if trimmed.ends_with("/v1") {
        format!("{}/responses", trimmed)
    } else {
        format!("{}/v1/responses", trimmed)
    }
}

pub async fn run_probe(
    client: &reqwest::Client,
    endpoint: &EphemeralEndpointConfig,
    probe: &CanonicalProbeRequest,
) -> Result<CanonicalTrace, AdapterCallError> {
    match run_responses_inner(client, endpoint, probe, true).await {
        Ok(t) => Ok(t),
        Err(e) if matches!(e.status, Some(400 | 422)) => {
            run_responses_inner(client, endpoint, probe, false).await
        }
        Err(e) => Err(e),
    }
}

async fn run_responses_inner(
    client: &reqwest::Client,
    endpoint: &EphemeralEndpointConfig,
    probe: &CanonicalProbeRequest,
    with_optional_params: bool,
) -> Result<CanonicalTrace, AdapterCallError> {
    let url = build_responses_url(&endpoint.base_url);

    let input_val = if let Some(b64) = &probe.image_png_base64 {
        json!([
            {
                "role": "user",
                "content": [
                    { "type": "input_text", "text": probe.user_prompt },
                    { "type": "input_image", "image_url": format!("data:image/png;base64,{}", b64) }
                ]
            }
        ])
    } else {
        json!(probe.user_prompt)
    };

    let mut body = json!({
        "model": endpoint.model_id,
        "input": input_val,
        "max_output_tokens": probe.max_tokens,
        "stream": true,
    });

    if let Some(sys) = &probe.system_prompt {
        body["instructions"] = json!(sys);
    }
    if with_optional_params {
        body["temperature"] = json!(probe.temperature);
        if probe.thinking_budget.is_some() {
            body["reasoning"] = json!({ "effort": "medium", "summary": "auto" });
        }
    }
    if !probe.tools.is_empty() {
        let tools_json: Vec<Value> = probe
            .tools
            .iter()
            .map(|t| {
                json!({
                    "type": "function",
                    "name": t.name,
                    "description": t.description,
                    "parameters": t.parameters_schema
                })
            })
            .collect();
        body["tools"] = json!(tools_json);
    }

    let started = Instant::now();
    let mut req = client.post(&url).json(&body);
    if !endpoint.api_key.0.trim().is_empty() {
        req = req.bearer_auth(endpoint.api_key.0.trim());
    }

    let resp = req.send().await.map_err(|e| AdapterCallError {
        status: None,
        retryable: e.is_timeout() || e.is_connect(),
        message: format!("网络请求异常: {}", e),
    })?;

    let status = resp.status();
    if !status.is_success() {
        let code = status.as_u16();
        let err_body = resp.text().await.unwrap_or_default();
        return Err(AdapterCallError {
            status: Some(code),
            retryable: is_retryable_status(code),
            message: format!(
                "HTTP {}: {}",
                code,
                err_body.chars().take(240).collect::<String>()
            ),
        });
    }

    let mut stream = resp.bytes_stream();
    let mut buffer = String::new();
    let mut ttft_ms = 0.0;
    let mut chunk_times: Vec<f64> = Vec::new();
    let mut text_out = String::new();
    let mut thinking_out = String::new();
    let mut has_native_thinking = false;
    let mut usage = TokenUsage::default();
    let mut finish_reason: Option<String> = None;
    let mut fn_calls: BTreeMap<String, (String, String)> = BTreeMap::new();

    while let Some(chunk_res) = stream.next().await {
        let bytes = chunk_res.map_err(|e| AdapterCallError {
            status: None,
            retryable: true,
            message: format!("读取流中断: {}", e),
        })?;
        let now_ms = started.elapsed().as_secs_f64() * 1000.0;
        buffer.push_str(&String::from_utf8_lossy(&bytes));

        while let Some(pos) = buffer.find('\n') {
            let line = buffer[..pos].trim().to_string();
            buffer.drain(..=pos);
            if !line.starts_with("data:") {
                continue;
            }
            let payload = line["data:".len()..].trim();
            if payload == "[DONE]" || payload.is_empty() {
                continue;
            }
            let Ok(val) = serde_json::from_str::<Value>(payload) else {
                continue;
            };

            let ev_type = val.get("type").and_then(|t| t.as_str()).unwrap_or("");
            match ev_type {
                "response.output_text.delta" => {
                    if let Some(d) = val.get("delta").and_then(|v| v.as_str()) {
                        if !d.is_empty() {
                            text_out.push_str(d);
                            if ttft_ms == 0.0 {
                                ttft_ms = now_ms;
                            }
                            chunk_times.push(now_ms);
                        }
                    }
                }
                "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                    if let Some(d) = val.get("delta").and_then(|v| v.as_str()) {
                        if !d.is_empty() {
                            has_native_thinking = true;
                            thinking_out.push_str(d);
                            if ttft_ms == 0.0 {
                                ttft_ms = now_ms;
                            }
                            chunk_times.push(now_ms);
                        }
                    }
                }
                "response.output_item.added" => {
                    if let Some(item) = val.get("item") {
                        if item.get("type").and_then(|t| t.as_str()) == Some("function_call") {
                            let id = item
                                .get("id")
                                .and_then(|v| v.as_str())
                                .unwrap_or("call_0")
                                .to_string();
                            let name = item
                                .get("name")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string();
                            fn_calls.entry(id).or_default().0 = name;
                        }
                    }
                }
                "response.function_call_arguments.delta" => {
                    let id = val
                        .get("item_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("call_0")
                        .to_string();
                    if let Some(d) = val.get("delta").and_then(|v| v.as_str()) {
                        fn_calls.entry(id).or_default().1.push_str(d);
                        if ttft_ms == 0.0 {
                            ttft_ms = now_ms;
                        }
                        chunk_times.push(now_ms);
                    }
                }
                "response.completed" => {
                    if let Some(resp_obj) = val.get("response") {
                        finish_reason = resp_obj
                            .get("status")
                            .and_then(|s| s.as_str())
                            .map(|s| s.to_string());
                        if let Some(u) = resp_obj.get("usage") {
                            usage.input_tokens =
                                u.get("input_tokens").and_then(|v| v.as_u64()).map(|v| v as u32);
                            usage.output_tokens =
                                u.get("output_tokens").and_then(|v| v.as_u64()).map(|v| v as u32);
                            if let Some(rt) = u
                                .get("output_tokens_details")
                                .and_then(|d| d.get("reasoning_tokens"))
                                .and_then(|v| v.as_u64())
                            {
                                usage.reasoning_tokens = Some(rt as u32);
                                if rt > 0 {
                                    has_native_thinking = true;
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    let total_ms = started.elapsed().as_secs_f64() * 1000.0;
    let chars = text_out.chars().count() + thinking_out.chars().count();
    let timing = compute_stream_timing(ttft_ms, total_ms, &chunk_times, chars);

    let tool_calls = fn_calls
        .into_values()
        .filter(|(name, args)| !name.is_empty() || !args.is_empty())
        .map(|(name, arguments_raw)| {
            let arguments_json = serde_json::from_str::<Value>(&arguments_raw).ok();
            NormalizedToolCall {
                name,
                arguments_raw,
                arguments_json,
            }
        })
        .collect();

    Ok(CanonicalTrace {
        text: text_out,
        thinking_text: if thinking_out.is_empty() {
            None
        } else {
            Some(thinking_out)
        },
        has_native_thinking_block: has_native_thinking,
        has_faked_think_tag: false,
        tool_calls,
        logprobs: Vec::new(),
        usage,
        timing,
        finish_reason,
        error: None,
    })
}
