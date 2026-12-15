use serde_json::{json,Value};
use crate::{models::*,adapters::{build_system_http_client,execute_probe_with_retry},probes::{generate_probe_suite,derive_seed_bytes},test_support::{MockServer,MockResponse}};

fn probabilities()->Value {json!([{"token":"a","logprob":-0.2,"top_logprobs":[{"token":"a","logprob":-0.2}]},{"token":"a","logprob":-0.2,"top_logprobs":[{"token":"a","logprob":-0.2}]}])}
fn sse(events:Vec<Value>)->MockResponse {MockResponse::sse(events.iter().map(|v|format!("data: {v}\n\n")).collect())}
fn probe()->CanonicalProbeRequest {generate_probe_suite(AuditTier::Quick,false,derive_seed_bytes(Some("证据修复")).1).into_iter().find(|p|p.request_logprobs).unwrap()}

#[tokio::test]
async fn responses_recovers_logprobs_from_each_documented_final_event_without_double_counting() {
    for source in ["text_done","part_done","item_done","completed","all","delta_and_all"] {
        let server=MockServer::start(move |_| {
            let lp=probabilities();
            let part=json!({"type":"output_text","text":"aa","logprobs":lp});
            let item=json!({"id":"m0","type":"message","content":[part]});
            let mut events=vec![json!({"type":"response.output_text.delta","item_id":"m0","output_index":0,"content_index":0,"delta":"aa","logprobs":if source=="delta_and_all" {lp.clone()} else {json!([])}})];
            if matches!(source,"text_done"|"all"|"delta_and_all") {events.push(json!({"type":"response.output_text.done","item_id":"m0","output_index":0,"content_index":0,"text":"aa","logprobs":lp}));}
            if matches!(source,"part_done"|"all"|"delta_and_all") {events.push(json!({"type":"response.content_part.done","item_id":"m0","output_index":0,"content_index":0,"part":part}));}
            if matches!(source,"item_done"|"all"|"delta_and_all") {events.push(json!({"type":"response.output_item.done","output_index":0,"item":item}));}
            events.push(json!({"type":"response.completed","response":{"status":"completed","output":if matches!(source,"completed"|"all"|"delta_and_all") {json!([item])} else {json!([])},"usage":{"input_tokens":10,"output_tokens":2}}}));
            sse(events)
        }).await;
        let trace=execute_probe_with_retry(&build_system_http_client(),&server.endpoint(ProtocolType::OpenAiResponses),&probe()).await;
        assert!(trace.is_usable(),"{source}: {:?}",trace.error);
        assert_eq!(trace.logprobs.len(),2,"{source} 应保留重复的真实 token，但不能重复累计完成快照");
    }
}

#[tokio::test]
async fn completed_probability_snapshot_preserves_output_and_content_order() {
    let server=MockServer::start(|_|sse(vec![
        json!({"type":"response.output_text.delta","output_index":1,"content_index":0,"delta":"a","logprobs":[{"token":"a","logprob":-1.0}]}),
        json!({"type":"response.output_text.delta","output_index":0,"content_index":1,"delta":"a","logprobs":[{"token":"b","logprob":-1.0}]}),
        json!({"type":"response.completed","response":{"status":"completed","output":[{"type":"message","content":[{"type":"output_text","text":"a","logprobs":[{"token":"x","logprob":-0.2}]},{"type":"output_text","text":"a","logprobs":[{"token":"b","logprob":-0.2}]}]},{"type":"message","content":[{"type":"output_text","text":"a","logprobs":[{"token":"a","logprob":-0.2}]}]}]}})
    ])).await;
    let trace=execute_probe_with_retry(&build_system_http_client(),&server.endpoint(ProtocolType::OpenAiResponses),&probe()).await;
    assert_eq!(trace.logprobs.iter().map(|p|p.token.as_str()).collect::<Vec<_>>(),["x","b","a"]);
    assert!(trace.logprobs.iter().all(|p|p.logprob== -0.2));
}

#[tokio::test]
async fn reference_locked_budget_retries_without_changing_the_comparison_conditions() {
    use std::sync::{Arc,atomic::{AtomicUsize,Ordering}};
    use crate::execution::{ExecutionPlan,BudgetRetryMode};
    for succeeds in [true,false] {
        let count=Arc::new(AtomicUsize::new(0));let calls=count.clone();
        let server=MockServer::start(move |body| {
            let exhausted=!succeeds||calls.fetch_add(1,Ordering::SeqCst)==0;
            sse(vec![json!({"choices":[{"delta":{"content":"部分答案"},"finish_reason":if exhausted {"length"} else {"stop"}}],"usage":{"completion_tokens":if exhausted {body["max_completion_tokens"].as_u64().unwrap()} else {1309}}})])
        }).await;
        let endpoint=server.endpoint(ProtocolType::OpenAiChat);let mut probe=probe();
        let mut plan=ExecutionPlan::for_probe(&endpoint,&probe).unwrap();plan.budget_retry_mode=BudgetRetryMode::FixedReference;probe.execution=Some(plan);
        let trace=execute_probe_with_retry(&build_system_http_client(),&endpoint,&probe).await;
        assert_eq!(trace.is_usable(),succeeds);
        let requests=server.requests.lock().unwrap();assert_eq!(requests.len(),if succeeds {2} else {3});
        assert!(requests.iter().all(|r|r["max_completion_tokens"]==8192));
        if !succeeds {assert!(trace.error.unwrap().contains("基准"));}
    }
}

