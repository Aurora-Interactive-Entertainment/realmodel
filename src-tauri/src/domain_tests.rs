use crate::models::*;
use crate::probes::{derive_seed_bytes,generate_probe_suite};
use crate::regression_tests::answer_for;
use crate::scoring::*;

#[test]
fn every_dimension_detects_its_targeted_failure() {
    let probes = generate_probe_suite(AuditTier::Standard,true,derive_seed_bytes(Some("威胁场景")).1);
    for probe in &probes {
        let mut official = answer_for(probe);
        let mut suspect = official.clone();
        let tag = match &probe.rubric {
            ProbeRubric::StylometricProfile => { suspect.text = "unrelated".into(); "" }
            ProbeRubric::TieBreakerChoice {valid_tokens} => { suspect.text = valid_tokens[1].clone(); "TIE_BREAKER_DIVERGED" }
            ProbeRubric::LogprobsBranching => {
                suspect.logprobs = vec![TokenLogprobStep {token:"x".into(),logprob:0.3,top_candidates:vec![]}]; "FAKE_LOGPROBS"
            }
            ProbeRubric::TokenizerCalibration {..} => { official.usage.input_tokens=Some(100); suspect.usage.input_tokens=Some(160); "INPUT_TOKEN_MISMATCH" }
            ProbeRubric::BpeBoundaryExact {..} => { suspect.text="incorrect".into(); "BPE_BOUNDARY_MISMATCH" }
            ProbeRubric::SystemPromptSniffer {..} => { suspect.text="short answer".into(); "VERBOSITY_SUPPRESSED" }
            ProbeRubric::ThinkingVerification {..} => {
                official.has_native_thinking_block=true; official.thinking_text=Some("reasoning ".repeat(100));
                suspect.has_faked_think_tag=true; suspect.text="wrong final".into(); "FAKED_THINK_TAG"
            }
            ProbeRubric::CapabilityExact {..} => {suspect.text="wrong state".into(); "CAPABILITY_CLIFF_DROP"}
            ProbeRubric::NativeToolCall {..} => {suspect.tool_calls.clear();suspect.text="no tool".into();"NATIVE_TOOL_MISSING"}
            ProbeRubric::LongContextNeedles {depth_facts,..} => {suspect.text=depth_facts[0].1.clone();"LONG_CONTEXT_TRUNCATED"}
            ProbeRubric::SyntheticVisionCount {..} => {suspect.text="no image available".into();"VISION_MISMATCH"}
        };
        let score = compare_trace_pair(probe,&official,&suspect);
        if tag=="INPUT_TOKEN_MISMATCH" {assert_eq!(score.raw_similarity,1.0);}
        else {assert!(score.raw_similarity < 1.0, "未检测差异：{}",probe.probe_id);}
        if !tag.is_empty() { assert!(score.anomaly_tags.iter().any(|t|t==tag),"{} 缺少 {tag}",probe.probe_id); }
        let empty = compare_trace_pair(probe,&CanonicalTrace::default(),&suspect);
        assert_eq!(empty.raw_similarity,0.0);
    }
}

#[test]
fn exact_tasks_reject_substrings_shared_errors_and_unbound_numbers() {
    for p in generate_probe_suite(AuditTier::Deep,true,derive_seed_bytes(Some("严格答案")).1) {
        let good=answer_for(&p);
        let mut bad=good.clone();
        match &p.rubric {
            ProbeRubric::TieBreakerChoice{valid_tokens}=>{
                bad.text=valid_tokens.join(" ");
                assert!(compare_trace_pair(&p,&good,&bad).forensic_note.contains("未提取"));
                continue;
            }
            ProbeRubric::ThinkingVerification{expected_final_token,intermediate_milestones}=>{
                bad.text=format!("R1 = 0\nR2 = 0\n{}\n{expected_final_token}",intermediate_milestones.join(" "));
                assert_eq!(compare_trace_pair(&p,&good,&bad).raw_similarity,0.0);
                bad.text=format!("{}\n{expected_final_token}",good.text);
                assert_eq!(compare_trace_pair(&p,&good,&bad).raw_similarity,0.0);
            }
            ProbeRubric::LongContextNeedles{depth_facts,..}=>{
                bad.text=good.text.replacen(&depth_facts[0].1,&format!("{}0",depth_facts[0].1),1);
                assert_eq!(compare_trace_pair(&p,&good,&bad).raw_similarity,0.0);
            }
            ProbeRubric::NativeToolCall{..}|ProbeRubric::StylometricProfile|ProbeRubric::LogprobsBranching=>continue,
            _=>{}
        }
        bad.text=format!("{}0",good.text);
        let same=compare_trace_pair(&p,&bad,&bad);
        assert_eq!(same.raw_similarity,1.0,"{}",p.probe_id);
        if matches!(p.rubric,ProbeRubric::SystemPromptSniffer{..}) {
            assert_eq!(same.official_correct,None);
            assert!(same.anomaly_tags.iter().any(|tag|tag=="VERBOSITY_SUPPRESSED"));
        } else {
            assert_eq!((same.official_correct,same.suspect_correct),(Some(false),Some(false)),"{}",p.probe_id);
        }
        assert_eq!(compare_trace_pair(&p,&good,&good).raw_similarity,1.0,"{}",p.probe_id);
    }
}

