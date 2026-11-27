use std::collections::BTreeMap;
use std::time::Instant;

use serde_json::{json, Value};
use super::transport;
use crate::execution::ReasoningMode;

use crate::adapters::{compute_stream_timing, AdapterCallError};
use crate::models::{
    CanonicalProbeRequest, CanonicalTrace, EphemeralEndpointConfig, NormalizedToolCall, TokenUsage,
};

fn build_messages_url(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.ends_with("/messages") {
        trimmed.to_string()
    } else if trimmed.ends_with("/v1") {
        format!("{}/messages", trimmed)
    } else {
        format!("{}/v1/messages", trimmed)
    }
}

pub async fn run_probe(
    client: &reqwest::Client,
    endpoint: &EphemeralEndpointConfig,
    probe: &CanonicalProbeRequest,
) -> Result<CanonicalTrace, AdapterCallError> {
    let plan=transport::plan(endpoint,probe)?;
    let enable_thinking=plan.reasoning_mode==ReasoningMode::Enabled;
    let url = build_messages_url(&endpoint.base_url);

    let user_content = if let Some(b64) = &probe.image_png_base64 {
        json!([
            {
                "type": "image",
                "source": {
                    "type": "base64",
                    "media_type": "image/png",
                    "data": b64
                }
            },
            {
                "type": "text",
                "text": probe.user_prompt
            }
        ])
    } else {
        json!(probe.user_prompt)
    };

    let budget = plan.native_thinking_budget(probe);

    let mut body = json!({
        "model": endpoint.model_id,
        "max_tokens": plan.output_tokens,
        "messages": [
            { "role": "user", "content": user_content }
        ],
        "stream": true,
    });

    if enable_thinking {
        body["temperature"] = json!(1.0);
        body["thinking"] = json!({
            "type": "enabled",
            "budget_tokens": budget
        });
    } else {
        body["thinking"]=json!({"type":"disabled"});
        if !plan.omit_optional {body["temperature"] = json!(probe.temperature);}
    }

    if let Some(sys) = &probe.system_prompt {
        body["system"] = json!(sys);
    }

    if !probe.tools.is_empty() {
        let tools_json: Vec<Value> = probe
            .tools
            .iter()
            .map(|t| {
                json!({
                    "name": t.name,
                    "description": t.description,
                    "input_schema": t.parameters_schema
                })
            })
            .collect();
        body["tools"] = json!(tools_json);
    }

    let started = Instant::now();
    let mut req = client
        .post(&url)
        .header("anthropic-version", "2023-06-01")
        .json(&body);

    if !endpoint.api_key.0.trim().is_empty() {
        req = req.header("x-api-key", endpoint.api_key.0.trim());
    }

    let (resp,diagnostics)=transport::send(req,&body,&plan).await?;

    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_lowercase();

    if !content_type.contains("event-stream") && content_type.contains("json") {
        let val=transport::read_json(resp,&diagnostics).await?;
        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        return Ok(transport::json_trace(parse_non_stream_anthropic(&val, elapsed_ms),diagnostics,&val,started));
    }

    let mut stream = transport::EventStream::new(resp,diagnostics);
    let mut ttft_ms = 0.0;
    let mut chunk_times: Vec<f64> = Vec::new();
    let mut text_out = String::new();
    let mut thinking_out = String::new();
    let mut has_native_thinking = false;
    let mut finish_reason: Option<String> = None;
    let mut usage = TokenUsage::default();
    let mut tool_blocks: BTreeMap<usize, (String, String)> = BTreeMap::new();

    while let Some(val) = stream.next().await {
        let now_ms = started.elapsed().as_secs_f64() * 1000.0;

            let ev_type = val.get("type").and_then(|t| t.as_str()).unwrap_or("");
            match ev_type {
                "message_start" => {
                    if let Some(inp) = val
                        .get("message")
                        .and_then(|m| m.get("usage"))
                        .and_then(|u| u.get("input_tokens"))
                        .and_then(|v| v.as_u64())
                    {
                        usage.input_tokens = Some(inp as u32);
                    }
                }
                "content_block_start" => {
                    let idx = val.get("index").and_then(|i| i.as_u64()).unwrap_or(0) as usize;
                    if let Some(cb) = val.get("content_block") {
                        match cb.get("type").and_then(|t| t.as_str()) {
                            Some("thinking") => {
                                has_native_thinking = true;
                            }
                            Some("tool_use") => {
                                let name = cb
                                    .get("name")
                                    .and_then(|n| n.as_str())
                                    .unwrap_or("")
                                    .to_string();
                                let mut initial_args = String::new();
                                if let Some(inp) = cb.get("input") {
                                    if inp.is_object()
                                        && !inp.as_object().map(|o| o.is_empty()).unwrap_or(true)
                                    {
                                        initial_args = inp.to_string();
                                    }
                                }
                                tool_blocks.insert(idx, (name, initial_args));
                            }
                            _ => {}
                        }
                    }
                }
                "content_block_delta" => {
                    let idx = val.get("index").and_then(|i| i.as_u64()).unwrap_or(0) as usize;
                    if let Some(delta) = val.get("delta") {
                        let dtype = delta.get("type").and_then(|t| t.as_str()).unwrap_or("");
                        let mut emitted = false;
                        match dtype {
                            "text_delta" => {
                                if let Some(txt) = delta.get("text").and_then(|t| t.as_str()) {
                                    if !txt.is_empty() {
                                        text_out.push_str(txt);
                                        emitted = true;
                                    }
                                }
                            }
                            "thinking_delta" => {
                                if let Some(th) = delta.get("thinking").and_then(|t| t.as_str()) {
                                    if !th.is_empty() {
                                        has_native_thinking = true;
                                        thinking_out.push_str(th);
                                        emitted = true;
                                    }
                                }
                            }
                            "input_json_delta" => {
                                if let Some(pj) = delta.get("partial_json").and_then(|t| t.as_str())
                                {
                                    if !pj.is_empty() {
                                        tool_blocks.entry(idx).or_default().1.push_str(pj);
                                        emitted = true;
                                    }
                                }
                            }
                            _ => {}
                        }
                        if emitted {
                            if ttft_ms == 0.0 {
                                ttft_ms = now_ms;
                            }
                            chunk_times.push(now_ms);
                        }
                    }
                }
                "message_delta" => {
                    if let Some(sr) = val
                        .get("delta")
                        .and_then(|d| d.get("stop_reason"))
                        .and_then(|s| s.as_str())
                    {
                        finish_reason = Some(sr.to_string());
                    }
                    if let Some(out) = val
                        .get("usage")
                        .and_then(|u| u.get("output_tokens"))
                        .and_then(|v| v.as_u64())
                    {
                        usage.output_tokens = Some(out as u32);
                    }
                }
                _ => {}
            }
    }

    let total_ms = started.elapsed().as_secs_f64() * 1000.0;
    let chars = text_out.chars().count() + thinking_out.chars().count();
    let timing = compute_stream_timing(ttft_ms, total_ms, &chunk_times, chars);

    let tool_calls = tool_blocks
        .into_values()
        .filter(|(name, _)| !name.is_empty())
        .map(|(name, arguments_raw)| {
            let clean_raw = if arguments_raw.trim().is_empty() {
                "{}".to_string()
            } else {
                arguments_raw
            };
            let arguments_json = serde_json::from_str::<Value>(&clean_raw).ok();
            NormalizedToolCall {
                name,
                arguments_raw: clean_raw,
                arguments_json,
            }
        })
        .collect();

    Ok(stream.complete(CanonicalTrace {
        streamed: true,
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
        diagnostics:Default::default(),
    }))
}

