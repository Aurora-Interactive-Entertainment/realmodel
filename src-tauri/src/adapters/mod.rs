pub mod anthropic;
pub mod gemini;
pub mod openai_chat;
pub mod openai_responses;
pub mod sse;
mod transport;
mod response_content;

use std::sync::OnceLock;
use std::time::Duration;
use tiktoken_rs::CoreBPE;

use crate::models::{
    CanonicalProbeRequest, CanonicalTrace, ConnectionTestResult, EphemeralEndpointConfig,
    ProbeDimension, ProbeRubric, ProtocolType, StreamTiming,
};

static BPE_ENCODER: OnceLock<Option<CoreBPE>> = OnceLock::new();

pub fn count_reference_bpe_tokens(text: &str) -> u32 {
    if text.is_empty() {
        return 0;
    }
    let encoder = BPE_ENCODER.get_or_init(|| tiktoken_rs::o200k_base().ok());
    if let Some(bpe) = encoder {
        bpe.encode_with_special_tokens(text).len() as u32
    } else {
        // Fallback deterministic heuristic if BPE init fails
        (text.chars().count() as f64 * 0.65).ceil() as u32
    }
}

/// Builds an HTTP client that strictly follows the OS network environment
/// (including Windows Internet Settings system proxy when env vars are unset).
pub fn build_system_http_client() -> reqwest::Client {
    let mut builder = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(180))
        .tcp_nodelay(true);

    #[cfg(windows)]
    {
        let has_env_proxy = std::env::var_os("HTTPS_PROXY").is_some()
            || std::env::var_os("https_proxy").is_some()
            || std::env::var_os("HTTP_PROXY").is_some()
            || std::env::var_os("http_proxy").is_some()
            || std::env::var_os("ALL_PROXY").is_some();

        if !has_env_proxy {
            if let Some(proxy_url) = read_windows_system_proxy() {
                if let Ok(proxy) = reqwest::Proxy::all(&proxy_url) {
                    let proxy = proxy.no_proxy(reqwest::NoProxy::from_string(
                        "localhost,127.0.0.1,::1",
                    ));
                    builder = builder.proxy(proxy);
                }
            }
        }
    }

    builder.build().unwrap_or_else(|_| reqwest::Client::new())
}

#[cfg(windows)]
fn read_windows_system_proxy() -> Option<String> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let settings = hkcu
        .open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings")
        .ok()?;
    let enabled: u32 = settings.get_value("ProxyEnable").ok()?;
    if enabled == 0 {
        return None;
    }
    let raw_server: String = settings.get_value("ProxyServer").ok()?;
    parse_proxy_server(&raw_server)
}

#[cfg(windows)]
pub(crate) fn parse_proxy_server(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Windows ProxyServer may look like "127.0.0.1:7890" or "http=127.0.0.1:7890;https=127.0.0.1:7890"
    if trimmed.contains('=') {
        for part in trimmed.split(';') {
            if let Some(addr) = part.strip_prefix("https=").or_else(|| part.strip_prefix("http=")) {
                let addr = addr.trim();
                if addr.starts_with("http://") || addr.starts_with("https://") || addr.starts_with("socks") {
                    return Some(addr.to_string());
                }
                return Some(format!("http://{}", addr));
            }
        }
        None
    } else if trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("socks")
    {
        Some(trimmed.to_string())
    } else {
        Some(format!("http://{}", trimmed))
    }
}

pub fn mask_endpoint_host(base_url: &str) -> String {
    let clean = base_url.trim();
    if let Ok(parsed) = reqwest::Url::parse(clean) {
        let scheme = parsed.scheme();
        let host = parsed.host_str().unwrap_or("unknown-host");
        match parsed.port() {
            Some(p) => format!("{}://{}:{}", scheme, host, p),
            None => format!("{}://{}", scheme, host),
        }
    } else {
        "无效接口地址".to_string()
    }
}

#[derive(Debug)]
pub struct AdapterCallError {
    pub status: Option<u16>,
    pub retryable: bool,
    pub message: String,
    pub diagnostics: Box<crate::diagnostics::TraceDiagnostics>,
}

