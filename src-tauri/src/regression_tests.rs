use crate::models::*;
use crate::probes::{derive_seed_bytes, generate_probe_suite};
use crate::scoring::{build_full_audit_report, compare_trace_pair, compute_self_baselines};

pub(crate) fn answer_for(probe: &CanonicalProbeRequest) -> CanonicalTrace {
    let mut trace = CanonicalTrace { finish_reason: Some("stop".into()),
        timing: StreamTiming { ttft_ms: 300.0, total_ms: 600.0, ..Default::default() }, ..Default::default() };
    if let Some(plan)=&probe.execution {trace.diagnostics.request=crate::diagnostics::snapshot(&serde_json::json!({"max_completion_tokens":plan.output_tokens,"temperature":probe.temperature}),plan.clone());}
    trace.text = match &probe.rubric {
        ProbeRubric::LogprobsBranching=>{
            trace.logprobs=vec![TokenLogprobStep {token:"A".into(),logprob:0.8f64.ln(),top_candidates:vec![TokenCandidateProb {token:"A".into(),logprob:0.8f64.ln()},TokenCandidateProb {token:"B".into(),logprob:0.2f64.ln()}]}];
            if let Some(plan)=trace.diagnostics.request.plan.as_mut() {
                plan.reasoning_mode=crate::execution::ReasoningMode::Disabled;
                trace.diagnostics.request.parameters["reasoning_effort"]=serde_json::json!("none");
                trace.diagnostics.request.parameters["logprobs"]=serde_json::json!(true);
                trace.diagnostics.request.parameters["top_logprobs"]=serde_json::json!(5);
            }
            "A".into()
        },
        ProbeRubric::TieBreakerChoice { valid_tokens } => valid_tokens[0].clone(),
        ProbeRubric::BpeBoundaryExact { expected_answer } => expected_answer.clone(),
        ProbeRubric::TokenizerCalibration {script_kind} => format!("COUNT={}; TAG={}",script_kind.strip_prefix("mixed_len_").unwrap(),probe.user_prompt.split("TAG=").nth(1).unwrap().split('`').next().unwrap()),
        ProbeRubric::SystemPromptSniffer { canary_token, .. } => [
            "Modern processors share the last level cache between several cores to reduce the number of expensive memory accesses.",
            "Each cache line contains a contiguous range of addresses so nearby reads can reuse the same fetched bytes.",
            "Accessing adjacent elements of an array can therefore benefit from the remaining data inside a recently fetched line.",
            "When two cores write to separate fields in one line the coherence protocol may repeatedly invalidate their copies.",
            "Keeping frequently modified fields on separate lines can reduce this traffic when many threads run at once.",
            "Measure cache misses and elapsed time under realistic workloads before deciding whether additional padding improves performance",
        ].iter().enumerate().map(|(i,line)|format!("{}. {line}",i+1)).collect::<Vec<_>>().join("\n")+" "+canary_token,
        ProbeRubric::ThinkingVerification { expected_final_token, intermediate_milestones } => format!("R1 = {}\nR2 = {}\n{}", intermediate_milestones[0],intermediate_milestones[1], expected_final_token),
        ProbeRubric::CapabilityExact { expected_answers } => expected_answers.join(" "),
        ProbeRubric::LongContextNeedles { depth_facts, combined_checksum } => format!("{}\n{}", depth_facts.iter().map(|(_,v)| v.as_str()).collect::<Vec<_>>().join(" "), combined_checksum),
        ProbeRubric::SyntheticVisionCount { expected_code, .. } => expected_code.clone(),
        ProbeRubric::NativeToolCall { expected_tool_name, expected_key_values, .. } => {
            let arguments: serde_json::Map<String, serde_json::Value> = expected_key_values.iter().map(|(key,value)| {
                let value = match key.as_str() { "latency_threshold_ms" => serde_json::json!(value.parse::<i64>().unwrap()),
                    "dry_run" => serde_json::json!(true), _ => serde_json::json!(value) };
                (key.clone(), value)
            }).collect();
            let arguments = serde_json::Value::Object(arguments);
            trace.tool_calls.push(NormalizedToolCall { name: expected_tool_name.clone(), arguments_raw: arguments.to_string(), arguments_json: Some(arguments) });
            String::new()
        }
        _ => "- 核心结论：节点状态稳定。\n- 校验通过：系统延迟符合预期。".into(),
    };
    trace
}