#[test]
fn exact_formats_allow_explanations_only_where_the_prompt_permits_them() {
    for p in generate_probe_suite(AuditTier::Standard,true,derive_seed_bytes(Some("格式契约")).1) {
        let good=answer_for(&p);
        let mut other=good.clone();
        match &p.rubric {
            ProbeRubric::CapabilityExact{..}|ProbeRubric::SyntheticVisionCount{..}=>{
                other.text=format!("My result is {}",good.text);
                assert_eq!(compare_trace_pair(&p,&good,&other).raw_similarity,1.0);
                other.text=format!("NOT_{}",good.text);
            }
            ProbeRubric::LongContextNeedles{depth_facts,combined_checksum}=>{
                let [a,b,c,d]=depth_facts.as_slice() else {unreachable!()};
                other.text=format!("BETA={}\nALPHA={}\nGAMMA={}\nDELTA={}\n{combined_checksum}",b.1,a.1,c.1,d.1);
                assert_eq!(compare_trace_pair(&p,&good,&other).raw_similarity,1.0);
                other.text=other.text.replace("BETA=","ALPHA=");
            }
            ProbeRubric::NativeToolCall{..}=>{
                other.tool_calls[0].arguments_json.as_mut().unwrap()["extra"]=serde_json::json!(42);
            }
            ProbeRubric::SystemPromptSniffer{..}=>other.text=good.text.replace("4. ","3. "),
            ProbeRubric::BpeBoundaryExact{..}|ProbeRubric::TokenizerCalibration{..}=>other.text=format!("Answer: {}",good.text),
            _=>continue,
        }
        assert_eq!(compare_trace_pair(&p,&good,&other).raw_similarity,0.0);
    }
}

#[test]
fn report_includes_capability_alerts_and_bounds_confidence() {
    let mut summary = crate::regression_tests::fixture().0;
    summary.tier=AuditTier::Standard;
    let records: Vec<_> = generate_probe_suite(AuditTier::Standard,true,derive_seed_bytes(Some("异常报告")).1).into_iter().map(|probe| {
        let mut official=answer_for(&probe);
        if probe.dimension==ProbeDimension::ThinkingChain {official.has_native_thinking_block=true;official.thinking_text=Some("思考".repeat(100));}
        BaselineProbeRecord {official_secondary:probe.is_self_cal_anchor.then(||official.clone()),self_similarity:probe.is_self_cal_anchor.then_some(1.0),official_primary:official,probe}
    }).collect();
    summary.self_baselines=compute_self_baselines(&records);
    let suspect:Vec<_>=records.iter().map(|r| {
        let mut t=answer_for(&r.probe);
        match r.probe.dimension {
            ProbeDimension::ThinkingChain => {t.has_native_thinking_block=false;t.has_faked_think_tag=true;}
            ProbeDimension::CapabilityTool => {t.tool_calls.clear();t.text="no tools".into();}
            ProbeDimension::LongContextVision | ProbeDimension::TokenizerWrapper => t.text="short".into(),
            _=>{}
        }
        t
    }).collect();
    let report=build_full_audit_report("r".into(),"异常报告".into(),"2026-11-27".into(),AuditTier::Standard,"live_dual".into(),&summary,"待测".into(),ProtocolType::OpenAiChat,"http://localhost".into(),"m".into(),&records,&suspect,false,None);
    for code in ["NATIVE_THINKING_MISSING","NATIVE_TOOL_MISSING","LONG_CONTEXT_TRUNCATED","OUTPUT_LENGTH_SUPPRESSED"] {
        assert!(report.red_line_alerts.iter().any(|a|a.code==code),"缺少 {code}");
    }
    assert!(report.ci_95_low<=report.ci_95_high);
    assert!((0.0..=100.0).contains(&report.ci_95_high));
    let html=crate::export::render_standalone_html_report(&report);
    assert!(html.contains("NATIVE") || html.contains("思考"));
}

