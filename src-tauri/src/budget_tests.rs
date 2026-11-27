use serde_json::json;
use crate::models::*;
use crate::probes::{derive_seed_bytes, generate_probe_suite};
use crate::test_support::{MockResponse, MockServer};
use crate::{adapters::{build_system_http_client,execute_probe_with_retry},diagnostics::FailureKind,execution::*};

fn short_probe() -> CanonicalProbeRequest {
    generate_probe_suite(AuditTier::Quick,false,derive_seed_bytes(Some("预算回归")).1).remove(0)
}

#[tokio::test]
async fn ordinary_probe_reserves_room_for_default_reasoning() {
    let server=MockServer::start(|body| {
        let budget=body["max_completion_tokens"].as_u64().or(body["max_tokens"].as_u64()).unwrap();
        let exhausted=budget<6000;
        MockResponse::sse(format!("data: {}\n\n",json!({"choices":[{"delta":{"reasoning_content":"模型默认先思考","content":if exhausted {""} else {"最终答案"}},"finish_reason":if exhausted {"length"} else {"stop"}}],"usage":{"prompt_tokens":80,"completion_tokens":if exhausted {budget} else {6000},"completion_tokens_details":{"reasoning_tokens":if exhausted {budget} else {5900}}}})))
    }).await;
    let trace=crate::adapters::execute_probe_with_retry(&crate::adapters::build_system_http_client(),&server.endpoint(ProtocolType::OpenAiChat),&short_probe()).await;
    assert!(trace.is_usable(),"普通探针未为默认思考留出总预算：{:?}",trace.error);
    assert_eq!(trace.text,"最终答案");
}

#[tokio::test]
async fn responses_incomplete_keeps_usage_and_partial_output() {
    let server=MockServer::start(|_| MockResponse::sse(format!("data: {}\n\ndata: {}\n\n",
        json!({"type":"response.reasoning_summary_text.delta","delta":"尚未完成的思考"}),
        json!({"type":"response.incomplete","response":{"status":"incomplete","incomplete_details":{"reason":"max_output_tokens"},"usage":{"input_tokens":80,"output_tokens":8192,"output_tokens_details":{"reasoning_tokens":8192}}}})))).await;
    let trace=crate::adapters::execute_probe_with_retry(&crate::adapters::build_system_http_client(),&server.endpoint(ProtocolType::OpenAiResponses),&short_probe()).await;
    assert_eq!(trace.finish_reason.as_deref(),Some("incomplete"));
    assert_eq!(trace.usage.input_tokens,Some(80));
    assert_eq!(trace.thinking_text.as_deref(),Some("尚未完成的思考"));
    assert!(trace.error.unwrap().contains("预算"));
    assert_eq!(trace.diagnostics.attempts.len(),3);
    assert_eq!(trace.diagnostics.failure_kind,Some(FailureKind::BudgetExhausted));
}

fn chat(content:&str,reason:&str,output:u32)->MockResponse {
    MockResponse::sse(format!("data: {}\n\n",json!({"choices":[{"delta":{"content":content},"finish_reason":reason}],"usage":{"prompt_tokens":80,"completion_tokens":output}})))
}

#[tokio::test]
async fn budget_growth_is_bounded_and_every_attempt_is_auditable() {
    for succeeds in [true,false] {
        let server=MockServer::start(move |body| {
            let cap=body["max_completion_tokens"].as_u64().unwrap() as u32;
            if succeeds && cap>=16384 {chat("完整答案","stop",12000)} else {chat("部分答案","length",cap)}
        }).await;
        let mut endpoint=server.endpoint(ProtocolType::OpenAiChat);
        endpoint.options.sampling.max_output_tokens=16384;
        let trace=execute_probe_with_retry(&build_system_http_client(),&endpoint,&short_probe()).await;
        assert_eq!(trace.is_usable(),succeeds);
        assert_eq!(trace.timing.retry_count,1);
        let attempts=&trace.diagnostics.attempts;
        assert_eq!(attempts.len(),2);
        assert_eq!(attempts[0].request.plan.as_ref().unwrap().output_tokens,8192);
        assert_eq!(attempts[0].usage.output_tokens,Some(8192));
        assert_eq!(attempts[0].failure_kind,Some(FailureKind::BudgetExhausted));
        assert_eq!(attempts[1].request.plan.as_ref().unwrap().output_tokens,16384);
        assert_eq!(server.requests.lock().unwrap().len(),2);
    }
}

