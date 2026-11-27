use std::collections::BTreeMap;
use std::time::Instant;

use serde_json::{json, Value};
use super::transport;
use crate::execution::{ApiDialect,ReasoningMode};

use crate::adapters::{compute_stream_timing, AdapterCallError};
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
    let plan=transport::plan(endpoint,probe)?;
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
        "max_output_tokens": plan.output_tokens,
        "stream": true,
        "store": false,
    });

    if let Some(sys) = &probe.system_prompt {
        body["instructions"] = json!(sys);
    }
    if !plan.omit_optional {
        if !(plan.dialect==ApiDialect::DeepSeek && plan.reasoning_mode==ReasoningMode::Enabled) {
            body["temperature"] = json!(probe.temperature);
        }
        if probe.request_logprobs && probe.tools.is_empty() {
            // 原生 DeepSeek 不接受 include；兼容网关继续使用其已接受的 OpenAI 请求约定。
            if !crate::execution::is_native_deepseek(endpoint) {body["include"] = json!(["message.output_text.logprobs"]);}
            body["top_logprobs"] = json!(5);
        }
    }
    match plan.reasoning_mode {
        ReasoningMode::Enabled=>body["reasoning"]=json!({"effort":plan.sampling.reasoning_effort.as_str(),"summary":"auto"}),
        ReasoningMode::Disabled=>body["reasoning"]=json!({"effort":"none"}),
        ReasoningMode::ProviderDefault=>{}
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

    let (resp,diagnostics)=transport::send(req,&body,&plan).await?;
    let mut stream = transport::EventStream::new(resp,diagnostics);
    let mut ttft_ms = 0.0;
    let mut chunk_times: Vec<f64> = Vec::new();
    let mut thinking_out = String::new();
    let mut has_native_thinking = false;
    let mut usage = TokenUsage::default();
    let mut output=super::response_content::ResponseContent::default();
    let mut finish_reason: Option<String> = None;
    let mut fn_calls: BTreeMap<String, (String, String)> = BTreeMap::new();

    while let Some(val) = stream.next().await {
        let now_ms = started.elapsed().as_secs_f64() * 1000.0;
        output.consume(&val);

            let ev_type = val.get("type").and_then(|t| t.as_str()).unwrap_or("");
            match ev_type {
                "response.output_text.delta" => {
                    if let Some(d) = val.get("delta").and_then(|v| v.as_str()) {
                        if !d.is_empty() {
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
                "response.output_item.done"=>collect_complete_call(&val["item"],&mut fn_calls),
                "response.completed" | "response.incomplete" | "response.failed" => {
                    if let Some(resp_obj) = val.get("response") {
                        if let Some(items)=resp_obj["output"].as_array() {for item in items {collect_complete_call(item,&mut fn_calls);}}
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
                            }
                        }
                    }
                }
                _ => {}
            }
    }

    let total_ms = started.elapsed().as_secs_f64() * 1000.0;
    let (text_out,logprobs,probability_diagnostics)=output.finish(probe.request_logprobs && !plan.omit_optional);
    let chars = text_out.chars().count() + thinking_out.chars().count();
    let timing = compute_stream_timing(ttft_ms, total_ms, &chunk_times, chars);
    stream.diagnostics.logprobs=Some(probability_diagnostics);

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
        logprobs,
        usage,
        timing,
        finish_reason,
        error: None,
        diagnostics:Default::default(),
    }))
}

fn collect_complete_call(item:&Value,calls:&mut BTreeMap<String,(String,String)>) {
    if item["type"]!="function_call" {return;}
    if let (Some(name),Some(arguments))=(item["name"].as_str(),item["arguments"].as_str()) {
        calls.insert(item["id"].as_str().unwrap_or("call_0").into(),(name.into(),arguments.into()));
    }
}
