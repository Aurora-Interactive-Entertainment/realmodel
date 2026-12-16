use tokio_util::sync::CancellationToken;
use base64::Engine;
use crate::models::*;
use crate::probes::{derive_seed_bytes, generate_probe_suite};
use crate::regression_tests::answer_for;
use crate::scoring::*;
use crate::storage::AppStorage;
use crate::test_support::model_server;

#[test]
fn seeded_probes_cover_all_tiers_and_valid_png() {
    let (_, seed) = derive_seed_bytes(Some("seed"));
    let (_, same) = derive_seed_bytes(Some("seed"));
    let (_, different) = derive_seed_bytes(Some("different"));
    assert_eq!(seed, same);
    assert_ne!(seed, different);
    for (tier,count) in [(AuditTier::Quick,18), (AuditTier::Standard,46), (AuditTier::Deep,96)] {
        assert_eq!(generate_probe_suite(tier, false, seed).len(), count);
        let suite = generate_probe_suite(tier, true, seed);
        let other = generate_probe_suite(tier, true, same);
        assert_eq!(serde_json::to_string(&suite).unwrap(), serde_json::to_string(&other).unwrap());
        let image = suite.iter().find_map(|p| p.image_png_base64.as_ref()).unwrap();
        let png = base64::engine::general_purpose::STANDARD.decode(image).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    }
}

#[test]
fn regression_distinguishes_fixed_offset_and_slope() {
    let pairs = [(50,115),(120,185),(240,305),(480,545),(900,965)];
    let injected = compute_tokenizer_regression(&pairs).unwrap();
    assert!(injected.tokenizer_consistent);
    assert!((injected.estimated_hidden_prompt_tokens-65.0).abs() < 1e-8);
    let swapped = compute_tokenizer_regression(&[(50,100),(120,240),(240,480),(480,960)]).unwrap();
    assert!(!swapped.tokenizer_consistent);
    assert_eq!(swapped.slope_beta, 2.0);
}

#[test]
fn logprobs_validate_probability_and_compare_aligned_prefix() {
    let valid = vec![TokenLogprobStep { token: "a".into(), logprob: 0.6f64.ln(),
        top_candidates: vec![TokenCandidateProb { token: "a".into(), logprob: 0.6f64.ln() }, TokenCandidateProb { token: "b".into(), logprob: 0.4f64.ln() }] }];
    assert!(verify_logprobs_authenticity(&valid));
    assert_eq!(probability::js_divergence([0.6,0.4,0.0],[0.6,0.4,0.0]),0.0);
    assert_eq!(probability::js_divergence([1.0,0.0,0.0],[0.0,1.0,0.0]),1.0);
    let mut bad = valid.clone();
    bad[0].top_candidates[1].logprob = 0.8f64.ln();
    assert!(!verify_logprobs_authenticity(&bad));
    let deterministic = vec![TokenLogprobStep { token: "a".into(), logprob: 0.0, top_candidates: vec![] }; 12];
    assert!(verify_logprobs_authenticity(&deterministic));
}

fn cluster_items() -> Vec<ProbeComparisonItem> {
    (0..30).map(|i| {
        let fake = i%10 < 3;
        let score = if fake { 35.0+(i%5) as f64 } else { 95.0+(i%4) as f64 };
        let trace = CanonicalTrace { text:"有效回答".into(), finish_reason:Some("stop".into()),timing:StreamTiming {ttft_ms:440.0, ..Default::default()}, ..Default::default() };
        let mut suspect = trace.clone();
        suspect.timing.ttft_ms = if fake {165.0} else {440.0};
        ProbeComparisonItem {scoring_status:None,scoring_note:None,probe_id:format!("p{i}"), title:"聚类样本".into(), stage:1,
            task:"中间值与终值".into(),official_correct:Some(true),suspect_correct:Some(!fake),
            dimension:ProbeDimension::ThinkingChain, prompt_preview:String::new(),full_prompt:String::new(),
            raw_similarity:score,calibrated_similarity:score,js_divergence:None,cluster_label:String::new(),
            anomaly_tags:vec![],forensic_note:String::new(),official_trace:trace,suspect_trace:suspect }
    }).collect()
}