pub async fn execute_probe_with_retry(
    client: &reqwest::Client,
    endpoint: &EphemeralEndpointConfig,
    probe: &CanonicalProbeRequest,
) -> CanonicalTrace {
    execute_probe(client,endpoint,probe,true).await
}

/// 复测按实际请求数限额，禁止网络重试、预算扩张和协议回退额外发包。
pub(crate) async fn execute_probe(
    client:&reqwest::Client,endpoint:&EphemeralEndpointConfig,probe:&CanonicalProbeRequest,allow_retry:bool
)->CanonicalTrace {
    if let Err(error) = crate::baseline::validate_endpoint(endpoint) {
        return CanonicalTrace { error: Some(error), ..Default::default() };
    }
    use crate::{diagnostics::{self, AttemptDiagnostic, FailureKind},execution::{ApiDialect,BudgetRetryMode,ExecutionPlan,ReasoningMode}};
    let mut probe=probe.clone();
    let mut plan=match ExecutionPlan::for_probe(endpoint,&probe) {
        Ok(plan)=>plan,Err(error)=>return CanonicalTrace {error:Some(error),..Default::default()},
    };
    const MAX_NETWORK_RETRIES:u8=2;
    const RETRY_DELAY_MS:u64=750;
    let mut network_retries=0u8;
    let mut budget_retries=0u8;
    let mut history=Vec::new();
    loop {
        probe.execution=Some(plan.clone());
        let started=std::time::Instant::now();
        let res = match endpoint.protocol {
            ProtocolType::OpenAiChat => openai_chat::run_probe(client, endpoint, &probe).await,
            ProtocolType::OpenAiResponses => {
                openai_responses::run_probe(client, endpoint, &probe).await
            }
            ProtocolType::AnthropicMessages => anthropic::run_probe(client, endpoint, &probe).await,
            ProtocolType::GeminiNative => gemini::run_probe(client, endpoint, &probe).await,
        };
        let (mut trace,transient)=match res {
            Ok(trace)=>(trace,false),
            Err(error)=>(CanonicalTrace {error:Some(error.message),diagnostics:*error.diagnostics,..Default::default()},error.retryable),
        };
        trace.timing.total_ms=started.elapsed().as_secs_f64()*1000.0;
        postprocess_trace(&mut trace,&probe);
        if trace.error.is_none() {
            // 必须先识别截断：只有思考、没有答案的响应同样可能是预算耗尽。
            let failure=match trace.finish_reason.as_deref() {
                Some("length"|"max_tokens"|"MAX_TOKENS")=>Some(FailureKind::BudgetExhausted),
                Some("content_filter"|"SAFETY"|"RECITATION")=>Some(FailureKind::ContentFiltered),
                Some("stop"|"end_turn"|"tool_calls"|"function_call"|"stop_sequence"|"completed"|"STOP")=>None,
                _=>Some(FailureKind::Protocol),
            };
            if let Some(kind)=failure {
                let reason=trace.finish_reason.clone();diagnostics::set_failure(&mut trace,kind,reason.as_deref());
            } else if !trace.is_usable() {diagnostics::set_failure(&mut trace,FailureKind::EmptyResponse,None);}
        }
        if (trace.error.is_none() || trace.diagnostics.failure_kind==Some(FailureKind::BudgetExhausted))
            && (trace.usage.output_tokens.is_some_and(|n|n>plan.output_tokens)
            || plan.reasoning_mode==ReasoningMode::Disabled && (trace.usage.reasoning_tokens.unwrap_or(0)>0 || trace.thinking_text.as_ref().is_some_and(|t|!t.is_empty()))) {
            diagnostics::set_failure(&mut trace,FailureKind::ParameterMismatch,None);
        }
        redact_credentials(&mut trace,endpoint.api_key.0.trim());
        if probe.request_logprobs && trace.diagnostics.failure_kind!=Some(FailureKind::CredentialsReflected) {
            let parameters=&trace.diagnostics.request.parameters;
            let requested=parameters["logprobs"].as_bool()==Some(true)
                ||parameters["top_logprobs"].as_u64().is_some_and(|n|n>0)
                ||parameters.pointer("/generationConfig/responseLogprobs").and_then(serde_json::Value::as_bool)==Some(true);
            let probability=trace.diagnostics.logprobs.get_or_insert_with(Default::default);
            probability.requested=requested;probability.parsed_tokens=trace.logprobs.len();
        }
        let d=&trace.diagnostics;
        history.push(AttemptDiagnostic {logprobs:d.logprobs.clone(),request:d.request.clone(),failure_kind:d.failure_kind,http_status:d.http_status,
            terminal_event:d.terminal_event.clone(),termination_reason:d.termination_reason.clone(),usage:trace.usage.clone(),timing:trace.timing.clone()});
        let kind=trace.diagnostics.failure_kind;
        let invalid_params=matches!(trace.diagnostics.http_status,Some(400|422));
        if allow_retry && kind!=Some(FailureKind::CredentialsReflected) {
            if kind==Some(FailureKind::BudgetExhausted) && budget_retries<plan.sampling.max_budget_retries
                && (plan.budget_retry_mode==BudgetRetryMode::FixedReference || plan.grow()) {
                budget_retries+=1;continue;
            }
            if invalid_params && !plan.omit_optional && probe.dimension != crate::models::ProbeDimension::LogprobsDist {plan.omit_optional=true;continue;}
            if endpoint.protocol==ProtocolType::OpenAiChat && plan.dialect==ApiDialect::OpenAi
                && (invalid_params || kind==Some(FailureKind::ParameterMismatch) && trace.usage.output_tokens.is_some_and(|n|n>plan.output_tokens)) {
                plan.dialect=ApiDialect::LegacyChat;continue;
            }
            if (transient || matches!(kind,Some(FailureKind::Network|FailureKind::RateLimited))) && network_retries<MAX_NETWORK_RETRIES {
                network_retries+=1;
                tokio::time::sleep(Duration::from_millis(RETRY_DELAY_MS*(1<<network_retries))).await;
                continue;
            }
        }
        trace.timing.retry_count=history.len().saturating_sub(1) as u8;
        trace.diagnostics.attempts=history;
        return trace;
    }
}