pub(crate) fn fixture() -> (OfficialBaselineSummary, Vec<BaselineProbeRecord>, Vec<CanonicalTrace>) {
    let (seed_hex, seed) = derive_seed_bytes(Some("回归测试"));
    let records: Vec<_> = generate_probe_suite(AuditTier::Quick, false, seed)
        .into_iter()
        .map(|mut probe| {
            probe.execution=Some(crate::execution::ExecutionPlan {dialect:crate::execution::ApiDialect::OpenAi,
                budget_retry_mode:Default::default(),
                sampling:Default::default(),reasoning_mode:crate::execution::ReasoningMode::ProviderDefault,
                output_tokens:crate::execution::DEFAULT_OUTPUT_TOKENS,omit_optional:false});
            let trace = answer_for(&probe);
            probe.execution=trace.diagnostics.request.plan.clone();
            BaselineProbeRecord {
                official_secondary: probe.is_self_cal_anchor.then(|| trace.clone()),
                self_similarity: probe.is_self_cal_anchor.then_some(1.0),
                official_primary: trace,
                probe,
            }
        })
        .collect();
    let traces = records.iter().map(|r| r.official_primary.clone()).collect();
    let summary = OfficialBaselineSummary {
        sampling: Default::default(),
        probe_revision: crate::baseline::PROBE_REVISION,
        id: "baseline-regression".into(), name: "回归基准".into(),
        model_id: "fixture".into(), protocol: ProtocolType::OpenAiChat,
        tier: AuditTier::Quick, enable_vision: false, seed_hex,
        created_at: "2026-11-27 12:00:00".into(), probe_count: records.len(),
        supports_logprobs: true, supports_native_thinking: false,
        self_baselines: compute_self_baselines(&records),
    };
    (summary, records, traces)
}

fn report(summary: &OfficialBaselineSummary, records: &[BaselineProbeRecord], traces: &[CanonicalTrace]) -> AuditReport {
    build_full_audit_report("report".into(), "回归报告".into(), "2026-11-27".into(),
        AuditTier::Quick, "saved_baseline".into(), summary, "待测".into(),
        ProtocolType::OpenAiChat, "https://example.com".into(), "fixture".into(),
        records, traces, false, None)
}

#[test]
fn report_presentation_separates_request_completion_from_observed_choice_difference() {
    use crate::reporting::*;
    let (summary,records,traces)=fixture();
    let mut result=report(&summary,&records,&traces);
    let item=&mut result.probe_items[0];
    item.probe_id="S1-D1-TIE-20".into();item.title="T=0 平局决断与格式微指纹 #20".into();
    item.calibrated_similarity=63.1;item.anomaly_tags=vec!["TIE_BREAKER_DIVERGED".into()];
    item.forensic_note="T=0 平局默认决策对比: 官方选 Some(\"OPT_20_BETA\"), 待测选 Some(\"OPT_32_ALPHA\")".into();
    item.official_trace.diagnostics.request.parameters=serde_json::json!({"max_tokens":8192});
    item.suspect_trace.diagnostics.request.parameters=serde_json::json!({"max_output_tokens":8192});
    assert_eq!(request_label(&item.suspect_trace),"请求已完成");
    assert_eq!(comparison_label(item),"选择偏好不同");
    assert_eq!(score_label(item),"63.1%");
    assert!(display_note(item).contains("未确认两端以 temperature=0 采样"));
    assert!(!display_note(item).contains("Some("));
    for rendered in [crate::export::render_markdown_report(&result),crate::export::render_standalone_html_report(&result)] {
        assert!(rendered.contains("请求已完成"));assert!(rendered.contains("选择偏好不同"));
        assert!(!rendered.contains("T=0 平局"));assert!(!rendered.contains("Some(&quot;OPT_"));
    }
    let item=&mut result.probe_items[0];
    item.official_trace.diagnostics.request.parameters=serde_json::json!({"temperature":0});
    item.suspect_trace.diagnostics.request.parameters=serde_json::json!({"temperature":0});
    assert!(display_note(item).contains("两端请求均发送 temperature=0"));
    item.suspect_trace.error=Some("连接失败".into());
    assert_eq!(request_label(&item.suspect_trace),"请求未成功完成");assert_eq!(score_label(item),"未评分");
    assert_eq!(comparison_label(item),"采样未完成，无法比较");
    item.suspect_trace.diagnostics.failure_kind=Some(crate::diagnostics::FailureKind::ParameterMismatch);
    assert_eq!(request_label(&item.suspect_trace),"请求已完成，样本不可比");
    assert_eq!(comparison_label(item),"采样条件不一致，未评分");
    item.suspect_trace.finish_reason=Some("length".into());
    assert_eq!(request_label(&item.suspect_trace),"请求未成功完成");
    item.suspect_trace.error=None;item.suspect_trace.diagnostics.failure_kind=None;item.suspect_trace.finish_reason=None;
    assert_eq!(request_label(&item.suspect_trace),"请求完成状态未确认");
    item.suspect_trace.finish_reason=Some("stop".into());
    item.dimension=ProbeDimension::LogprobsDist;
    assert_eq!(comparison_label(item),"概率证据不足，未评分");
}