#[tokio::test]
async fn silent_modern_limit_ignoring_falls_back_without_hiding_the_violation() {
    for ignores_legacy in [true,false] {
        let server=MockServer::start(move |body|chat("完整答案","stop",if ignores_legacy || body.get("max_completion_tokens").is_some() {10000} else {7000})).await;
        let trace=execute_probe_with_retry(&build_system_http_client(),&server.endpoint(ProtocolType::OpenAiChat),&short_probe()).await;
        assert_eq!(trace.is_usable(),!ignores_legacy);
        assert_eq!(trace.diagnostics.attempts.len(),2);
        assert_eq!(trace.diagnostics.attempts[0].failure_kind,Some(FailureKind::ParameterMismatch));
        assert_eq!(trace.diagnostics.request.parameters["max_tokens"],8192);
    }
}

#[tokio::test]
async fn deepseek_uses_its_declared_limit_and_reasoning_controls_on_both_protocols() {
    for protocol in [ProtocolType::OpenAiChat,ProtocolType::OpenAiResponses] {
        for mode in [ReasoningMode::ProviderDefault,ReasoningMode::Enabled,ReasoningMode::Disabled] {
            let server=MockServer::start(move |_| {
                if protocol==ProtocolType::OpenAiChat {chat("答案","stop",20)} else {
                    MockResponse::sse(crate::test_support::stream_response(protocol,&crate::regression_tests::answer_for(&short_probe())))
                }
            }).await;
            let mut endpoint=server.endpoint(protocol);
            endpoint.options.dialect=ApiDialect::DeepSeek;
            endpoint.options.sampling.reasoning_mode=mode;
            let trace=execute_probe_with_retry(&build_system_http_client(),&endpoint,&short_probe()).await;
            assert!(trace.is_usable(),"{:?}",trace.error);
            let requests=server.requests.lock().unwrap();let body=&requests[0];
            if protocol==ProtocolType::OpenAiChat {
                assert_eq!(body["max_tokens"],8192);assert!(body.get("max_completion_tokens").is_none());
                assert_eq!(body["thinking"]["type"],if mode==ReasoningMode::Disabled {"disabled"} else {"enabled"});
            } else {assert_eq!(body["reasoning"]["effort"],if mode==ReasoningMode::Disabled {"none"} else {"high"});}
            assert_eq!(body.get("temperature").is_none(),mode!=ReasoningMode::Disabled);
        }
    }
}

#[tokio::test]
async fn required_thinking_controls_are_never_removed_by_compatibility_retries() {
    for protocol in [ProtocolType::OpenAiChat,ProtocolType::OpenAiResponses,ProtocolType::AnthropicMessages,ProtocolType::GeminiNative] {
        for mode in [ReasoningMode::Enabled,ReasoningMode::Disabled] {
            let server=MockServer::start(|_|MockResponse{status:400,body:"test-secret-never-persist".into(),content_type:"application/json",delay_ms:0}).await;
            let mut endpoint=server.endpoint(protocol);endpoint.options.sampling.reasoning_mode=mode;
            let trace=execute_probe_with_retry(&build_system_http_client(),&endpoint,&short_probe()).await;
            assert_eq!(trace.diagnostics.failure_kind,Some(FailureKind::Http));
            let requests=server.requests.lock().unwrap();assert!(requests.len()<=3);
            for body in requests.iter() {
                let control=match protocol {
                    ProtocolType::OpenAiChat=>&body["reasoning_effort"],ProtocolType::OpenAiResponses=>&body["reasoning"],
                    ProtocolType::AnthropicMessages=>&body["thinking"],ProtocolType::GeminiNative=>&body["generationConfig"]["thinkingConfig"],
                };
                assert!(!control.is_null());
            }
            assert!(!serde_json::to_string(&trace).unwrap().contains("test-secret-never-persist"));
        }
    }
}

