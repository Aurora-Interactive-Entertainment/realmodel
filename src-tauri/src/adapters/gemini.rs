use std::time::Instant;

use serde_json::{json, Value};
use super::transport;
use crate::execution::ReasoningMode;

use crate::adapters::{compute_stream_timing, AdapterCallError};
use crate::models::{
    CanonicalProbeRequest, CanonicalTrace, EphemeralEndpointConfig, NormalizedToolCall,
    TokenCandidateProb, TokenLogprobStep, TokenUsage,
};

fn build_gemini_stream_url(base_url: &str, model_id: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    let clean_model = model_id.trim().trim_start_matches("models/");
    if trimmed.contains(":streamGenerateContent") {
        trimmed.to_string()
    } else if trimmed.ends_with("/v1beta") || trimmed.ends_with("/v1") {
        format!(
            "{}/models/{}:streamGenerateContent?alt=sse",
            trimmed, clean_model
        )
    } else {
        format!(
            "{}/v1beta/models/{}:streamGenerateContent?alt=sse",
            trimmed, clean_model
        )
    }
}

pub async fn run_probe(
    client: &reqwest::Client,
    endpoint: &EphemeralEndpointConfig,
    probe: &CanonicalProbeRequest,
) -> Result<CanonicalTrace, AdapterCallError> {
    let plan=transport::plan(endpoint,probe)?;
    let url = build_gemini_stream_url(&endpoint.base_url, &endpoint.model_id);

    let mut parts: Vec<Value> = Vec::new();
    if let Some(b64) = &probe.image_png_base64 {
        parts.push(json!({
            "inlineData": {
                "mimeType": "image/png",
                "data": b64
            }
        }));
    }
    parts.push(json!({ "text": probe.user_prompt }));

    let mut gen_config = json!({
        "maxOutputTokens": plan.output_tokens,
    });
    if !plan.omit_optional {gen_config["temperature"]=json!(probe.temperature);}

    if !plan.omit_optional && probe.request_logprobs && probe.tools.is_empty() {
        gen_config["responseLogprobs"] = json!(true);
        gen_config["logprobs"] = json!(5);
    }
    if plan.reasoning_mode!=ReasoningMode::ProviderDefault {
        let budget = if plan.reasoning_mode==ReasoningMode::Enabled {plan.native_thinking_budget(probe)} else {0};
        gen_config["thinkingConfig"] = json!({
            "includeThoughts": true,
            "thinkingBudget": budget
        });
    }

    let mut body = json!({
        "contents": [
            { "role": "user", "parts": parts }
        ],
        "generationConfig": gen_config
    });

    if let Some(sys) = &probe.system_prompt {
        body["systemInstruction"] = json!({
            "parts": [{ "text": sys }]
        });
    }

    if !probe.tools.is_empty() {
        let decls: Vec<Value> = probe
            .tools
            .iter()
            .map(|t| {
                json!({
                    "name": t.name,
                    "description": t.description,
                    "parameters": t.parameters_schema
                })
            })
            .collect();
        body["tools"] = json!([{ "functionDeclarations": decls }]);
    }

    let started = Instant::now();
    let mut req = client.post(&url).json(&body);
    if !endpoint.api_key.0.trim().is_empty() {
        req = req.header("x-goog-api-key", endpoint.api_key.0.trim());
    }

    let (resp,diagnostics)=transport::send(req,&body,&plan).await?;
    let mut stream = transport::EventStream::new(resp,diagnostics);
    let mut ttft_ms = 0.0;
    let mut chunk_times: Vec<f64> = Vec::new();
    let mut text_out = String::new();
    let mut thinking_out = String::new();
    let mut has_native_thinking = false;
    let mut finish_reason: Option<String> = None;
    let mut usage = TokenUsage::default();
    let mut tool_calls: Vec<NormalizedToolCall> = Vec::new();
    let mut logprobs_out: Vec<TokenLogprobStep> = Vec::new();

    while let Some(val) = stream.next().await {
        let now_ms = started.elapsed().as_secs_f64() * 1000.0;

            if let Some(um) = val.get("usageMetadata") {
                usage.input_tokens = um
                    .get("promptTokenCount")
                    .and_then(|v| v.as_u64())
                    .map(|v| v as u32);
                usage.output_tokens = um
                    .get("candidatesTokenCount")
                    .and_then(|v| v.as_u64())
                    .map(|v| v as u32);
                if let Some(th) = um.get("thoughtsTokenCount").and_then(|v| v.as_u64()) {
                    usage.reasoning_tokens = Some(th as u32);
                    usage.output_tokens=usage.output_tokens.map(|n|n.saturating_add(th as u32));
                }
            }

            if let Some(cand) = val
                .get("candidates")
                .and_then(|c| c.as_array())
                .and_then(|a| a.first())
            {
                if let Some(fr) = cand.get("finishReason").and_then(|f| f.as_str()) {
                    finish_reason = Some(fr.to_string());
                }
                if let Some(cparts) = cand
                    .get("content")
                    .and_then(|c| c.get("parts"))
                    .and_then(|p| p.as_array())
                {
                    let mut emitted = false;
                    for p in cparts {
                        let is_thought = p.get("thought").and_then(|b| b.as_bool()).unwrap_or(false);
                        if let Some(txt) = p.get("text").and_then(|t| t.as_str()) {
                            if !txt.is_empty() {
                                if is_thought {
                                    has_native_thinking = true;
                                    thinking_out.push_str(txt);
                                } else {
                                    text_out.push_str(txt);
                                }
                                emitted = true;
                            }
                        }
                        if let Some(fc) = p.get("functionCall") {
                            let name = fc
                                .get("name")
                                .and_then(|n| n.as_str())
                                .unwrap_or("")
                                .to_string();
                            let args = fc.get("args").cloned().unwrap_or_else(|| json!({}));
                            tool_calls.push(NormalizedToolCall {
                                name,
                                arguments_raw: args.to_string(),
                                arguments_json: Some(args),
                            });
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

                if let Some(lpr) = cand.get("logprobsResult") {
                    if !parse_gemini_logprobs(lpr, &mut logprobs_out) {
                        stream.diagnostics.logprobs.get_or_insert_with(Default::default).malformed=true;
                    }
                }
            }
    }

    let total_ms = started.elapsed().as_secs_f64() * 1000.0;
    let chars = text_out.chars().count() + thinking_out.chars().count();
    let timing = compute_stream_timing(ttft_ms, total_ms, &chunk_times, chars);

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

fn parse_gemini_logprobs(lpr: &Value, out: &mut Vec<TokenLogprobStep>) -> bool {
    let Some(chosen) = lpr.get("chosenCandidates").and_then(|c| c.as_array()) else {
        return false;
    };
    let top_arr = lpr.get("topCandidates").and_then(|t| t.as_array());
    let mut valid = top_arr.is_some_and(|arr|arr.len()==chosen.len());

    for (idx, item) in chosen.iter().enumerate() {
        let token = item
            .get("token")
            .and_then(|t| t.as_str())
            .unwrap_or("")
            .to_string();
        let Some(logprob) = item.get("logProbability").and_then(|v| v.as_f64()) else {
            valid=false;
            continue;
        };
        valid &= !token.is_empty();
        let mut top_candidates = Vec::new();
        if let Some(tops) = top_arr
            .and_then(|a| a.get(idx))
            .and_then(|e| e.get("candidates"))
            .and_then(|c| c.as_array())
        {
            for cand in tops {
                let ct = cand
                    .get("token")
                    .and_then(|t| t.as_str())
                    .unwrap_or("")
                    .to_string();
                if let Some(clp) = cand.get("logProbability").and_then(|v| v.as_f64()) {
                    valid &= !ct.is_empty();
                    top_candidates.push(TokenCandidateProb {
                        token: ct,
                        logprob: clp,
                    });
                } else {valid=false;}
            }
        } else {valid=false;}
        out.push(TokenLogprobStep {
            token,
            logprob,
            top_candidates,
        });
    }
    valid
}