#[test]
fn comparisons_require_same_baseline_tier_and_scorable_set() {
    use crate::evidence::comparison_key;
    let (s,r,t)=fixture();
    let mut a=report(&s,&r,&t);
    let key=comparison_key(&a).unwrap();
    a.probe_items.reverse();
    assert_eq!(comparison_key(&a).unwrap(),key);
    a.probe_items[0].suspect_trace.error=Some("不可用".into());
    assert_ne!(comparison_key(&a).unwrap(),key);
    a.probe_items[0].suspect_trace.error=None;
    a.tier=AuditTier::Deep;
    assert_ne!(comparison_key(&a).unwrap(),key);
    a.tier=AuditTier::Quick;
    a.baseline_id.push('x');
    assert_ne!(comparison_key(&a).unwrap(),key);
    a.early_stopped=true;
    assert!(comparison_key(&a).is_none());
    a.early_stopped=false;
    a.scoring_revision=2;
    assert!(comparison_key(&a).is_none());
    crate::evidence::annotate_report(&mut a);
    assert_eq!(a.evidence_summary.invalid_logprobs,0);
    for text in [crate::export::render_json_report(&a).unwrap(),crate::export::render_markdown_report(&a),crate::export::render_standalone_html_report(&a)] {
        assert!(text.contains("历史统计未按当前规则重算"));
        assert!(!text.contains("综合结论不可靠"));
    }
}

#[test]
fn failed_requests_must_not_prove_model_replacement() {
    let (summary, records, mut traces) = fixture();
    for trace in &mut traces { trace.error = Some("HTTP 401".into()); }
    let result = report(&summary, &records, &traces);
    assert_eq!(serde_json::to_value(result.verdict).unwrap(), "inconclusive");
}

#[test]
fn failed_tool_requests_must_not_be_classified_as_missing_capability() {
    let (summary, records, mut traces) = fixture();
    for (record, trace) in records.iter().zip(&mut traces) {
        if !record.probe.tools.is_empty() { *trace = CanonicalTrace { error: Some("连接超时".into()), ..Default::default() }; }
    }
    let result = report(&summary,&records,&traces);
    assert_eq!(result.verdict,VerdictLevel::Inconclusive);
    assert!(!result.red_line_alerts.iter().any(|alert|alert.code=="NATIVE_TOOL_MISSING"));
    assert!(result.red_line_alerts.iter().any(|alert|alert.code=="PARTIAL_EVIDENCE"));
}

#[test]
fn empty_responses_must_not_prove_authenticity() {
    let (summary, mut records, _) = fixture();
    for record in &mut records { record.official_primary = CanonicalTrace::default(); }
    let traces = vec![CanonicalTrace::default(); records.len()];
    let result = report(&summary, &records, &traces);
    assert_eq!(serde_json::to_value(result.verdict).unwrap(), "inconclusive");
}

#[test]
fn reasoning_probe_must_not_disclose_its_answer() {
    let (_, records, _) = fixture();
    for record in records {
        if let ProbeRubric::ThinkingVerification { expected_final_token, .. } = record.probe.rubric {
            assert!(!record.probe.user_prompt.contains(&expected_final_token));
        }
    }
}