#[tokio::test]
async fn malformed_tail_keeps_prior_frames_and_filtered_output_does_not_retry() {
    for malformed in [true,false] {
        let server=MockServer::start(move |_|{
            let mut response=chat("已收到的中文🙂",if malformed {"stop"} else {"content_filter"},20);
            if malformed {response.body.push_str("data: {bad}\n\n");}response
        }).await;
        let trace=execute_probe_with_retry(&build_system_http_client(),&server.endpoint(ProtocolType::OpenAiChat),&short_probe()).await;
        assert_eq!(trace.text,"已收到的中文🙂");assert_eq!(trace.usage.output_tokens,Some(20));
        assert_eq!(trace.diagnostics.failure_kind,Some(if malformed {FailureKind::Protocol} else {FailureKind::ContentFiltered}));
        assert_eq!(server.requests.lock().unwrap().len(),1);
    }
}

#[tokio::test]
async fn disabled_reasoning_that_is_ignored_is_not_valid_evidence() {
    let server=MockServer::start(|_|MockResponse::sse(format!("data: {}\n\n",json!({"choices":[{"delta":{"content":"答案","reasoning_content":"仍然思考"},"finish_reason":"stop"}]})))).await;
    let mut endpoint=server.endpoint(ProtocolType::OpenAiChat);endpoint.options.sampling.reasoning_mode=ReasoningMode::Disabled;
    let trace=execute_probe_with_retry(&build_system_http_client(),&endpoint,&short_probe()).await;
    assert_eq!(trace.diagnostics.failure_kind,Some(FailureKind::ParameterMismatch));
    assert_eq!(server.requests.lock().unwrap().len(),1);
}

#[test]
fn mismatched_sampling_is_excluded_from_scores_and_classified_separately() {
    let (summary,records,mut traces)=crate::regression_tests::fixture();
    for trace in &mut traces {trace.diagnostics.request.plan.as_mut().unwrap().output_tokens=16384;}
    let report=crate::scoring::build_full_audit_report("r".into(),"测试".into(),"2026-11-27".into(),AuditTier::Quick,"saved_baseline".into(),&summary,"待测".into(),ProtocolType::OpenAiChat,"https://example.com".into(),"fixture".into(),&records,&traces,false,None);
    assert_eq!(report.verdict,VerdictLevel::Inconclusive);
    assert!(report.red_line_alerts.iter().any(|a|a.code=="SAMPLING_PARAMETER_MISMATCH"));
    assert!(!report.red_line_alerts.iter().any(|a|a.code=="NATIVE_TOOL_MISSING"));
    assert!(report.probe_items.iter().all(|p|p.calibrated_similarity==0.0));
}

#[tokio::test]
async fn invalid_policies_and_insufficient_native_budget_fail_before_requesting() {
    let server=MockServer::start(|_|panic!("非法配置不应产生上游请求")).await;
    for (initial,max,retries) in [(0,32768,2),(32768,8192,2),(8192,262145,2),(8192,32768,5),(1024,1024,0)] {
        let mut endpoint=server.endpoint(ProtocolType::AnthropicMessages);
        endpoint.options.sampling=SamplingPolicy {initial_output_tokens:initial,max_output_tokens:max,max_budget_retries:retries,reasoning_mode:ReasoningMode::Enabled,..Default::default()};
        let trace=execute_probe_with_retry(&build_system_http_client(),&endpoint,&short_probe()).await;
        assert!(trace.error.is_some());
    }
    assert!(server.requests.lock().unwrap().is_empty());
    let mut endpoint=server.endpoint(ProtocolType::OpenAiChat);
    endpoint.base_url="https://api.deepseek.com/v1".into();
    assert_eq!(ExecutionPlan::for_probe(&endpoint,&short_probe()).unwrap().dialect,ApiDialect::DeepSeek);
    endpoint.base_url="https://api.deepseek.com.attacker.example/v1".into();
    assert_eq!(ExecutionPlan::for_probe(&endpoint,&short_probe()).unwrap().dialect,ApiDialect::OpenAi);
}

