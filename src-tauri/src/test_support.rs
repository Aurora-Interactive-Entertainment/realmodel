use std::sync::{Arc, Mutex};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use crate::models::*;

pub struct MockResponse { pub status: u16, pub body: String, pub content_type: &'static str, pub delay_ms: u64 }
impl MockResponse {
    pub fn sse(body: String) -> Self { Self { status: 200, body, content_type: "text/event-stream", delay_ms: 0 } }
}

pub struct MockServer {
    pub url: String,
    pub requests: Arc<Mutex<Vec<Value>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for MockServer { fn drop(&mut self) { self.task.abort(); } }

impl MockServer {
    pub async fn start(handler: impl Fn(Value) -> MockResponse + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = requests.clone();
        let handler = Arc::new(handler);
        let task = tokio::spawn(async move {
            let mut workers = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    accepted = listener.accept() => {
                        let Ok((mut socket, _)) = accepted else { break; };
                        let handler = handler.clone();
                        let recorded = recorded.clone();
                        workers.spawn(async move {
                            let mut raw = Vec::new();
                            let mut buffer = [0u8; 4096];
                            let body_start;
                            loop {
                                let size = socket.read(&mut buffer).await.unwrap_or(0);
                                if size == 0 { return; }
                                raw.extend_from_slice(&buffer[..size]);
                                if raw.len() > 2*1024*1024 { return; }
                                if let Some(end) = raw.windows(4).position(|s| s == b"\r\n\r\n") {
                                    let headers = String::from_utf8_lossy(&raw[..end]).to_lowercase();
                                    let length: usize = headers.lines().find_map(|l| l.strip_prefix("content-length:")).unwrap_or("0").trim().parse().unwrap();
                                    if raw.len() >= end+4+length { body_start = end+4; break; }
                                }
                            }
                            let body: Value = serde_json::from_slice(&raw[body_start..]).unwrap();
                            recorded.lock().unwrap().push(body.clone());
                            let response = handler(body);
                            tokio::time::sleep(std::time::Duration::from_millis(response.delay_ms)).await;
                            let headers = format!("HTTP/1.1 {} Test\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", response.status, response.content_type, response.body.len());
                            if socket.write_all(headers.as_bytes()).await.is_ok() { let _ = socket.write_all(response.body.as_bytes()).await; }
                        });
                    }
                    Some(_) = workers.join_next(), if !workers.is_empty() => {}
                }
            }
        });
        Self { url, requests, task }
    }
    pub fn endpoint(&self, protocol: ProtocolType) -> EphemeralEndpointConfig {
        EphemeralEndpointConfig { label: "本地测试端".into(), protocol, base_url: self.url.clone(),
            options: Default::default(),
            model_id: "fixture".into(), api_key: EphemeralSecret("test-secret-never-persist".into()) }
    }
}

pub fn prompt(body: &Value) -> String {
    if let Some(input) = body.get("input").and_then(Value::as_str) { return input.into(); }
    if let Some(text) = body.pointer("/contents/0/parts").and_then(Value::as_array)
        .and_then(|p| p.iter().find_map(|p| p.get("text").and_then(Value::as_str))) { return text.into(); }
    let content = &body["messages"][body["messages"].as_array().map_or(1, |a| a.len())-1]["content"];
    if let Some(text) = content.as_str() { return text.into(); }
    content.as_array().and_then(|p| p.iter().find_map(|p| p.get("text").and_then(Value::as_str))).unwrap_or_default().into()
}

pub fn stream_response(protocol: ProtocolType, trace: &CanonicalTrace) -> String {
    let input = trace.usage.input_tokens.unwrap_or(100);
    let reasoning=trace.usage.reasoning_tokens.unwrap_or(if trace.thinking_text.is_some() {12} else {0});
    let mut events = Vec::new();
    let probabilities:Vec<_>=trace.logprobs.iter().map(|step|json!({"token":step.token,"logprob":step.logprob,"top_logprobs":step.top_candidates})).collect();
    match protocol {
        ProtocolType::OpenAiChat => {
            let tools: Vec<_> = trace.tool_calls.iter().enumerate().map(|(i,t)| json!({"index":i,"function":{"name":t.name,"arguments":t.arguments_raw}})).collect();
            events.push(json!({"choices":[{"delta":{"content":trace.text,"reasoning_content":trace.thinking_text,"tool_calls":tools},"logprobs":{"content":probabilities}}]}));
            events.push(json!({"choices":[{"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":input,"completion_tokens":50}}));
        }
        ProtocolType::AnthropicMessages => {
            events.push(json!({"type":"message_start","message":{"usage":{"input_tokens":input}}}));
            if let Some(thinking) = &trace.thinking_text {
                events.push(json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking"}}));
                events.push(json!({"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":thinking}}));
            }
            events.push(json!({"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":trace.text}}));
            for (i,t) in trace.tool_calls.iter().enumerate() { events.push(json!({"type":"content_block_start","index":i+2,"content_block":{"type":"tool_use","name":t.name,"input":t.arguments_json}})); }
            events.push(json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":50}}));
        }
        ProtocolType::OpenAiResponses => {
            events.push(json!({"type":"response.output_text.delta","delta":trace.text,"logprobs":probabilities}));
            if let Some(thinking) = &trace.thinking_text { events.push(json!({"type":"response.reasoning_summary_text.delta","delta":thinking})); }
            for (i,t) in trace.tool_calls.iter().enumerate() {
                events.push(json!({"type":"response.output_item.added","item":{"type":"function_call","id":format!("call{i}"),"name":t.name}}));
                events.push(json!({"type":"response.function_call_arguments.delta","item_id":format!("call{i}"),"delta":t.arguments_raw}));
            }
            events.push(json!({"type":"response.completed","response":{"status":"completed","usage":{"input_tokens":input,"output_tokens":50,"output_tokens_details":{"reasoning_tokens":reasoning}}}}));
        }
        ProtocolType::GeminiNative => {
            let mut parts = vec![json!({"text":trace.text})];
            if let Some(thinking) = &trace.thinking_text { parts.push(json!({"text":thinking,"thought":true})); }
            for t in &trace.tool_calls { parts.push(json!({"functionCall":{"name":t.name,"args":t.arguments_json}})); }
            events.push(json!({"candidates":[{"content":{"parts":parts},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":input,"candidatesTokenCount":50,"thoughtsTokenCount":reasoning}}));
        }
    }
    events.iter().map(|event| format!("data: {event}\n\n")).collect()
}

pub async fn model_server(protocol: ProtocolType, probes: Vec<CanonicalProbeRequest>, replaced: bool) -> MockServer {
    MockServer::start(move |body| {
        let text = prompt(&body);
        let probe = probes.iter().find(|p| p.user_prompt == text).expect("请求应属于已生成的探针");
        let mut trace = crate::regression_tests::answer_for(probe);
        trace.usage.input_tokens = Some(crate::adapters::count_reference_bpe_tokens(&text));
        if probe.thinking_budget.is_some() { trace.thinking_text = Some("逐步核验寄存器计算过程，确认中间值与最终值。".repeat(4)); }
        if replaced { trace.text = "completely unrelated reply".into(); trace.thinking_text = None; trace.tool_calls.clear(); trace.usage.input_tokens = trace.usage.input_tokens.map(|n| n*2); }
        MockResponse::sse(stream_response(protocol, &trace))
    }).await
}