fn deep_fixture()->(OfficialBaselineSummary,Vec<BaselineProbeRecord>,Vec<CanonicalTrace>) {
    let (mut summary,old,_)=crate::regression_tests::fixture();
    let records:Vec<_>=generate_probe_suite(AuditTier::Deep,true,derive_seed_bytes(Some("100条证据复现")).1).into_iter().map(|mut p| {
        p.execution=old[0].probe.execution.clone();let t=crate::regression_tests::answer_for(&p);
        p.execution=t.diagnostics.request.plan.clone();
        BaselineProbeRecord {official_secondary:p.is_self_cal_anchor.then(||t.clone()),self_similarity:p.is_self_cal_anchor.then_some(1.0),probe:p,official_primary:t}
    }).collect();
    let traces=records.iter().map(|r|r.official_primary.clone()).collect();
    summary.tier=AuditTier::Deep;summary.enable_vision=true;summary.probe_count=records.len();summary.self_baselines=crate::scoring::compute_self_baselines(&records);
    (summary,records,traces)
}

fn report(summary:&OfficialBaselineSummary,records:&[BaselineProbeRecord],traces:&[CanonicalTrace])->AuditReport {
    crate::scoring::build_full_audit_report("r".into(),"证据资格回归".into(),"2026-11-27".into(),summary.tier,"saved_baseline".into(),summary,"待测".into(),ProtocolType::OpenAiResponses,"https://example.com".into(),"fixture".into(),records,traces,false,None)
}

#[test]
fn counterexamples_cannot_inflate_the_verdict() {
    let (mut summary,mut records,mut traces)=deep_fixture();
    for (i,r) in records.iter_mut().enumerate() {
        r.official_primary.usage.input_tokens=Some((i as u32+1)*100);
        traces[i].usage.input_tokens=r.official_primary.usage.input_tokens;
    }
    let original=report(&summary,&records,&traces);
    assert_eq!(original.verdict,VerdictLevel::Authentic);
    let mut meter=traces.clone();
    for t in &mut meter {t.usage.input_tokens=t.usage.input_tokens.map(|v|v*11/10);}
    let changed=report(&summary,&records,&meter);
    assert_eq!(changed.verdict,original.verdict);
    assert_eq!(changed.calibrated_similarity,original.calibrated_similarity);
    assert!(changed.red_line_alerts.iter().any(|a|a.code=="TOKENIZER_MISMATCH"));
    let mut wrong=traces.clone();
    for (r,t) in records.iter().zip(&mut wrong) {
        if r.probe.dimension==ProbeDimension::ThinkingChain {t.text.push('0');}
    }
    let failure=report(&summary,&records,&wrong);
    assert_eq!(failure.dimension_scores[3].calibrated_similarity,0.0);
    assert_ne!(failure.verdict,VerdictLevel::Authentic);
    for (r,t) in records.iter().zip(&mut traces) {
        if r.probe.dimension==ProbeDimension::LexicalStyle {t.text="changed".into();}
    }
    summary.self_baselines[0].mean_self_sim=0.25;
    let noisy=report(&summary,&records,&traces);
    assert_eq!(noisy.dimension_scores[0].raw_similarity,noisy.dimension_scores[0].calibrated_similarity);
    assert!(noisy.dimension_scores[0].calibrated_similarity<100.0);
}

#[test]
fn diagnostic_only_changes_do_not_move_scores_and_shared_failures_are_visible() {
    let (s,records,mut traces)=deep_fixture();
    let baseline=report(&s,&records,&traces);
    for (r,t) in records.iter().zip(&mut traces) {
        if r.probe.dimension==ProbeDimension::ThinkingChain {
            t.thinking_text=Some("协议摘要".into());
            t.has_native_thinking_block=true;
        }
    }
    let visible=report(&s,&records,&traces);
    assert_eq!(baseline.calibrated_similarity,visible.calibrated_similarity);
    assert_eq!(visible.verdict,VerdictLevel::Authentic);
    assert!(visible.red_line_alerts.iter().any(|a|a.code=="NATIVE_THINKING_MISSING"));
    let mut records=records;
    for (r,t) in records.iter_mut().zip(&mut traces) {
        if r.probe.image_png_base64.is_some() {
            t.text.push('0');
            r.official_primary.text.clone_from(&t.text);
        }
    }
    let result=report(&s,&records,&traces);
    let task=result.dimension_scores[5].tasks.iter().find(|t|t.name=="视觉计数").unwrap();
    assert_eq!((task.official_correct,task.suspect_correct,task.similarity),(Some(0),Some(0),Some(0.0)));
    assert_ne!(result.verdict,VerdictLevel::Authentic);
    assert_eq!(result.evidence_summary.scored,100);
    for text in [crate::export::render_markdown_report(&result),crate::export::render_standalone_html_report(&result)] {
        assert!(text.contains("官方正确 0/4，待测正确 0/4"));
    }
}