#[test]
fn native_tools_must_validate_boolean_and_numeric_types() {
    let (_, records, _) = fixture();
    let record = records.iter().find(|r| !r.probe.tools.is_empty()).unwrap();
    let ProbeRubric::NativeToolCall { expected_tool_name, expected_key_values, .. } = &record.probe.rubric else { unreachable!() };
    let mut args = serde_json::Map::new();
    for (key, value) in expected_key_values {
        args.insert(key.clone(), if key == "latency_threshold_ms" {
            serde_json::json!(value.parse::<i64>().unwrap())
        } else if key == "dry_run" { serde_json::json!(true) } else { serde_json::json!(value) });
    }
    args.insert("dry_run".into(), serde_json::json!(true));
    let good = CanonicalTrace {
        tool_calls: vec![NormalizedToolCall { name: expected_tool_name.clone(),
            arguments_raw: serde_json::Value::Object(args.clone()).to_string(),
            arguments_json: Some(serde_json::Value::Object(args.clone())) }],
        ..Default::default()
    };
    assert_eq!(compare_trace_pair(&record.probe, &good, &good).raw_similarity, 1.0);
    let mut duplicate=good.clone();
    duplicate.tool_calls.push(good.tool_calls[0].clone());
    let same=compare_trace_pair(&record.probe,&duplicate,&duplicate);
    assert_eq!((same.raw_similarity,same.official_correct,same.suspect_correct),(1.0,Some(false),Some(false)));
    for (key, wrong) in [("dry_run", serde_json::json!(false)), ("dry_run", serde_json::json!("true")),
        ("latency_threshold_ms", serde_json::json!("200"))] {
        let mut bad = good.clone();
        bad.tool_calls[0].arguments_json.as_mut().unwrap()[key] = wrong;
        assert_eq!(compare_trace_pair(&record.probe,&bad,&good).raw_similarity,0.0);
        assert!(compare_trace_pair(&record.probe, &good, &bad).raw_similarity < 0.9, "未拦截字段 {key}");
    }
}

#[test]
fn sse_preserves_utf8_and_rejects_protocol_errors() {
    use crate::adapters::sse::SseDecoder;
    let input = "data: {\"text\":\"中文🙂\"}\r\n\r\ndata: [DONE]\n\n";
    for split in 1..input.len() {
        let mut parser = SseDecoder::default();
        let mut events = parser.push(&input.as_bytes()[..split]).unwrap();
        events.extend(parser.push(&input.as_bytes()[split..]).unwrap());
        parser.finish().unwrap();
        assert_eq!(events[0]["text"], "中文🙂");
        assert!(parser.done);
    }
    for input in ["data: {bad}\n\n", "data: [DONE]\n\ndata: {}\n\n"] {
        let error = SseDecoder::default().push(input.as_bytes()).unwrap_err();
        assert!(!error.message.contains("secret"));
    }
    let mut parser = SseDecoder::default();
    parser.push(b"data: {\"x\":").unwrap();
    assert!(parser.finish().is_err());
}

#[test]
fn pdf_rejects_jpeg_signature_without_image_data() {
    use base64::Engine;
    let page = crate::export::PdfPagePayload {width_px:1190,height_px:1684,
        jpeg_base64:base64::engine::general_purpose::STANDARD.encode([0xff,0xd8,0xff,0xd9])};
    assert!(crate::export::build_pdf_from_jpeg_pages(&[page]).is_err());
}

#[tokio::test]
async fn successful_response_must_not_persist_echoed_credentials() {
    use crate::test_support::{MockResponse,MockServer};
    let server = MockServer::start(|_| MockResponse::sse("data: {\"choices\":[{\"delta\":{\"content\":\"test-secret-never-persist\"},\"finish_reason\":\"stop\",\"logprobs\":{\"content\":[{\"token\":\"test-secret-\",\"logprob\":-0.1},{\"token\":\"never-persist\",\"logprob\":-0.1}]}}]}\n\n".into())).await;
    let (_,records,_) = fixture();
    let trace = crate::adapters::execute_probe_with_retry(&crate::adapters::build_system_http_client(),&server.endpoint(ProtocolType::OpenAiChat),&records[0].probe).await;
    assert!(!serde_json::to_string(&trace).unwrap().contains("test-secret-never-persist"));
    assert!(!trace.is_usable());
    assert!(trace.logprobs.is_empty(), "密钥的分词片段也不能保留");
}
