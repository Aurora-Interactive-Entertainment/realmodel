use serde_json::json;
use crate::adapters::{build_system_http_client, execute_probe_with_retry, test_endpoint_connection};
use crate::models::*;
use crate::probes::{derive_seed_bytes,generate_probe_suite};
use crate::regression_tests::answer_for;
use crate::test_support::{MockResponse,MockServer,stream_response};

const PROTOCOLS: [ProtocolType;4] = [ProtocolType::OpenAiChat,ProtocolType::OpenAiResponses,ProtocolType::AnthropicMessages,ProtocolType::GeminiNative];

fn probes() -> Vec<CanonicalProbeRequest> {
    generate_probe_suite(AuditTier::Quick,true,derive_seed_bytes(Some("协议测试")).1)
}

#[tokio::test]
async fn all_protocols_preserve_text_thinking_tools_images_and_usage() {
    let client = build_system_http_client();
    for protocol in PROTOCOLS {
        for mut probe in probes().into_iter().filter(|p| p.thinking_budget.is_some() || !p.tools.is_empty() || p.image_png_base64.is_some()) {
            probe.thinking_budget=Some(1024);
            probe.system_prompt = Some("协议契约测试".into());
            let mut trace = answer_for(&probe);
            trace.thinking_text = Some("保留中文思考过程🙂".into());
            let expected = trace.clone();
            let server = MockServer::start(move |_| MockResponse::sse(stream_response(protocol,&trace))).await;
            let result = execute_probe_with_retry(&client,&server.endpoint(protocol),&probe).await;
            assert!(result.error.is_none(),"{protocol:?}: {:?}",result.error);
            assert_eq!(result.text,expected.text);
            assert_eq!(result.thinking_text,expected.thinking_text);
            assert_eq!(result.tool_calls.len(),expected.tool_calls.len());
            assert_eq!(result.usage.input_tokens,Some(100));
            assert!(result.usage.reference_bpe_input > 0);
            let requests = server.requests.lock().unwrap();
            let encoded = requests[0].to_string();
            assert!(encoded.contains("协议契约测试"));
            if probe.image_png_base64.is_some() { assert!(encoded.contains("image/png")); }
            if !probe.tools.is_empty() { assert!(encoded.contains("dispatch_diagnostic_audit")); }
        }
    }
}

#[tokio::test]
async fn all_protocols_reject_empty_error_and_unfinished_streams_without_leaking_secrets() {
    let client = build_system_http_client();
    for protocol in PROTOCOLS {
        for body in ["", "data: {\"type\":\"error\",\"error\":{\"message\":\"test-secret-never-persist\"}}\n\n", "data: {\"unfinished\":"] {
            let server = MockServer::start(move |_| MockResponse::sse(body.into())).await;
            let trace = execute_probe_with_retry(&client,&server.endpoint(protocol),&probes()[0]).await;
            assert!(trace.error.is_some());
            assert!(!serde_json::to_string(&trace).unwrap().contains("test-secret-never-persist"));
        }
        let server = MockServer::start(|_| MockResponse {status:401,body:"test-secret-never-persist".into(),content_type:"application/json",delay_ms:0}).await;
        let result = test_endpoint_connection(&server.endpoint(protocol)).await;
        assert!(!result.ok);
        assert!(result.message.contains("401"));
        assert!(!result.message.contains("test-secret-never-persist"));
    }
}

#[tokio::test]
async fn optional_parameter_fallback_is_bounded_and_connection_reports_success() {
    let client = build_system_http_client();
    for protocol in PROTOCOLS {
        let mut probe = probes()[0].clone();
        probe.thinking_budget = Some(1024);
        probe.request_logprobs = true;
        let expected = answer_for(&probe);
        let server = MockServer::start(move |body| {
            let optional = body.get("temperature").is_some() && protocol != ProtocolType::AnthropicMessages && protocol != ProtocolType::GeminiNative
                || body.pointer("/generationConfig/responseLogprobs").is_some();
            if optional { MockResponse {status:400,body:"unsupported parameter".into(),content_type:"application/json",delay_ms:0} }
            else { MockResponse::sse(stream_response(protocol,&expected)) }
        }).await;
        let trace = execute_probe_with_retry(&client,&server.endpoint(protocol),&probe).await;
        assert!(trace.error.is_none(),"{protocol:?}: {:?}",trace.error);
        assert!(server.requests.lock().unwrap().len() <= 3);
        let result = test_endpoint_connection(&server.endpoint(protocol)).await;
        assert!(result.ok);
    }
}