#[test]
fn coverage_includes_exactly_eighty_percent_but_not_a_missing_task() {
    let (s,records,mut traces)=deep_fixture();
    let mut unavailable=0;
    for (r,t) in records.iter().zip(&mut traces) {
        if matches!(r.probe.rubric,ProbeRubric::CapabilityExact{..}) && unavailable<4 {
            t.error=Some("超时".into());
            unavailable+=1;
        }
    }
    let result=report(&s,&records,&traces);
    assert_eq!(result.dimension_scores[4].probe_count,16);
    assert!(result.dimension_scores[4].active);
    assert_eq!(result.verdict,VerdictLevel::Authentic);
    let (mut s,mut plan,mut traces)=deep_fixture();
    let mut keep=3;
    for (r,t) in plan.iter_mut().zip(&mut traces) {
        if r.probe.image_png_base64.is_some() {
            if keep>0 {r.probe.dimension=ProbeDimension::LexicalStyle;keep-=1;}
            else {t.error=Some("缺少视觉证据".into());}
        }
    }
    s.self_baselines=crate::scoring::compute_self_baselines(&plan);
    let partial=report(&s,&plan,&traces);
    assert_eq!(partial.verdict,VerdictLevel::Inconclusive);
}

#[test]
fn counterexamples_require_eighty_percent_in_every_planned_dimension() {
    let (s,records,traces)=deep_fixture();
    for remaining in [0,1,14,15,18] {
        let mut partial=traces.clone();
        for (_,t) in records.iter().zip(&mut partial).filter(|(r,_)|r.probe.request_logprobs).skip(remaining) {
            t.logprobs.clear();
        }
        let mut result=report(&s,&records,&partial);
        crate::evidence::annotate_report(&mut result);
        assert_eq!(result.evidence_summary.scored,82+remaining);
        assert_eq!(result.verdict==VerdictLevel::Inconclusive,remaining<15);
        assert_eq!(result.dimension_scores[1].active,remaining>=15);
        if remaining<15 {
            assert_eq!((result.calibrated_similarity,result.ci_95_high),(0.0,0.0));
            let json:Value=serde_json::from_str(&crate::export::render_json_report(&result).unwrap()).unwrap();
            for field in ["calibrated_similarity","raw_similarity","ci_95_low","ci_95_high"] {
                assert_eq!(json.get(field),Some(&Value::Null));
            }
            assert_eq!(json["dimension_scores"][1]["probe_count"],remaining);
            assert!(result.probe_items.iter().filter(|p|p.dimension==ProbeDimension::LogprobsDist).all(|p|p.cluster_label=="unclassified"));
        }
    }
    let mut partial=traces.clone();
    for (r,t) in records.iter().zip(&mut partial) {
        if r.probe.dimension==ProbeDimension::CapabilityTool {t.error=Some("超时".into());}
    }
    let result=report(&s,&records,&partial);
    assert_eq!(result.evidence_summary.scored,80);
    assert_eq!(result.verdict,VerdictLevel::Inconclusive);
}

#[test]
fn missing_probability_samples_do_not_enter_dimensions_or_clusters() {
    let (summary,records,mut traces)=deep_fixture();
    for (record,trace) in records.iter().zip(&mut traces) {if record.probe.dimension==ProbeDimension::LogprobsDist {trace.logprobs.clear();}}
    crate::diagnostics::set_failure(&mut traces[0],crate::diagnostics::FailureKind::ParameterMismatch,None);
    let result=report(&summary,&records,&traces);
    assert_eq!(result.dimension_scores.iter().find(|d|d.dimension==ProbeDimension::LogprobsDist).unwrap().probe_count,0);
    assert!(result.probe_items.iter().filter(|p|p.dimension==ProbeDimension::LogprobsDist).all(|p|p.cluster_label=="unclassified"));
    assert!(result.red_line_alerts.iter().any(|a|a.evidence.contains("81/100")));
    assert_eq!(result.evidence_summary.total,100);assert_eq!(result.evidence_summary.scored,81);
    assert_eq!(result.evidence_summary.missing_logprobs,18);assert_eq!(result.evidence_summary.parameter_mismatch,1);
    assert_eq!(result.probe_items.iter().filter(|p|crate::reporting::score_available(p)).count(),81);
    assert_eq!(result.probe_items.iter().filter(|p|p.cluster_label!="unclassified").count(),81);
}