fn parse_non_stream_anthropic(val: &Value, elapsed_ms: f64) -> CanonicalTrace {
    let mut text_out = String::new();
    let mut thinking_out = String::new();
    let mut has_native_thinking = false;
    let mut tool_calls = Vec::new();
    let mut usage = TokenUsage::default();

    if let Some(u) = val.get("usage") {
        usage.input_tokens = u.get("input_tokens").and_then(|v| v.as_u64()).map(|v| v as u32);
        usage.output_tokens = u.get("output_tokens").and_then(|v| v.as_u64()).map(|v| v as u32);
    }

    if let Some(arr) = val.get("content").and_then(|c| c.as_array()) {
        for block in arr {
            match block.get("type").and_then(|t| t.as_str()) {
                Some("text") => {
                    if let Some(t) = block.get("text").and_then(|v| v.as_str()) {
                        text_out.push_str(t);
                    }
                }
                Some("thinking") => {
                    has_native_thinking = true;
                    if let Some(t) = block.get("thinking").and_then(|v| v.as_str()) {
                        thinking_out.push_str(t);
                    }
                }
                Some("tool_use") => {
                    let name = block
                        .get("name")
                        .and_then(|n| n.as_str())
                        .unwrap_or("")
                        .to_string();
                    let inp = block.get("input").cloned().unwrap_or_else(|| json!({}));
                    tool_calls.push(NormalizedToolCall {
                        name,
                        arguments_raw: inp.to_string(),
                        arguments_json: Some(inp),
                    });
                }
                _ => {}
            }
        }
    }

    let finish_reason = val
        .get("stop_reason")
        .and_then(|s| s.as_str())
        .map(|s| s.to_string());
    let chars = text_out.chars().count() + thinking_out.chars().count();
    let timing = compute_stream_timing(elapsed_ms, elapsed_ms, &[elapsed_ms], chars);

    CanonicalTrace {
        streamed: false,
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
        diagnostics:Default::default(),
    }
}