#[test]
fn d2_requires_the_same_answer_position_and_three_stable_anchors() {
    use crate::evidence::{pair_status, ScoringStatus};
    let (_, mut records, _) = crate::regression_tests::fixture();
    let dimension = ProbeDimension::LogprobsDist;
    let record = records.iter().find(|r| r.probe.dimension == dimension).unwrap();
    let reference = &record.official_primary;
    let mut mixed = reference.clone();
    mixed.logprobs.insert(0, TokenLogprobStep { token: "We".into(), logprob: 0.0, top_candidates: vec![] });
    assert_ne!(pair_status(dimension, reference, &mixed), ScoringStatus::Scored);
    let mut anchors = records.iter_mut().filter(|r| r.probe.dimension == dimension && r.probe.is_self_cal_anchor);
    anchors.next().unwrap().self_similarity = Some(0.899);
    assert!(!compute_self_baselines(&records).iter().find(|b| b.dimension == dimension).unwrap().calibration_ready());
    records.iter_mut().find(|r|r.probe.dimension==dimension).unwrap().self_similarity=Some(0.90);
    assert!(compute_self_baselines(&records).iter().find(|b| b.dimension == dimension).unwrap().calibration_ready());
    records.iter_mut().find(|r|r.probe.dimension==dimension).unwrap().official_secondary=None;
    assert!(!compute_self_baselines(&records).iter().find(|b| b.dimension == dimension).unwrap().calibration_ready());
}

#[test]
fn counterexamples_minority_modes_are_detected_across_quartile_boundary() {
    for count in [15,20,25,26,30] {
        let mut items:Vec<_>=cluster_items().into_iter().cycle().take(100).collect();
        for (i,item) in items.iter_mut().enumerate() {
            item.calibrated_similarity=if i<count {40.0} else {95.0};
            item.suspect_trace.timing.ttft_ms=if i<count {165.0} else {440.0};
        }
        let result=gmm::analyze_channel_dilution(&mut items);
        assert!(result.is_diluted_bimodal,"{count}%, ΔBIC={}",result.delta_bic);
        assert!((result.estimated_diluted_ratio*100.0-count as f64).abs()<0.01);
    }
}

#[test]
fn joint_gmm_uses_latency_and_rejects_dimension_confounding() {
    let mut mixed = cluster_items();
    let result = gmm::analyze_channel_dilution(&mut mixed);
    assert!(result.is_diluted_bimodal);
    assert!((result.estimated_diluted_ratio-0.3).abs() < 0.05);
    let mut uniform = mixed.clone();
    for item in &mut uniform { item.calibrated_similarity = 84.0; }
    assert!(!gmm::analyze_channel_dilution(&mut uniform).is_diluted_bimodal);
    let mut different_latency = mixed.clone();
    for (i,item) in different_latency.iter_mut().enumerate() { item.suspect_trace.timing.ttft_ms = 100.0+(i%7) as f64*30.0; }
    assert!((gmm::analyze_channel_dilution(&mut different_latency).delta_bic-result.delta_bic).abs() > 1.0);
    let mut task_split=mixed.clone();
    for item in &mut task_split {
        if item.calibrated_similarity<70.0 {item.task="另一题型".into();}
    }
    assert!(!gmm::analyze_channel_dilution(&mut task_split).is_diluted_bimodal);
    assert!(task_split.iter().all(|p|p.cluster_label=="observed"));
    for item in &mut mixed { if item.calibrated_similarity < 70.0 { item.dimension = ProbeDimension::CapabilityTool; } }
    assert!(!gmm::analyze_channel_dilution(&mut mixed).is_diluted_bimodal);
}