#[tokio::test]
async fn probability_snapshots_preserve_valid_deltas_and_reject_selected_malformed_data() {
    for mode in ["empty_done","malformed","recovered","empty_sources"] {
        let server=MockServer::start(move |_| {
            let delta=if mode=="empty_sources" {json!([])} else if mode=="recovered" {json!([{"token":"a","logprob":"bad"}])} else {probabilities()};
            let done=if mode=="malformed" {json!([{"token":"a","logprob":"bad"}])} else if mode=="recovered" {probabilities()} else {json!([])};
            sse(vec![json!({"type":"response.output_text.delta","output_index":0,"content_index":0,"delta":"aa","logprobs":delta}),
                json!({"type":"response.output_text.done","output_index":0,"content_index":0,"text":"aa","logprobs":done}),
                json!({"type":"response.completed","response":{"status":"completed","output":[]}})])
        }).await;
        let trace=execute_probe_with_retry(&build_system_http_client(),&server.endpoint(ProtocolType::OpenAiResponses),&probe()).await;
        assert!(trace.is_usable());
        let diagnostics=trace.diagnostics.logprobs.as_ref().unwrap();
        assert!(diagnostics.requested);assert_eq!(diagnostics.malformed,mode=="malformed");
        assert_eq!(diagnostics.parsed_tokens,if matches!(mode,"malformed"|"empty_sources") {0} else {2});
        let mut reference=trace.clone();reference.logprobs=vec![TokenLogprobStep {token:"a".into(),logprob:-0.2,top_candidates:vec![]}];
        reference.diagnostics.logprobs.as_mut().unwrap().malformed=false;
        let status=crate::evidence::pair_status(ProbeDimension::LogprobsDist,&reference,&trace);
        // 解析成功仍需验证单字母正文和候选分布。
        assert_eq!(status,if mode=="empty_sources" {crate::evidence::ScoringStatus::MissingLogprobs} else {crate::evidence::ScoringStatus::InvalidLogprobs});
    }
}

#[tokio::test]
async fn probability_snapshot_credential_reflection_is_never_persisted() {
    let server=MockServer::start(|_|sse(vec![json!({"type":"response.output_text.delta","delta":"安全正文"}),
        json!({"type":"response.output_text.done","logprobs":[{"token":"test-secret-never-persist","logprob":-0.2}]}),
        json!({"type":"response.completed","response":{"status":"completed"}})])).await;
    let trace=execute_probe_with_retry(&build_system_http_client(),&server.endpoint(ProtocolType::OpenAiResponses),&probe()).await;
    assert_eq!(trace.diagnostics.failure_kind,Some(crate::diagnostics::FailureKind::CredentialsReflected));
    assert!(!serde_json::to_string(&trace).unwrap().contains("test-secret-never-persist"));
    assert!(trace.logprobs.is_empty());
}

#[tokio::test]
async fn completion_only_content_still_provides_the_answer_and_probability_evidence() {
    for source in ["text","part","item","response"] {
        let server=MockServer::start(move |_| {
            let part=json!({"type":"output_text","text":"aa","logprobs":probabilities()});
            let item=json!({"type":"message","id":"m0","content":[part]});
            let event=match source {
                "text"=>json!({"type":"response.output_text.done","output_index":0,"content_index":0,"text":"aa","logprobs":probabilities()}),
                "part"=>json!({"type":"response.content_part.done","output_index":0,"content_index":0,"part":part}),
                "item"=>json!({"type":"response.output_item.done","output_index":0,"item":item}),
                _=>json!({"type":"response.completed","response":{"status":"completed","output":[item]}}),
            };
            sse(vec![event,json!({"type":"response.completed","response":{"status":"completed"}})])
        }).await;
        let trace=execute_probe_with_retry(&build_system_http_client(),&server.endpoint(ProtocolType::OpenAiResponses),&probe()).await;
        assert!(trace.is_usable(),"{source}: {:?}",trace.error);
        assert_eq!(trace.text,"aa");assert_eq!(trace.logprobs.len(),2);
    }
}

struct TestDatabase {directory:std::path::PathBuf,storage:crate::storage::AppStorage}
impl TestDatabase {
    fn new()->Self {
        let directory=std::env::temp_dir().join(format!("realmodel_test_{}",uuid::Uuid::new_v4()));
        let storage=crate::storage::AppStorage::new(&directory).unwrap();Self {directory,storage}
    }
}
impl Drop for TestDatabase {
    fn drop(&mut self) {
        // 仅清理本测试创建且仍位于系统临时目录内的数据库目录。
        if let (Ok(directory),Ok(root))=(self.directory.canonicalize(),std::env::temp_dir().canonicalize()) {
            if directory.parent()==Some(root.as_path()) {let _=std::fs::remove_dir_all(directory);}
        }
    }
}