fn redact_credentials(trace: &mut CanonicalTrace, secret: &str) {
    if secret.is_empty() { return; }
    fn contains_secret(value: &serde_json::Value, secret: &str) -> bool {
        match value {
            serde_json::Value::String(text) => text.contains(secret),
            serde_json::Value::Array(values) => values.iter().any(|value| contains_secret(value,secret)),
            serde_json::Value::Object(values) => values.iter().any(|(key,value)| key.contains(secret) || contains_secret(value,secret)),
            _ => false,
        }
    }
    let value = serde_json::to_value(&*trace).unwrap_or_default();
    let tokens: String = trace.logprobs.iter().map(|step| step.token.as_str()).collect();
    // 发现回显后丢弃全部响应载荷，避免概率 token、工具参数等并行表示保留可重组片段。
    if contains_secret(&value,secret) || tokens.contains(secret) {
        *trace = CanonicalTrace {
            timing: std::mem::take(&mut trace.timing),
            usage: std::mem::take(&mut trace.usage),
            error: Some("响应回显当前 API Key，已丢弃全部响应内容并排除此样本".into()),
            ..Default::default()
        };
        trace.diagnostics.failure_kind=Some(crate::diagnostics::FailureKind::CredentialsReflected);
    }
}

fn postprocess_trace(trace: &mut CanonicalTrace, probe: &CanonicalProbeRequest) {
    let combined_in = match &probe.system_prompt {
        Some(sys) => format!("{}\n{}", sys, probe.user_prompt),
        None => probe.user_prompt.clone(),
    };
    trace.usage.reference_bpe_input = count_reference_bpe_tokens(&combined_in);

    // Check if text embeds a <think>...</think> tag without native thinking block
    if !trace.has_native_thinking_block && trace.thinking_text.is_none() {
        if let Some((clean_text, extracted_think)) = extract_inline_think_tag(&trace.text) {
            trace.text = clean_text;
            trace.thinking_text = Some(extracted_think);
            trace.has_faked_think_tag = true;
        }
    }

    let combined_out = match &trace.thinking_text {
        Some(th) => format!("{}\n{}", th, trace.text),
        None => trace.text.clone(),
    };
    trace.usage.reference_bpe_output = count_reference_bpe_tokens(&combined_out);
}