#[tokio::test]
async fn native_truncation_and_response_failure_preserve_their_actual_reason() {
    for (protocol,body,kind) in [
        (ProtocolType::AnthropicMessages,json!({"type":"message_delta","delta":{"stop_reason":"max_tokens"},"usage":{"output_tokens":8192}}),FailureKind::BudgetExhausted),
        (ProtocolType::GeminiNative,json!({"candidates":[{"finishReason":"MAX_TOKENS"}],"usageMetadata":{"candidatesTokenCount":8192}}),FailureKind::BudgetExhausted),
        (ProtocolType::OpenAiResponses,json!({"type":"response.failed","response":{"status":"failed","error":{"code":"server_error","message":"test-secret-never-persist"},"usage":{"input_tokens":80,"output_tokens":2}}}),FailureKind::Upstream),
        (ProtocolType::OpenAiResponses,json!({"type":"response.incomplete","response":{"status":"incomplete","incomplete_details":{"reason":"content_filter"},"usage":{"output_tokens":3}}}),FailureKind::ContentFiltered),
        (ProtocolType::OpenAiResponses,json!({"type":"error","error":{"code":"test-secret-never-persist"}}),FailureKind::Upstream),
    ] {
        let server=MockServer::start(move |_|MockResponse::sse(format!("data: {body}\n\n"))).await;
        let mut endpoint=server.endpoint(protocol);endpoint.options.sampling.max_budget_retries=0;
        let trace=execute_probe_with_retry(&build_system_http_client(),&endpoint,&short_probe()).await;
        assert_eq!(trace.diagnostics.failure_kind,Some(kind));
        assert_eq!(server.requests.lock().unwrap().len(),1);
        assert!(!serde_json::to_string(&trace).unwrap().contains("test-secret-never-persist"));
    }
}

#[test]
fn baseline_rejects_missing_and_mismatched_sampling_evidence() {
    let (summary,probes,_)=crate::regression_tests::fixture();
    let good=PortableBaselineBundle {format_version:crate::baseline::BASELINE_FORMAT.into(),exported_at:"2026-11-27".into(),summary,probes};
    for failure in 0..6 {
        let mut bad=good.clone();
        match failure {
            0=>bad.probes[0].probe.execution=None,
            1=>bad.probes[0].official_primary.diagnostics.request.plan=None,
            2=>bad.probes[0].probe.execution.as_mut().unwrap().output_tokens=262145,
            3=>bad.probes[0].official_primary.usage.output_tokens=Some(8193),
            4=>bad.summary.sampling.initial_output_tokens=16384,
            _=>bad.probes.iter_mut().find_map(|r|r.official_secondary.as_mut()).unwrap().diagnostics.request.parameters=json!({"temperature":2.0}),
        }
        assert!(crate::baseline::validate_bundle(&mut bad).is_err(),"非法证据 {failure}");
    }
}

#[tokio::test]
async fn json_and_network_failures_keep_safe_diagnostics_and_bounded_retries() {
    for body in ["{test-secret-never-persist",r#"{"error":{"type":"invalid_request_error","message":"test-secret-never-persist"}}"#] {
        let server=MockServer::start(move |_|MockResponse {status:200,body:body.into(),content_type:"application/json",delay_ms:0}).await;
        let trace=execute_probe_with_retry(&build_system_http_client(),&server.endpoint(ProtocolType::OpenAiChat),&short_probe()).await;
        assert!(trace.error.is_some());
        assert_eq!(trace.diagnostics.http_status,Some(200));
        assert!(!serde_json::to_string(&trace).unwrap().contains("test-secret-never-persist"));
        assert_eq!(trace.diagnostics.attempts.len(),1);
    }
    let server=MockServer::start(|_|chat("答案","stop",1)).await;
    let endpoint=server.endpoint(ProtocolType::OpenAiChat);
    drop(server);tokio::task::yield_now().await;
    let client=reqwest::Client::builder().no_proxy().timeout(std::time::Duration::from_millis(100)).build().unwrap();
    let trace=execute_probe_with_retry(&client,&endpoint,&short_probe()).await;
    assert_eq!(trace.diagnostics.failure_kind,Some(FailureKind::Network));
    assert_eq!(trace.diagnostics.attempts.len(),3);
    assert!(trace.diagnostics.attempts.iter().all(|a|a.request.plan.as_ref().unwrap().output_tokens==8192));
}