#[tokio::test]
async fn saved_baseline_flow_locks_budget_and_never_resamples_the_official_endpoint() {
    use std::sync::{Arc,atomic::{AtomicBool,Ordering}};
    let seed="复用基准预算锁定";
    let probes=generate_probe_suite(AuditTier::Quick,false,derive_seed_bytes(Some(seed)).1);
    let target_prompt=probes[0].user_prompt.clone();
    let official=crate::test_support::model_server(ProtocolType::OpenAiChat,probes.clone(),false).await;
    let database=TestDatabase::new();let cancel=tokio_util::sync::CancellationToken::new();
    let request=RecordBaselineOnlyRequest {baseline_name:"固定预算基准".into(),official:official.endpoint(ProtocolType::OpenAiChat),tier:AuditTier::Quick,enable_vision:false,custom_seed:Some(seed.into())};
    let (summary,records)=crate::engine::record_official_baseline_flow(&request,&database.storage,&cancel,|_|{}).await.unwrap();
    assert!(records.iter().filter_map(|r|r.official_secondary.as_ref()).all(|t|t.diagnostics.request.plan.as_ref().unwrap().budget_retry_mode==crate::execution::BudgetRetryMode::FixedReference));
    let official_calls=official.requests.lock().unwrap().len();
    let first=Arc::new(AtomicBool::new(true));
    let suspect=MockServer::start(move |body| {
        let prompt=crate::test_support::prompt(&body);
        if prompt==target_prompt&&first.swap(false,Ordering::SeqCst) {return sse(vec![json!({"choices":[{"delta":{"content":"截断"},"finish_reason":"length"}],"usage":{"completion_tokens":8192}})]);}
        let p=probes.iter().find(|p|p.user_prompt==prompt).unwrap();
        MockResponse::sse(crate::test_support::stream_response(ProtocolType::OpenAiChat,&crate::regression_tests::answer_for(p)))
    }).await;
    let request=StartAuditRequest {report_title:None,official:OfficialReferenceInput::SavedBaseline {baseline_id:summary.id,strategy:BaselineReuseStrategy::SnapshotLock},suspect:suspect.endpoint(ProtocolType::OpenAiChat),tier:AuditTier::Quick,enable_vision:false,force_full_run:true,custom_seed:None};
    let result=crate::engine::execute_full_audit(request,&database.storage,&cancel,|_|{}).await.unwrap();
    assert_eq!(result.evidence_summary.scored,18);assert_eq!(result.evidence_summary.parameter_mismatch,0);
    assert_eq!(result.probe_items[0].suspect_trace.timing.retry_count,1);
    assert_eq!(official.requests.lock().unwrap().len(),official_calls);
    assert!(suspect.requests.lock().unwrap().iter().all(|body|body["max_completion_tokens"]==8192));
}

#[tokio::test]
async fn repeated_delta_tokens_and_late_snapshots_never_change_the_answer_length() {
    for late_delta in [false,true] {
        let server=MockServer::start(move |_| {
            let single=json!([{"token":"a","logprob":-0.2}]);
            let mut events=vec![json!({"type":"response.output_text.delta","output_index":0,"content_index":0,"delta":"a","logprobs":single}),json!({"type":"response.output_text.delta","output_index":0,"content_index":0,"delta":"a","logprobs":single})];
            if late_delta {events.extend([json!({"type":"response.output_text.done","output_index":0,"content_index":0,"text":"aa","logprobs":probabilities()}),json!({"type":"response.output_text.delta","output_index":0,"content_index":0,"delta":"a","logprobs":single})]);}
            events.push(json!({"type":"response.completed","response":{"status":"completed"}}));sse(events)
        }).await;
        let trace=execute_probe_with_retry(&build_system_http_client(),&server.endpoint(ProtocolType::OpenAiResponses),&probe()).await;
        assert_eq!(trace.text,"aa");assert_eq!(trace.logprobs.len(),2);
    }
}

#[tokio::test]
async fn complete_tool_snapshots_and_reasoning_output_indices_are_preserved() {
    let server=MockServer::start(|_|sse(vec![
        json!({"type":"response.output_text.delta","delta":"a","logprobs":[{"token":"a","logprob":-0.2}]}),
        json!({"type":"response.output_item.done","output_index":2,"item":{"id":"tool0","type":"function_call","name":"lookup","arguments":"{\"ok\":true}"}}),
        json!({"type":"response.completed","response":{"status":"completed","output":[{"type":"reasoning","summary":[]},{"type":"message","content":[{"type":"output_text","text":"a","logprobs":[{"token":"a","logprob":-0.2}]}]},{"id":"tool0","type":"function_call","name":"lookup","arguments":"{\"ok\":true}"}]}})
    ])).await;
    let trace=execute_probe_with_retry(&build_system_http_client(),&server.endpoint(ProtocolType::OpenAiResponses),&probe()).await;
    assert!(trace.is_usable());assert_eq!(trace.text,"a");assert_eq!(trace.logprobs.len(),1);assert_eq!(trace.tool_calls.len(),1);
    assert_eq!(trace.tool_calls[0].arguments_json.as_ref().unwrap()["ok"],true);
}