pub fn extract_inline_think_tag(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim_start();
    if !trimmed.starts_with("<think>") {
        return None;
    }
    let after_open = &trimmed["<think>".len()..];
    let close_idx = after_open.find("</think>")?;
    let think_part = after_open[..close_idx].trim().to_string();
    let answer_part = after_open[close_idx + "</think>".len()..].trim().to_string();
    Some((answer_part, think_part))
}

pub fn compute_stream_timing(
    ttft_ms: f64,
    total_ms: f64,
    chunk_timestamps_ms: &[f64],
    total_chars: usize,
) -> StreamTiming {
    let chunk_count = chunk_timestamps_ms.len() as u32;
    let mut intervals: Vec<f64> = Vec::new();
    for w in chunk_timestamps_ms.windows(2) {
        let dt = (w[1] - w[0]).max(0.0);
        intervals.push(dt);
    }

    let (tpot_p50_ms, tpot_cv) = if intervals.is_empty() {
        (0.0, 0.0)
    } else {
        let mut sorted = intervals.clone();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let p50 = sorted[sorted.len() / 2];
        let mean = intervals.iter().sum::<f64>() / intervals.len() as f64;
        let var = intervals
            .iter()
            .map(|x| (x - mean).powi(2))
            .sum::<f64>()
            / intervals.len() as f64;
        let cv = if mean > 0.05 { var.sqrt() / mean } else { 0.0 };
        (p50, cv)
    };

    let avg_chars_per_chunk = if chunk_count > 0 {
        total_chars as f64 / chunk_count as f64
    } else {
        total_chars as f64
    };

    let is_pseudo_stream = total_chars >= 120 && (chunk_count <= 2 || avg_chars_per_chunk > 160.0);

    StreamTiming {
        ttft_ms: if ttft_ms > 0.0 { ttft_ms } else { total_ms },
        total_ms,
        tpot_p50_ms,
        tpot_cv,
        chunk_count,
        avg_chars_per_chunk,
        is_pseudo_stream,
        retry_count: 0,
    }
}

pub fn is_retryable_status(status: u16) -> bool {
    matches!(status, 408 | 429 | 500 | 502 | 503 | 504 | 524 | 529)
}

pub async fn test_endpoint_connection(
    endpoint: &EphemeralEndpointConfig,
) -> ConnectionTestResult {
    let client = build_system_http_client();
    let ping_probe = CanonicalProbeRequest {
        probe_id: "conn-ping".to_string(),
        execution: None,
        title: "连通性与能力快检".to_string(),
        stage: 1,
        dimension: ProbeDimension::LexicalStyle,
        is_self_cal_anchor: false,
        system_prompt: None,
        user_prompt: "Reply with the exact single word: READY".to_string(),
        image_png_base64: None,
        temperature: 0.0,
        max_tokens: 64,
        request_logprobs: true,
        thinking_budget: Some(1024),
        tools: vec![],
        rubric: ProbeRubric::StylometricProfile,
    };

    let trace = execute_probe_with_retry(&client, endpoint, &ping_probe).await;
    if let Some(err) = trace.error {
        return ConnectionTestResult {
            ok: false,
            latency_ms: trace.timing.total_ms,
            model_echo: endpoint.model_id.clone(),
            supports_streaming: false,
            supports_logprobs: false,
            supports_native_thinking: false,
            message: format!("连接失败：{}", err),
        };
    }

    ConnectionTestResult {
        ok: true,
        latency_ms: trace.timing.ttft_ms,
        model_echo: endpoint.model_id.clone(),
        supports_streaming: trace.streamed,
        supports_logprobs: !trace.logprobs.is_empty(),
        supports_native_thinking: trace.has_native_thinking_block,
        message: format!(
            "连接正常 · 首包 {:.0}ms · 输出预览: {}",
            trace.timing.ttft_ms,
            trace.text.chars().take(36).collect::<String>()
        ),
    }
}