#[tokio::test]
async fn chat_and_anthropic_nonstream_fallbacks_preserve_structure() {
    let client = build_system_http_client();
    for (protocol,body) in [
        (ProtocolType::OpenAiChat,json!({"choices":[{"message":{"content":"有效正文","reasoning_content":"原生思考","tool_calls":[{"function":{"name":"tool","arguments":"{\"ok\":true}"}}]},"finish_reason":"stop","logprobs":{"content":[{"token":"a","logprob":-1.0,"top_logprobs":[{"token":"a","logprob":-1.0}]}]}}],"usage":{"prompt_tokens":12,"completion_tokens":8,"completion_tokens_details":{"reasoning_tokens":3}}})),
        (ProtocolType::AnthropicMessages,json!({"content":[{"type":"text","text":"有效正文"},{"type":"thinking","thinking":"原生思考"},{"type":"tool_use","name":"tool","input":{"ok":true}}],"stop_reason":"end_turn","usage":{"input_tokens":12,"output_tokens":8}}))
    ] {
        let server = MockServer::start(move |_| MockResponse {status:200,body:body.to_string(),content_type:"application/json",delay_ms:0}).await;
        let mut probe=probes()[0].clone();probe.thinking_budget=Some(1024);
        let trace = execute_probe_with_retry(&client,&server.endpoint(protocol),&probe).await;
        assert_eq!(trace.text,"有效正文");
        assert_eq!(trace.thinking_text.as_deref(),Some("原生思考"));
        assert_eq!(trace.tool_calls[0].arguments_json.as_ref().unwrap()["ok"],true);
        assert_eq!(trace.usage.input_tokens,Some(12));
        assert!(trace.error.is_none());
        assert!(!trace.streamed);
    }
}

#[tokio::test]
async fn responses_requests_and_parses_logprobs() {
    let server = MockServer::start(|body| {
        assert_eq!(body["include"],json!(["message.output_text.logprobs"]));
        MockResponse::sse(format!("data: {}\n\ndata: {}\n\n",
            json!({"type":"response.output_text.delta","delta":"A","logprobs":[{"token":"A","logprob":-0.2,"top_logprobs":[{"token":"A","logprob":-0.2}]}]}),
            json!({"type":"response.completed","response":{"status":"completed","usage":{"input_tokens":10,"output_tokens":1}}})))
    }).await;
    let probe = probes().into_iter().find(|p| p.request_logprobs).unwrap();
    let trace = execute_probe_with_retry(&build_system_http_client(),&server.endpoint(ProtocolType::OpenAiResponses),&probe).await;
    assert!(trace.error.is_none());
    assert_eq!(trace.logprobs.len(),1);
}

#[tokio::test]
async fn gemini_parses_probability_candidates_without_claiming_hidden_thoughts_are_visible() {
    let server=MockServer::start(|_| MockResponse::sse(format!("data: {}\n\n",json!({
        "candidates":[{"content":{"parts":[{"text":"A"}]},"finishReason":"STOP","logprobsResult":{
            "chosenCandidates":[{"token":"A","logProbability":-0.2}],
            "topCandidates":[{"candidates":[{"token":"A","logProbability":-0.2},{"token":"B","logProbability":-2.0}]}]}}],
        "usageMetadata":{"promptTokenCount":10,"candidatesTokenCount":1,"thoughtsTokenCount":20}})))).await;
    let trace=execute_probe_with_retry(&build_system_http_client(),&server.endpoint(ProtocolType::GeminiNative),&probes()[0]).await;
    assert_eq!(trace.logprobs.len(),1);
    assert_eq!(trace.logprobs[0].top_candidates.len(),2);
    assert_eq!(trace.usage.reasoning_tokens,Some(20));
    assert!(!trace.has_native_thinking_block);
}

#[tokio::test]
async fn transient_rate_limit_retries_and_preserves_retry_count() {
    use std::sync::{Arc,atomic::{AtomicUsize,Ordering}};
    let count=Arc::new(AtomicUsize::new(0));
    let requests=count.clone();
    let server=MockServer::start(move |_| {
        if requests.fetch_add(1,Ordering::SeqCst)==0 {MockResponse{status:429,body:"rate limited".into(),content_type:"application/json",delay_ms:0}}
        else {MockResponse::sse("data: {\"choices\":[{\"delta\":{\"content\":\"READY\"},\"finish_reason\":\"stop\"}]}\n\n".into())}
    }).await;
    let trace=execute_probe_with_retry(&build_system_http_client(),&server.endpoint(ProtocolType::OpenAiChat),&probes()[0]).await;
    assert!(trace.error.is_none());assert_eq!(trace.timing.retry_count,1);assert_eq!(count.load(Ordering::SeqCst),2);
}