#[test]
fn evidence_statuses_cover_invalid_data_missing_calibration_and_specific_mismatch_reasons() {
    use crate::evidence::{self,ScoringStatus};
    let (summary,records,traces)=deep_fixture();let mut r=report(&summary,&records,&traces);
    let item=&mut r.probe_items[0];
    item.suspect_trace.diagnostics.request.plan.as_mut().unwrap().output_tokens=16384;
    evidence::assign_status(item,true);
    assert_eq!(item.scoring_status,Some(ScoringStatus::ParameterMismatch));
    assert!(item.scoring_note.as_ref().unwrap().contains("官方 8192，待测 16384"));
    item.suspect_trace=item.official_trace.clone();item.suspect_trace.text.clear();item.suspect_trace.tool_calls.clear();
    evidence::assign_status(item,true);assert_eq!(item.scoring_status,Some(ScoringStatus::EmptyResponse));
    item.suspect_trace=item.official_trace.clone();evidence::assign_status(item,false);assert_eq!(item.scoring_status,Some(ScoringStatus::MissingCalibration));
    let item=r.probe_items.iter_mut().find(|p|p.dimension==ProbeDimension::LogprobsDist).unwrap();
    item.suspect_trace.logprobs[0].logprob=1.0;evidence::assign_status(item,true);assert_eq!(item.scoring_status,Some(ScoringStatus::InvalidLogprobs));
    assert!(!crate::reporting::score_available(item));
    let d=crate::evidence::EvidenceSummary::from_items(&r.probe_items);
    assert_eq!(d.invalid_logprobs,1);assert_eq!(d.missing_calibration,1);assert_eq!(d.scored,98);
}

#[tokio::test]
async fn exhausted_calibration_keeps_reference_budget_and_explains_why_baseline_was_not_saved() {
    use std::sync::{Arc,atomic::{AtomicUsize,Ordering}};
    let seed="自洽预算耗尽";let probes=generate_probe_suite(AuditTier::Quick,false,derive_seed_bytes(Some(seed)).1);
    let target=probes[0].user_prompt.clone();let count=Arc::new(AtomicUsize::new(0));let calls=count.clone();
    let server=MockServer::start(move |body| {
        let prompt=crate::test_support::prompt(&body);
        if prompt==target&&calls.fetch_add(1,Ordering::SeqCst)>0 {return sse(vec![json!({"choices":[{"delta":{"content":"截断"},"finish_reason":"length"}],"usage":{"completion_tokens":8192}})]);}
        MockResponse::sse(crate::test_support::stream_response(ProtocolType::OpenAiChat,&crate::regression_tests::answer_for(probes.iter().find(|p|p.user_prompt==prompt).unwrap())))
    }).await;
    let db=TestDatabase::new();let cancel=tokio_util::sync::CancellationToken::new();
    let request=RecordBaselineOnlyRequest {baseline_name:"未完成校准".into(),official:server.endpoint(ProtocolType::OpenAiChat),tier:AuditTier::Quick,enable_vision:false,custom_seed:Some(seed.into())};
    let error=crate::engine::record_official_baseline_flow(&request,&db.storage,&cancel,|_|{}).await.unwrap_err();
    assert!(error.contains("自洽校准"));assert!(error.contains("8192"));assert!(error.contains("首次总输出预算"));
    assert_eq!(count.load(Ordering::SeqCst),4);assert!(db.storage.list_baselines().unwrap().is_empty());
    assert!(server.requests.lock().unwrap().iter().all(|r|r["max_completion_tokens"]==8192));
}

#[tokio::test]
async fn fixed_reference_budget_cannot_be_silently_increased_during_request_planning() {
    use crate::execution::*;
    let server=MockServer::start(|_|panic!("固定预算不足时不应发送请求")).await;
    let mut endpoint=server.endpoint(ProtocolType::OpenAiResponses);
    endpoint.options.sampling=SamplingPolicy {reasoning_mode:ReasoningMode::Enabled,initial_output_tokens:1024,max_output_tokens:4096,..Default::default()};
    let mut probe=generate_probe_suite(AuditTier::Quick,false,[0;32]).remove(0);let mut plan=ExecutionPlan::for_probe(&endpoint,&probe).unwrap();
    plan.output_tokens=1024;plan.budget_retry_mode=BudgetRetryMode::FixedReference;probe.execution=Some(plan);
    let trace=execute_probe_with_retry(&build_system_http_client(),&endpoint,&probe).await;
    assert!(trace.error.unwrap().contains("基准预算 1024"));assert!(server.requests.lock().unwrap().is_empty());
}

#[test]
fn evidence_gate_counts_only_scorable_samples_and_keeps_history_honest() {
    let (summary,records,mut traces)=deep_fixture();
    for (record,trace) in records.iter().zip(&mut traces) {if record.probe.dimension==ProbeDimension::LogprobsDist {trace.logprobs.clear();}}
    for trace in &mut traces[..3] {trace.error=Some("网络失败".into());}
    let mut result=report(&summary,&records,&traces);
    assert_eq!(result.evidence_summary.scored,79);assert_eq!(result.verdict,VerdictLevel::Inconclusive);
    result.scoring_revision=0;result.calibrated_similarity=99.0;result.evidence_summary=Default::default();
    result.red_line_alerts.push(RedLineAlert {code:"PARTIAL_EVIDENCE".into(),title:"旧计数".into(),severity:"warning".into(),evidence:"99/100".into()});
    crate::evidence::annotate_report(&mut result);
    assert_eq!(result.calibrated_similarity,99.0);assert_eq!(result.evidence_summary.scored,79);
    for rendered in [crate::export::render_markdown_report(&result),crate::export::render_standalone_html_report(&result)] {
        assert!(rendered.contains("79/100"));assert!(rendered.contains("历史统计未按当前规则重算"));assert!(!rendered.contains("99/100"));
    }
}