#[tokio::test]
async fn cross_protocol_audit_and_baseline_reuse_persist_no_credentials() {
    use crate::engine::execute_full_audit;
    let (_,seed) = derive_seed_bytes(Some("e2e-fixed-seed"));
    let probes = generate_probe_suite(AuditTier::Quick,false,seed);
    let official = model_server(ProtocolType::AnthropicMessages,probes.clone(),false).await;
    let mirror = model_server(ProtocolType::OpenAiChat,probes.clone(),false).await;
    let replaced = model_server(ProtocolType::OpenAiChat,probes,true).await;
    let dir = std::env::temp_dir().join(format!("realmodel_test_{}",uuid::Uuid::new_v4()));
    let store = AppStorage::new(&dir).unwrap();
    let cancel = CancellationToken::new();
    let request = StartAuditRequest { report_title:None,
        official:OfficialReferenceInput::LiveEndpoint { endpoint:official.endpoint(ProtocolType::AnthropicMessages),baseline_save_name:Some("测试基准".into()) },
        suspect:mirror.endpoint(ProtocolType::OpenAiChat),tier:AuditTier::Quick,enable_vision:false,force_full_run:false,custom_seed:Some("e2e-fixed-seed".into()) };
    let report = execute_full_audit(request,&store,&cancel,|_| {}).await.unwrap();
    assert_eq!(report.verdict,VerdictLevel::Inconclusive, "Anthropic 对照不含概率证据，Quick 档仅 14/18 条可评分");
    assert_eq!(report.evidence_summary.scored,14);
    assert_eq!(report.calibrated_similarity,0.0);
    assert!(report.dimension_scores.iter().filter(|d|d.active).all(|d|d.calibrated_similarity>95.0));
    assert!(!report.red_line_alerts.iter().any(|alert|alert.code=="SAMPLING_PARAMETER_MISMATCH"),"跨协议采样应继承官方实际采用的温度");
    let official_calls = official.requests.lock().unwrap().len();
    let request = StartAuditRequest { report_title:None,
        official:OfficialReferenceInput::SavedBaseline {baseline_id:report.baseline_id.clone(),strategy:BaselineReuseStrategy::SnapshotLock},
        suspect:replaced.endpoint(ProtocolType::OpenAiChat),tier:AuditTier::Quick,enable_vision:false,force_full_run:false,custom_seed:None };
    let different = execute_full_audit(request,&store,&cancel,|_| {}).await.unwrap();
    assert_eq!(different.verdict,VerdictLevel::Inconclusive,"不足 80% 的证据同样不能判定模型替换");
    assert_eq!(official.requests.lock().unwrap().len(),official_calls);
    assert_eq!(store.list_reports().unwrap().len(),2);
    assert_eq!(store.load_report(&report.id).unwrap().id,report.id);
    store.rename_baseline(&report.baseline_id,"重命名").unwrap();
    assert_eq!(store.list_baselines().unwrap()[0].name,"重命名");
    let json = serde_json::to_string(&report).unwrap();
    assert!(!json.contains("test-secret-never-persist"));
    assert!(crate::export::render_markdown_report(&report).contains("RealModel"));
    assert!(crate::export::render_standalone_html_report(&report).contains("RealModel"));
    store.delete_report(&report.id).unwrap();
    store.delete_baseline(&report.baseline_id).unwrap();
    assert!(store.list_baselines().unwrap().is_empty());
    assert!(store.load_baseline_bundle(&report.baseline_id).is_err());
    drop(store);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn scoring_identical_valid_answers_and_storage_roundtrip() {
    let (mut summary, mut records, _) = crate::regression_tests::fixture();
    for record in &mut records {
        record.official_primary = answer_for(&record.probe);
        record.self_similarity = record.probe.is_self_cal_anchor.then_some(1.0);
        record.official_secondary = record.probe.is_self_cal_anchor.then(|| record.official_primary.clone());
    }
    summary.self_baselines = compute_self_baselines(&records);
    let traces: Vec<_> = records.iter().map(|r| r.official_primary.clone()).collect();
    let report = build_full_audit_report("report".into(),"测试".into(),"2026-11-27".into(),AuditTier::Quick,
        "saved_baseline".into(),&summary,"镜像".into(),ProtocolType::OpenAiChat,"https://example.com".into(),"fixture".into(),&records,&traces,false,None);
    assert_eq!(report.verdict,VerdictLevel::Authentic);
    assert!(gmm::repeat_indices(&report).is_empty());
    assert!((report.calibrated_similarity-100.0).abs() < 1e-8);
    assert!((0.0..=100.0).contains(&report.ci_95_low));
    assert!((0.0..=100.0).contains(&report.ci_95_high));
}

#[test]
fn pdf_rejects_invalid_images_and_builds_multiple_pages() {
    use crate::export::{build_pdf_from_jpeg_pages,PdfPagePayload};
    assert!(build_pdf_from_jpeg_pages(&[]).is_err());
    let invalid = PdfPagePayload {width_px:10,height_px:10,jpeg_base64:"invalid".into()};
    assert!(build_pdf_from_jpeg_pages(&[invalid]).is_err());
    let mut bytes = Vec::new();
    let pixels = vec![240;1190*1684*3];
    image::codecs::jpeg::JpegEncoder::new(&mut bytes).encode(&pixels,1190,1684,image::ExtendedColorType::Rgb8).unwrap();
    let page = PdfPagePayload {width_px:1190,height_px:1684,jpeg_base64:base64::engine::general_purpose::STANDARD.encode(bytes)};
    let pdf = build_pdf_from_jpeg_pages(&[page.clone(),page]).unwrap();
    assert!(pdf.starts_with(b"%PDF-1.4"));
    assert!(String::from_utf8_lossy(&pdf).contains("/Count 2"));
}

#[test]
#[ignore = "先运行 npm run test:visual 生成真实浏览器页面"]
fn pdf_browser_roundtrip() {
    let output = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/visual-qa");
    let pages: Vec<crate::export::PdfPagePayload> = serde_json::from_slice(&std::fs::read(output.join("pages.json")).unwrap()).unwrap();
    let pdf = crate::export::build_pdf_from_jpeg_pages(&pages).unwrap();
    std::fs::write(output.join("report.pdf"),pdf).unwrap();
}
