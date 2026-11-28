use std::collections::BTreeMap;
use std::time::Instant;

use serde_json::{json, Value};
use super::transport;
use crate::execution::{ApiDialect,ReasoningMode};

use crate::adapters::{compute_stream_timing, AdapterCallError};
use crate::models::{
    CanonicalProbeRequest, CanonicalTrace, EphemeralEndpointConfig, NormalizedToolCall,
    TokenCandidateProb, TokenLogprobStep, TokenUsage,
};

fn build_chat_url(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.ends_with("/chat/completions") {
        trimmed.to_string()
    } else if trimmed.ends_with("/v1") || trimmed.ends_with("/v2") || trimmed.ends_with("/v3") || trimmed.ends_with("/v4") {
        format!("{}/chat/completions", trimmed)
    } else {
        format!("{}/v1/chat/completions", trimmed)
    }
}

pub async fn run_probe(
    client: &reqwest::Client,
    endpoint: &EphemeralEndpointConfig,
    probe: &CanonicalProbeRequest,
) -> Result<CanonicalTrace, AdapterCallError> {
    let plan=transport::plan(endpoint,probe)?;
    let url = build_chat_url(&endpoint.base_url);
    let mut messages: Vec<Value> = Vec::new();
    if let Some(sys) = &probe.system_prompt {
        messages.push(json!({ "role": "system", "content": sys }));
    }

    if let Some(b64) = &probe.image_png_base64 {
        messages.push(json!({
            "role": "user",
            "content": [
                { "type": "text", "text": probe.user_prompt },
                {
                    "type": "image_url",
                    "image_url": { "url": format!("data:image/png;base64,{}", b64) }
                }
            ]
        }));
    } else {
        messages.push(json!({ "role": "user", "content": probe.user_prompt }));
    }

    let mut body = json!({
        "model": endpoint.model_id,
        "messages": messages,
        "stream": true,
    });
    body[if matches!(plan.dialect,ApiDialect::DeepSeek|ApiDialect::LegacyChat) { "max_tokens" } else { "max_completion_tokens" }] = json!(plan.output_tokens);
    if plan.dialect==ApiDialect::DeepSeek {
        body["thinking"]=json!({"type":if plan.reasoning_mode==ReasoningMode::Disabled {"disabled"} else {"enabled"}});
    }
    match plan.reasoning_mode {
        ReasoningMode::Enabled=>body["reasoning_effort"]=json!(plan.sampling.reasoning_effort.as_str()),
        ReasoningMode::Disabled if plan.dialect!=ApiDialect::DeepSeek=>body["reasoning_effort"]=json!("none"),
        _=>{}
    }
    if !plan.omit_optional && !(plan.dialect==ApiDialect::DeepSeek && plan.reasoning_mode==ReasoningMode::Enabled) {
        body["temperature"] = json!(probe.temperature);
    }
    if !plan.omit_optional {
        body["stream_options"] = json!({ "include_usage": true });
    }
    if !plan.omit_optional && probe.request_logprobs && probe.tools.is_empty() {
        body["logprobs"] = json!(true);
        body["top_logprobs"] = json!(5);
    }
    if !probe.tools.is_empty() {
        let tools_json: Vec<Value> = probe
            .tools
            .iter()
            .map(|t| {
                json!({
                    "type": "function",
                    "function": {
                        "name": t.name,
                        "description": t.description,
                        "parameters": t.parameters_schema
                    }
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

    let (resp,mut diagnostics)=transport::send(req,&body,&plan).await?;

    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_lowercase();

    // Non-SSE fallback (pseudo-stream or plain JSON response)
    if !content_type.contains("event-stream") && content_type.contains("json") {
        let raw_json=transport::read_json(resp,&diagnostics).await?;
        flag_malformed(raw_json.pointer("/choices/0/logprobs/content").unwrap_or(&Value::Null), &mut diagnostics);
        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        return Ok(transport::json_trace(parse_non_stream_chat_json(&raw_json, elapsed_ms),diagnostics,&raw_json,started));
    }

    let mut stream = transport::EventStream::new(resp,diagnostics);
    let mut ttft_ms = 0.0;
    let mut chunk_times: Vec<f64> = Vec::new();

    let mut text_out = String::new();
    let mut thinking_out = String::new();
    let mut has_native_thinking = false;
    let mut finish_reason: Option<String> = None;
    let mut logprobs_out: Vec<TokenLogprobStep> = Vec::new();
    let mut usage = TokenUsage::default();
    let mut tool_accum: BTreeMap<usize, (String, String)> = BTreeMap::new();

    while let Some(val) = stream.next().await {
        let now_ms = started.elapsed().as_secs_f64() * 1000.0;

            if let Some(u) = val.get("usage").filter(|u| !u.is_null()) {
                parse_openai_usage(u, &mut usage);
            }

            if let Some(choices) = val.get("choices").and_then(|c| c.as_array()) {
                for choice in choices {
                    if let Some(fr) = choice.get("finish_reason").and_then(|f| f.as_str()) {
                        finish_reason = Some(fr.to_string());
                    }
                    if let Some(delta) = choice.get("delta") {
                        let mut emitted = false;
                        if let Some(rc) = delta
                            .get("reasoning_content")
                            .or_else(|| delta.get("reasoning"))
                            .and_then(|v| v.as_str())
                        {
                            if !rc.is_empty() {
                                has_native_thinking = true;
                                thinking_out.push_str(rc);
                                emitted = true;
                            }
                        }
                        if let Some(rd_arr) =
                            delta.get("reasoning_details").and_then(|v| v.as_array())
                        {
                            for rd in rd_arr {
                                if let Some(txt) = rd.get("text").and_then(|v| v.as_str()) {
                                    if !txt.is_empty() {
                                        has_native_thinking = true;
                                        thinking_out.push_str(txt);
                                        emitted = true;
                                    }
                                }
                            }
                        }
                        if let Some(c) = delta.get("content").and_then(|v| v.as_str()) {
                            if !c.is_empty() {
                                text_out.push_str(c);
                                emitted = true;
                            }
                        }
                        if let Some(tcs) = delta.get("tool_calls").and_then(|v| v.as_array()) {
                            for tc in tcs {
                                let idx = tc.get("index").and_then(|i| i.as_u64()).unwrap_or(0) as usize;
                                let entry = tool_accum.entry(idx).or_default();
                                if let Some(func) = tc.get("function") {
                                    if let Some(name) = func.get("name").and_then(|n| n.as_str()) {
                                        if entry.0.is_empty() {
                                            entry.0.push_str(name);
                                        }
                                    }
                                    if let Some(args) = func.get("arguments").and_then(|a| a.as_str()) {
                                        entry.1.push_str(args);
                                    }
                                }
                                emitted = true;
                            }
                        }
                        if emitted {
                            if ttft_ms == 0.0 {
                                ttft_ms = now_ms;
                            }
                            chunk_times.push(now_ms);
                        }
                    }

                    if let Some(lp_arr) = choice
                        .get("logprobs")
                        .and_then(|lp| lp.get("content"))
                        .and_then(|c| c.as_array())
                    {
                        parse_openai_logprobs(lp_arr, &mut logprobs_out);
                    }
                    flag_malformed(&choice["logprobs"]["content"], &mut stream.diagnostics);
                }
            }
    }

    if finish_reason.is_none() && stream.done() { finish_reason = Some("stop".into()); }
    let total_ms = started.elapsed().as_secs_f64() * 1000.0;
    let total_chars = text_out.chars().count() + thinking_out.chars().count();
    let timing = compute_stream_timing(ttft_ms, total_ms, &chunk_times, total_chars);

    let tool_calls = tool_accum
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
        logprobs: logprobs_out,
        usage,
        timing,
        finish_reason,
        error: None,
        diagnostics:Default::default(),
    }))
}

fn parse_non_stream_chat_json(val: &Value, elapsed_ms: f64) -> CanonicalTrace {
    let mut text = String::new();
    let mut thinking = String::new();
    let mut has_native_thinking = false;
    let mut finish_reason = None;
    let mut logprobs_out = Vec::new();
    let mut tool_calls = Vec::new();
    let mut usage = TokenUsage::default();

    if let Some(u) = val.get("usage") {
        parse_openai_usage(u, &mut usage);
    }
    if let Some(choice) = val
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|a| a.first())
    {
        finish_reason = choice
            .get("finish_reason")
            .and_then(|f| f.as_str())
            .map(|s| s.to_string());
        if let Some(msg) = choice.get("message") {
            if let Some(c) = msg.get("content").and_then(|v| v.as_str()) {
                text = c.to_string();
            }
            if let Some(rc) = msg
                .get("reasoning_content")
                .or_else(|| msg.get("reasoning"))
                .and_then(|v| v.as_str())
            {
                if !rc.is_empty() {
                    thinking = rc.to_string();
                    has_native_thinking = true;
                }
            }
            if let Some(tcs) = msg.get("tool_calls").and_then(|v| v.as_array()) {
                for tc in tcs {
                    if let Some(func) = tc.get("function") {
                        let name = func
                            .get("name")
                            .and_then(|n| n.as_str())
                            .unwrap_or("")
                            .to_string();
                        let args_raw = func
                            .get("arguments")
                            .and_then(|a| a.as_str())
                            .unwrap_or("")
                            .to_string();
                        let arguments_json = serde_json::from_str::<Value>(&args_raw).ok();
                        tool_calls.push(NormalizedToolCall {
                            name,
                            arguments_raw: args_raw,
                            arguments_json,
                        });
                    }
                }
            }
        }
        if let Some(lp_arr) = choice
            .get("logprobs")
            .and_then(|lp| lp.get("content"))
            .and_then(|c| c.as_array())
        {
            parse_openai_logprobs(lp_arr, &mut logprobs_out);
        }
    }

    let chars = text.chars().count() + thinking.chars().count();
    let timing = compute_stream_timing(elapsed_ms, elapsed_ms, &[elapsed_ms], chars);

    CanonicalTrace {
        streamed: false,
        text,
        thinking_text: if thinking.is_empty() {
            None
        } else {
            Some(thinking)
        },
        has_native_thinking_block: has_native_thinking,
        has_faked_think_tag: false,
        tool_calls,
        logprobs: logprobs_out,
        usage,
        timing,
        finish_reason,
        error: None,
        diagnostics:Default::default(),
    }
}

fn parse_openai_usage(u: &Value, usage: &mut TokenUsage) {
    if let Some(inp) = u.get("prompt_tokens").and_then(|v| v.as_u64()) {
        usage.input_tokens = Some(inp as u32);
    }
    if let Some(out) = u.get("completion_tokens").and_then(|v| v.as_u64()) {
        usage.output_tokens = Some(out as u32);
    }
    if let Some(rt) = u
        .get("completion_tokens_details")
        .and_then(|d| d.get("reasoning_tokens"))
        .and_then(|v| v.as_u64())
    {
        usage.reasoning_tokens = Some(rt as u32);
    }
}

pub(super) fn parse_openai_logprobs(lp_arr: &[Value], out: &mut Vec<TokenLogprobStep>) {
    for item in lp_arr {
        let token = item
            .get("token")
            .and_then(|t| t.as_str())
            .unwrap_or("")
            .to_string();
        let Some(logprob) = item.get("logprob").and_then(|v| v.as_f64()) else {
            continue;
        };
        let mut top_candidates = Vec::new();
        if let Some(tops) = item.get("top_logprobs").and_then(|t| t.as_array()) {
            for cand in tops {
                let ct = cand
                    .get("token")
                    .and_then(|t| t.as_str())
                    .unwrap_or("")
                    .to_string();
                if let Some(clp) = cand.get("logprob").and_then(|v| v.as_f64()) {
                    top_candidates.push(TokenCandidateProb {
                        token: ct,
                        logprob: clp,
                    });
                }
            }
        }
        out.push(TokenLogprobStep {
            token,
            logprob,
            top_candidates,
        });
    }
}

/// 原始帧损坏时保留诊断，避免跳过坏条目后凑成看似完整的答案分布。
pub(super) fn malformed_logprobs(value: &Value) -> bool {
    let valid = |v: &Value| v["token"].as_str().is_some_and(|s|!s.is_empty()) && v["logprob"].is_number();
    !value.is_null() && value.as_array().is_none_or(|steps|steps.iter().any(|v|!valid(v)
        || !v["top_logprobs"].is_null() && v["top_logprobs"].as_array().is_none_or(|a|a.iter().any(|c|!valid(c)))))
}

fn flag_malformed(value: &Value, diagnostics: &mut crate::diagnostics::TraceDiagnostics) {
    if malformed_logprobs(value) { diagnostics.logprobs.get_or_insert_with(Default::default).malformed=true; }
}