#[test]
fn d2_compares_probabilities_even_when_the_sampled_letters_differ() {
    use crate::scoring::{compare_trace_pair,probability::distribution};
    let (_,records,_)=crate::regression_tests::fixture();
    let record=records.iter().find(|r|r.probe.dimension==ProbeDimension::LogprobsDist).unwrap();
    let official=&record.official_primary;
    let score=|t: &CanonicalTrace|compare_trace_pair(&record.probe,official,t);
    let mut other=official.clone();
    other.text="B".into();
    other.logprobs[0].token="B".into();
    other.logprobs[0].logprob=0.2f64.ln();
    assert_eq!(score(&other).js_divergence,Some(0.0));
    assert_eq!(score(&other).raw_similarity,1.0);
    let mut opposite=official.clone();
    let step=&mut opposite.logprobs[0];
    step.logprob=0.2f64.ln();
    step.top_candidates[0].logprob=step.logprob;
    step.top_candidates[1].logprob=0.8f64.ln();
    assert!((score(&opposite).js_divergence.unwrap()-0.278071905).abs()<1e-8);
    assert!(score(&opposite).forensic_note.contains("比较 1 个位置"));
    other.logprobs[0].top_candidates.remove(0);
    assert!(distribution(&other).unwrap_err().contains("Top-K"));
    assert_eq!(score(&other).js_divergence,None);
    let mut mixed=official.clone();
    mixed.thinking_text=Some("独立生成的推理".into());
    assert!(distribution(&mixed).unwrap_err().contains("思考证据"));
    mixed.thinking_text=None;
    mixed.diagnostics.request.parameters["temperature"]=json!(0);
    assert!(distribution(&mixed).unwrap_err().contains("固定温度"));
    let mut mismatched=official.clone();
    mismatched.text="B".into();
    assert!(distribution(&mismatched).unwrap_err().contains("答案不一致"));
}

#[test]
fn unstable_anchor_excludes_d2_on_generation_reload_and_export() {
    let (mut summary,mut records,traces)=deep_fixture();
    records.iter_mut().find(|r|r.probe.dimension==ProbeDimension::LogprobsDist).unwrap().self_similarity=Some(0.89);
    summary.self_baselines=crate::scoring::compute_self_baselines(&records);
    let mut result=report(&summary,&records,&traces);
    for _ in 0..2 {
        assert_eq!(result.evidence_summary.scored,82);
        assert_eq!(result.evidence_summary.missing_calibration,18);
        let d=result.dimension_scores.iter().find(|d|d.dimension==ProbeDimension::LogprobsDist).unwrap();
        assert!(!d.active && d.weight_normalized==0.0 && d.probe_count==0);
        assert!(d.status_note.contains("89.0%"));
        assert!(result.probe_items.iter().filter(|p|p.dimension==d.dimension).all(|p|p.cluster_label=="unclassified"));
        crate::evidence::annotate_report(&mut result);
    }
    assert!(!crate::export::render_json_report(&result).unwrap().contains("reliability_warning"));
    result.scoring_revision=1;
    let historical=result.calibrated_similarity;
    crate::evidence::annotate_report(&mut result);
    assert_eq!(result.calibrated_similarity,historical);
    for text in [crate::export::render_json_report(&result).unwrap(),crate::export::render_markdown_report(&result),crate::export::render_standalone_html_report(&result)] {
        assert!(text.contains("综合结论不可靠"));
    }
}

#[tokio::test]
async fn rejected_d2_controls_allow_other_dimensions_but_never_a_quick_verdict() {
    use crate::test_support::{prompt, stream_response};
    let seed="拒绝概率控制";
    let suite=generate_probe_suite(AuditTier::Quick,false,derive_seed_bytes(Some(seed)).1);
    let protocol=ProtocolType::OpenAiChat;
    let target=crate::test_support::model_server(protocol,suite.clone(),false).await;
    let official=MockServer::start(move |body| {
        let input=prompt(&body);
        let p=suite.iter().find(|p|p.user_prompt==input).unwrap();
        if p.dimension==ProbeDimension::LogprobsDist {
            assert_eq!(body["reasoning_effort"],"none");
            assert_eq!(body["temperature"],1.0);
            assert_eq!(body["logprobs"],true);
            return MockResponse {status:400,body:"{}".into(),content_type:"application/json",delay_ms:0};
        }
        MockResponse::sse(stream_response(protocol,&crate::regression_tests::answer_for(p)))
    }).await;
    let db=TestDatabase::new();
    let cancel=tokio_util::sync::CancellationToken::new();
    let request=RecordBaselineOnlyRequest {baseline_name:"部分可测".into(),official:official.endpoint(protocol),tier:AuditTier::Quick,enable_vision:false,custom_seed:Some(seed.into())};
    let (baseline,_)=crate::engine::record_official_baseline_flow(&request,&db.storage,&cancel,|_|{}).await.unwrap();
    let request=StartAuditRequest {report_title:None,official:OfficialReferenceInput::SavedBaseline {baseline_id:baseline.id,strategy:BaselineReuseStrategy::SnapshotLock},suspect:target.endpoint(protocol),tier:AuditTier::Quick,enable_vision:false,force_full_run:true,custom_seed:None};
    let r=crate::engine::execute_full_audit(request,&db.storage,&cancel,|_|{}).await.unwrap();
    assert_eq!(r.evidence_summary.scored,14);
    assert_eq!(r.evidence_summary.request_failed,4);
    assert_eq!(r.verdict,VerdictLevel::Inconclusive);
}