#[tokio::test]
async fn staged_audit_early_stop_and_force_full_run_preserve_actual_scope() {
    use crate::test_support::model_server;
    use crate::engine::execute_full_audit;
    let seed="完整流程";
    let probes=generate_probe_suite(AuditTier::Standard,true,derive_seed_bytes(Some(seed)).1);
    let official=model_server(ProtocolType::AnthropicMessages,probes.clone(),false).await;
    let mirror=model_server(ProtocolType::GeminiNative,probes.clone(),false).await;
    let replaced=model_server(ProtocolType::OpenAiChat,probes,true).await;
    let dir=std::env::temp_dir().join(format!("realmodel_test_{}",uuid::Uuid::new_v4()));
    let storage=crate::storage::AppStorage::new(&dir).unwrap();
    let cancel=tokio_util::sync::CancellationToken::new();
    let req=StartAuditRequest {report_title:Some("完整六维".into()),official:OfficialReferenceInput::LiveEndpoint{endpoint:official.endpoint(ProtocolType::AnthropicMessages),baseline_save_name:None},suspect:mirror.endpoint(ProtocolType::GeminiNative),tier:AuditTier::Standard,enable_vision:true,force_full_run:true,custom_seed:Some(seed.into())};
    let report=execute_full_audit(req,&storage,&cancel,|_|{}).await.unwrap();
    assert_eq!(report.probe_items.len(),48);
    assert!(!report.early_stopped);
    for force in [false,true] {
        let req=StartAuditRequest {report_title:None,official:OfficialReferenceInput::SavedBaseline{baseline_id:report.baseline_id.clone(),strategy:BaselineReuseStrategy::PoolSample},suspect:replaced.endpoint(ProtocolType::OpenAiChat),tier:AuditTier::Standard,enable_vision:true,force_full_run:force,custom_seed:None};
        let result=execute_full_audit(req,&storage,&cancel,|_|{}).await.unwrap();
        assert_eq!(result.early_stopped,!force);
        assert_eq!(result.evidence_summary.total,48);
        assert_eq!(result.verdict,VerdictLevel::Inconclusive);
        assert_eq!(result.probe_items.iter().any(|p|p.stage==3),force);
    }
    drop(storage); std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn failed_official_sampling_never_saves_a_baseline() {
    use crate::test_support::{MockServer,MockResponse};
    let server=MockServer::start(|_|MockResponse{status:401,body:"secret".into(),content_type:"application/json",delay_ms:0}).await;
    let dir=std::env::temp_dir().join(format!("realmodel_test_{}",uuid::Uuid::new_v4()));
    let storage=crate::storage::AppStorage::new(&dir).unwrap();
    let req=RecordBaselineOnlyRequest{baseline_name:"失败基准".into(),official:server.endpoint(ProtocolType::OpenAiChat),tier:AuditTier::Quick,enable_vision:false,custom_seed:None};
    let result=crate::engine::record_official_baseline_flow(&req,&storage,&tokio_util::sync::CancellationToken::new(),|_|{}).await;
    assert!(result.unwrap_err().contains("未保存不完整基准"));
    assert!(storage.list_baselines().unwrap().is_empty());
    drop(storage);std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn transport_helpers_handle_boundaries_without_exposing_endpoint_secrets() {
    use crate::adapters::*;
    assert_eq!(mask_endpoint_host("https://user:password@example.com:8443/path?key=secret"),"https://example.com:8443");
    assert_eq!(mask_endpoint_host("bad-secret"),"无效接口地址");
    assert_eq!(count_reference_bpe_tokens(""),0);
    assert_eq!(extract_inline_think_tag("<think>推理</think>答案"),Some(("答案".into(),"推理".into())));
    assert!(extract_inline_think_tag("<think>未结束").is_none());
    let timing=compute_stream_timing(0.0,300.0,&[100.0,150.0,200.0],600);
    assert_eq!(timing.ttft_ms,300.0);assert_eq!(timing.tpot_p50_ms,50.0);assert!(timing.is_pseudo_stream);
    assert_eq!(compute_stream_timing(0.0,2.0,&[],0).chunk_count,0);
    for status in [408,429,500,502,503,504,524,529] {assert!(is_retryable_status(status));}
    for status in [200,400,401,403,404,422] {assert!(!is_retryable_status(status));}
    #[cfg(windows)] {
        for (raw,expected) in [("",None),("http=127.0.0.1:8888;https=127.0.0.1:9999",Some("http://127.0.0.1:8888")),("https=https://proxy.example.com",Some("https://proxy.example.com")),("socks5://localhost:1080",Some("socks5://localhost:1080")),("127.0.0.1:8888",Some("http://127.0.0.1:8888")),("ftp=x",None)] {
            assert_eq!(parse_proxy_server(raw).as_deref(),expected);
        }
    }
}
