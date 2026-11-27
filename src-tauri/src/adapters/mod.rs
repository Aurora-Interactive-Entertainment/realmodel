pub mod anthropic;
pub mod gemini;
pub mod openai_chat;
pub mod openai_responses;
pub mod sse;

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
}

pub async fn execute_probe_with_retry(
    client: &reqwest::Client,
    endpoint: &EphemeralEndpointConfig,
    probe: &CanonicalProbeRequest,
) -> CanonicalTrace {
    if let Err(error) = crate::baseline::validate_endpoint(endpoint) {
        return CanonicalTrace { error: Some(error), ..Default::default() };
    }
    let max_retries = 2u8;
    let mut attempt = 0u8;

    loop {
        let res = match endpoint.protocol {
            ProtocolType::OpenAiChat => openai_chat::run_probe(client, endpoint, probe).await,
            ProtocolType::OpenAiResponses => {
                openai_responses::run_probe(client, endpoint, probe).await
            }
            ProtocolType::AnthropicMessages => anthropic::run_probe(client, endpoint, probe).await,
            ProtocolType::GeminiNative => gemini::run_probe(client, endpoint, probe).await,
        };

        match res {
            Ok(mut trace) => {
                trace.timing.retry_count = attempt;
                redact_credentials(&mut trace, endpoint.api_key.0.trim());
                postprocess_trace(&mut trace, probe);
                if trace.error.is_some() { return trace; }
                if !trace.is_usable() {
                    trace.error = Some("响应缺少有效正文或完整工具调用".into());
                } else if trace.finish_reason.is_none() {
                    trace.error = Some("响应未包含正常结束标记".into());
                } else if !matches!(trace.finish_reason.as_deref(), Some("stop" | "end_turn" | "tool_calls" | "function_call" | "stop_sequence" | "completed" | "STOP")) {
                    trace.error = Some("输出被截断或拦截，不能作为有效验真样本".into());
                }
                return trace;
            }
            Err(err) => {
                if err.retryable && attempt < max_retries {
                    attempt += 1;
                    let backoff_ms = 750u64 * (1u64 << attempt);
                    tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
                    continue;
                }
                let mut failed = CanonicalTrace::default();
                failed.timing.retry_count = attempt;
                failed.error = Some(err.message);
                postprocess_trace(&mut failed, probe);
                return failed;
            }
        }
    }
}

fn redact_credentials(trace: &mut CanonicalTrace, secret: &str) {
    if secret.is_empty() { return; }
    fn scrub(value: &mut serde_json::Value, secret: &str) -> bool {
        match value {
            serde_json::Value::String(text) if text.contains(secret) => {
                *text = text.replace(secret, "[REDACTED_API_KEY]"); true
            }
            serde_json::Value::Array(values) => {
                let mut changed = false;
                for value in values { changed |= scrub(value,secret); }
                changed
            }
            serde_json::Value::Object(values) => {
                let mut changed = false;
                for (key,mut value) in std::mem::take(values) {
                    changed |= scrub(&mut value,secret) || key.contains(secret);
                    values.insert(key.replace(secret,"[REDACTED_API_KEY]"),value);
                }
                changed
            }
            _ => false,
        }
    }
    // 连成功响应也视为不可信输入，覆盖正文、思考、工具 JSON 与概率 token 的回显。
    let mut value = serde_json::to_value(&*trace).unwrap_or_default();
    if scrub(&mut value, secret) {
        *trace = serde_json::from_value(value).unwrap_or_default();
        trace.error = Some("响应回显当前 API Key，已脱敏并排除此样本".into());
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