#[tokio::test]
async fn bimodal_rechecks_have_a_hard_network_cap_and_do_not_change_evidence() {
    use crate::test_support::{prompt,stream_response};
    use std::sync::{Arc,Mutex};
    let seed="双峰复测";
    let protocol=ProtocolType::OpenAiChat;
    let probes=generate_probe_suite(AuditTier::Standard,false,derive_seed_bytes(Some(seed)).1);
    let official=crate::test_support::model_server(protocol,probes.clone(),false).await;
    let seen=Arc::new(Mutex::new(std::collections::HashMap::new()));
    let counts=seen.clone();
    let target=MockServer::start(move |body|{
        let text=prompt(&body);
        let p=probes.iter().find(|p|p.user_prompt==text).unwrap();
        let mut t=crate::regression_tests::answer_for(p);
        let mut calls=counts.lock().unwrap();
        let n=calls.entry(p.probe_id.clone()).or_insert(0);
        *n+=1;
        if *n>1 && p.probe_id.ends_with("01") {
            return MockResponse{status:429,body:"{}".into(),content_type:"application/json",delay_ms:0};
        }
        if *n==1 && matches!(p.rubric,ProbeRubric::ThinkingVerification{..}|ProbeRubric::CapabilityExact{..})
            && ["01","02","03","05"].iter().any(|suffix|p.probe_id.ends_with(*suffix)) {
            t.text.push('0');
        }
        MockResponse::sse(stream_response(protocol,&t))
    }).await;
    let db=TestDatabase::new();
    let req=StartAuditRequest{report_title:None,official:OfficialReferenceInput::LiveEndpoint{endpoint:official.endpoint(protocol),baseline_save_name:None},
        suspect:target.endpoint(protocol),tier:AuditTier::Standard,enable_vision:false,force_full_run:true,custom_seed:Some(seed.into())};
    let report=crate::engine::execute_full_audit(req,&db.storage,&tokio_util::sync::CancellationToken::new(),|_|{}).await.unwrap();
    assert!(report.dilution.is_diluted_bimodal,"{}",report.dilution.summary);
    assert_eq!(report.repeat_checks.len(),6);
    assert_eq!(report.evidence_summary.scored,46);
    assert!(report.repeat_checks.iter().any(|t|t.crossed));
    assert!(report.repeat_checks.iter().any(|t|t.similarity.is_none()));
    assert!(report.repeat_checks.iter().all(|t|t.trace.diagnostics.attempts.len()==1));
    assert_eq!(target.requests.lock().unwrap().len(),52);
    assert_eq!(db.storage.load_report(&report.id).unwrap().repeat_checks.len(),6);
    for text in [crate::export::render_markdown_report(&report),crate::export::render_standalone_html_report(&report)] {
        assert!(text.contains("同题复测"));
        assert!(text.contains("跨簇"));
        assert!(text.contains("不可比"));
    }
    assert!(crate::scoring::gmm::repeat_indices(&report).is_empty());
}

#[tokio::test]
async fn a_valid_answer_cannot_hide_malformed_probability_entries() {
    for protocol in [ProtocolType::OpenAiChat, ProtocolType::GeminiNative] {
        let server=MockServer::start(move |_| {
            if protocol == ProtocolType::OpenAiChat {
                return sse(vec![json!({"choices":[{"delta":{"content":"A"},"finish_reason":"stop",
                    "logprobs":{"content":[{"token":"A","logprob":-0.7,"top_logprobs":[{"token":"A","logprob":-0.7},{"token":"B","logprob":-0.7}]},{"token":"extra","logprob":null}]}}]})]);
            }
            sse(vec![json!({"candidates":[{"content":{"parts":[{"text":"A"}]},"finishReason":"STOP","logprobsResult":{
                "chosenCandidates":[{"token":"A","logProbability":-0.7}],
                "topCandidates":[{"candidates":[{"token":"A","logProbability":-0.7},{"token":"B","logProbability":-0.7},{"token":"extra"}]}]}}]})])
        }).await;
        let t=execute_probe_with_retry(&build_system_http_client(),&server.endpoint(protocol),&probe()).await;
        assert!(t.is_usable());
        assert_eq!(t.text,"A");
        assert!(t.diagnostics.logprobs.as_ref().unwrap().malformed);
        assert!(crate::scoring::probability::distribution(&t).is_err());
    }
}
