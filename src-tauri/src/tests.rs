use base64::Engine;

use crate::export::{render_markdown_report, render_standalone_html_report};
use crate::models::{
    AuditTier, BaselineProbeRecord, CanonicalTrace, OfficialBaselineSummary, ProbeComparisonItem,
    ProbeDimension, ProtocolType, StreamTiming, TokenCandidateProb, TokenLogprobStep, VerdictLevel,
};
use crate::probes::{derive_seed_bytes, generate_probe_suite};
use crate::scoring::gmm::analyze_channel_dilution;
use crate::scoring::{
    build_full_audit_report, compute_logprobs_jsd_and_overlap, compute_self_baselines,
    compute_tokenizer_regression, verify_logprobs_authenticity,
};
use crate::storage::AppStorage;

#[test]
fn test_seeded_probe_reproducibility_and_mutation() {
    let (_, seed_a1) = derive_seed_bytes(Some("private-seed-alpha"));
    let (_, seed_a2) = derive_seed_bytes(Some("private-seed-alpha"));
    let (_, seed_b) = derive_seed_bytes(Some("private-seed-beta"));

    let suite_a1 = generate_probe_suite(AuditTier::Standard, true, seed_a1);
    let suite_a2 = generate_probe_suite(AuditTier::Standard, true, seed_a2);
    let suite_b = generate_probe_suite(AuditTier::Standard, true, seed_b);

    assert_eq!(suite_a1.len(), suite_a2.len());
    assert!(suite_a1.len() >= 46);
    assert_eq!(suite_a1[0].user_prompt, suite_a2[0].user_prompt);
    assert_ne!(suite_a1[0].user_prompt, suite_b[0].user_prompt);

    // Check vision PNG valid header
    let vis_probe = suite_a1
        .iter()
        .find(|p| p.image_png_base64.is_some())
        .expect("Vision probe must be generated when enable_vision=true");
    let png_bytes = base64::engine::general_purpose::STANDARD
        .decode(vis_probe.image_png_base64.as_ref().unwrap())
        .expect("Valid base64");
    assert_eq!(&png_bytes[..8], b"\x89PNG\r\n\x1a\n");
}

#[test]
fn test_tokenizer_regression_separates_prompt_injection_from_model_swap() {
    // Case 1: Same tokenizer (slope ~1.0) + 65-token hidden system prompt injection
    let injected_pairs = vec![
        (50, 115),
        (120, 186),
        (240, 304),
        (480, 546),
        (900, 965),
    ];
    let reg_inj = compute_tokenizer_regression(&injected_pairs).unwrap();
    assert!(reg_inj.tokenizer_consistent);
    assert!((reg_inj.slope_beta - 1.0).abs() < 0.02);
    assert!((reg_inj.estimated_hidden_prompt_tokens - 65.0).abs() < 3.0);

    // Case 2: Swapped model family with 1.28x BPE compression ratio difference
    let swapped_pairs = vec![
        (50, 64),
        (120, 154),
        (240, 308),
        (480, 615),
        (900, 1152),
    ];
    let reg_swap = compute_tokenizer_regression(&swapped_pairs).unwrap();
    assert!(!reg_swap.tokenizer_consistent);
    assert!(reg_swap.slope_beta > 1.20);
}

#[test]
fn test_logprobs_authenticity_and_jsd() {
    let genuine = vec![TokenLogprobStep {
        token: " allocates".to_string(),
        logprob: -0.35,
        top_candidates: vec![
            TokenCandidateProb {
                token: " allocates".to_string(),
                logprob: -0.35,
            },
            TokenCandidateProb {
                token: " partitions".to_string(),
                logprob: -1.45,
            },
            TokenCandidateProb {
                token: " throttles".to_string(),
                logprob: -2.80,
            },
        ],
    }];
    assert!(verify_logprobs_authenticity(&genuine));

    let (jsd_self, overlap_self) = compute_logprobs_jsd_and_overlap(&genuine, &genuine);
    assert!(jsd_self < 1e-9);
    assert!((overlap_self - 1.0).abs() < 1e-9);

    // Fabricated constant logprobs (-0.05 repeated 12 times)
    let fake_const: Vec<TokenLogprobStep> = (0..12)
        .map(|i| TokenLogprobStep {
            token: format!("tok{}", i),
            logprob: -0.05,
            top_candidates: vec![],
        })
        .collect();
    assert!(!verify_logprobs_authenticity(&fake_const));
}

#[test]
fn test_gmm_detects_bimodal_channel_dilution_vs_uniform_quantization() {
    // 70% authentic (~97% score, 420ms TTFT) + 30% cheap fake (~38% score, 160ms TTFT)
    let mut bimodal_items: Vec<ProbeComparisonItem> = Vec::new();
    for i in 0..30 {
        let is_fake = i % 10 < 3;
        let sim = if is_fake {
            35.0 + (i % 5) as f64 * 1.5
        } else {
            95.5 + (i % 4) as f64 * 1.1
        };
        let ttft = if is_fake { 165.0 } else { 440.0 };
        let mut sus_trace = CanonicalTrace::default();
        sus_trace.timing = StreamTiming {
            ttft_ms: ttft,
            total_ms: ttft + 500.0,
            ..Default::default()
        };

        bimodal_items.push(ProbeComparisonItem {
            probe_id: format!("P-{:02}", i),
            title: format!("Probe {}", i),
            stage: 1,
            dimension: ProbeDimension::LexicalStyle,
            prompt_preview: String::new(),
            full_prompt: String::new(),
            raw_similarity: sim,
            calibrated_similarity: sim,
            js_divergence: None,
            cluster_label: String::new(),
            anomaly_tags: vec![],
            forensic_note: String::new(),
            official_trace: CanonicalTrace::default(),
            suspect_trace: sus_trace,
        });
    }

    let dil = analyze_channel_dilution(&mut bimodal_items);
    assert!(dil.is_diluted_bimodal, "Expected bimodal dilution detection, got: {:?}", dil);
    assert!((dil.estimated_diluted_ratio - 0.30).abs() < 0.08);

    // Uniform quantized model (~84% +/- 2% across all 30 probes) must NOT be flagged as bimodal dilution
    let mut uniform_items = bimodal_items.clone();
    for (i, it) in uniform_items.iter_mut().enumerate() {
        it.calibrated_similarity = 83.0 + (i % 5) as f64 * 1.0;
    }
    let uni_dil = analyze_channel_dilution(&mut uniform_items);
    assert!(!uni_dil.is_diluted_bimodal);
}

#[test]
fn test_sqlite_storage_and_full_scoring_pipeline_zero_credentials() {
    let temp_dir = std::env::temp_dir().join(format!("realmodel_test_{}", uuid::Uuid::new_v4()));
    let store = AppStorage::new(&temp_dir).expect("Create SQLite store");

    let (seed_hex, seed32) = derive_seed_bytes(Some("unit-test-seed"));
    let probes = generate_probe_suite(AuditTier::Quick, false, seed32);

    let mut records = Vec::new();
    let mut identical_suspect_traces = Vec::new();

    for p in probes {
        let mut trace = CanonicalTrace::default();
        trace.text = format!("Official deterministic output for {} FINAL=42", p.probe_id);
        trace.usage.input_tokens = Some(120);
        trace.usage.output_tokens = Some(48);
        trace.timing.ttft_ms = 320.0;
        let sec = if p.is_self_cal_anchor {
            Some(trace.clone())
        } else {
            None
        };
        identical_suspect_traces.push(trace.clone());
        records.push(BaselineProbeRecord {
            probe: p,
            official_primary: trace,
            official_secondary: sec,
            self_similarity: Some(0.98),
        });
    }

    let summary = OfficialBaselineSummary {
        id: "base-test-01".to_string(),
        name: "Official Test Baseline".to_string(),
        model_id: "claude-sonnet-official".to_string(),
        protocol: ProtocolType::AnthropicMessages,
        tier: AuditTier::Quick,
        enable_vision: false,
        seed_hex,
        created_at: "2026-11-18 12:00:00".to_string(),
        probe_count: records.len(),
        supports_logprobs: false,
        supports_native_thinking: false,
        self_baselines: compute_self_baselines(&records),
    };

    store.save_baseline(&summary, &records).unwrap();
    let loaded = store.load_baseline_bundle("base-test-01").unwrap();
    assert_eq!(loaded.probes.len(), records.len());

    let report = build_full_audit_report(
        "rep-test-01".to_string(),
        "Mirror Provider Check".to_string(),
        "2026-11-18 12:01:00".to_string(),
        AuditTier::Quick,
        "saved_baseline".to_string(),
        &loaded.summary,
        "TestProvider".to_string(),
        ProtocolType::OpenAiChat,
        "https://api.example.com".to_string(),
        "claude-sonnet-proxy".to_string(),
        &loaded.probes,
        &identical_suspect_traces,
        false,
        None,
    );

    assert_eq!(report.verdict, VerdictLevel::Authentic);
    assert!(report.calibrated_similarity >= 95.0);

    store.save_report(&report).unwrap();
    let html = render_standalone_html_report(&report);
    let md = render_markdown_report(&report);
    assert!(html.contains("RealModel"));
    assert!(md.contains("校准同源相似度"));

    let _ = std::fs::remove_dir_all(&temp_dir);
}


#[tokio::test]
async fn test_e2e_live_sse_cross_protocol_and_baseline_reuse() {
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use crate::engine::execute_full_audit;
    use crate::models::{
        BaselineReuseStrategy, EphemeralEndpointConfig, EphemeralSecret, OfficialReferenceInput,
        StartAuditRequest,
    };

    // 1. Spawn Mock Official Anthropic SSE Server (/v1/messages)
    let off_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let off_addr = off_listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = off_listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = vec![0u8; 32768];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req_str = String::from_utf8_lossy(&buf[..n]);
                let inp_toks = (req_str.len() / 5).max(40);

                let is_tool = req_str.contains("dispatch_diagnostic_audit");
                let sse_body = if is_tool {
                    format!(
                        "data: {{\"type\":\"message_start\",\"message\":{{\"usage\":{{\"input_tokens\":{inp_toks}}}}}}}\n\n\
                         data: {{\"type\":\"content_block_start\",\"index\":0,\"content_block\":{{\"type\":\"tool_use\",\"name\":\"dispatch_diagnostic_audit\",\"input\":{{}}}}}}\n\n\
                         data: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"input_json_delta\",\"partial_json\":\"{{\\\"cluster_id\\\":\\\"c1\\\",\\\"region\\\":\\\"r1\\\",\\\"severity\\\":\\\"elevated\\\",\\\"latency_threshold_ms\\\":200,\\\"dry_run\\\":true}}\"}}}}\n\n\
                         data: {{\"type\":\"message_delta\",\"delta\":{{\"stop_reason\":\"tool_use\"}},\"usage\":{{\"output_tokens\":32}}}}\n\n"
                    )
                } else {
                    format!(
                        "data: {{\"type\":\"message_start\",\"message\":{{\"usage\":{{\"input_tokens\":{inp_toks}}}}}}}\n\n\
                         data: {{\"type\":\"content_block_start\",\"index\":0,\"content_block\":{{\"type\":\"thinking\"}}}}\n\n\
                         data: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"thinking_delta\",\"thinking\":\"Step-by-step register trace verified carefully.\"}}}}\n\n\
                         data: {{\"type\":\"content_block_delta\",\"index\":1,\"delta\":{{\"type\":\"text_delta\",\"text\":\"- 核心结论：节点状态稳定。\\n- 校验通过：系统延迟符合预期。\"}}}}\n\n\
                         data: {{\"type\":\"message_delta\",\"delta\":{{\"stop_reason\":\"end_turn\"}},\"usage\":{{\"output_tokens\":45}}}}\n\n"
                    )
                };

                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    sse_body.len(),
                    sse_body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });

    // 2. Spawn Mock Authentic Mirror OpenAI Chat SSE Server (/v1/chat/completions)
    let mirror_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mirror_addr = mirror_listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = mirror_listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = vec![0u8; 32768];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req_str = String::from_utf8_lossy(&buf[..n]);
                let inp_toks = (req_str.len() / 5).max(40);

                let is_tool = req_str.contains("dispatch_diagnostic_audit");
                let sse_body = if is_tool {
                    format!(
                        "data: {{\"choices\":[{{\"delta\":{{\"tool_calls\":[{{\"index\":0,\"function\":{{\"name\":\"dispatch_diagnostic_audit\",\"arguments\":\"{{\\\"cluster_id\\\":\\\"c1\\\",\\\"region\\\":\\\"r1\\\",\\\"severity\\\":\\\"elevated\\\",\\\"latency_threshold_ms\\\":200,\\\"dry_run\\\":true}}\"}}}}]}}}}]}}\n\n\
                         data: {{\"choices\":[{{\"delta\":{{}},\"finish_reason\":\"tool_calls\"}}],\"usage\":{{\"prompt_tokens\":{inp_toks},\"completion_tokens\":32}}}}\n\n\
                         data: [DONE]\n\n"
                    )
                } else {
                    format!(
                        "data: {{\"choices\":[{{\"delta\":{{\"reasoning_content\":\"Step-by-step register trace verified carefully.\"}}}}]}}\n\n\
                         data: {{\"choices\":[{{\"delta\":{{\"content\":\"- 核心结论：节点状态稳定。\\n- 校验通过：系统延迟符合预期。\"}}}}]}}\n\n\
                         data: {{\"choices\":[{{\"delta\":{{}},\"finish_reason\":\"stop\"}}],\"usage\":{{\"prompt_tokens\":{inp_toks},\"completion_tokens\":45}}}}\n\n\
                         data: [DONE]\n\n"
                    )
                };

                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    sse_body.len(),
                    sse_body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });

    // 3. Spawn Mock Spoofed Cheap Model Server (wrong tokenizer slope 1.45x, no thinking, no tools, terse plain text)
    let fake_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let fake_addr = fake_listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = fake_listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = vec![0u8; 32768];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req_str = String::from_utf8_lossy(&buf[..n]);
                let inp_toks = (((req_str.len() / 5).max(40)) as f64 * 1.45) as usize;

                let sse_body = format!(
                    "data: {{\"choices\":[{{\"delta\":{{\"content\":\"ok short fake reply\"}}}}]}}\n\n\
                     data: {{\"choices\":[{{\"delta\":{{}},\"finish_reason\":\"stop\"}}],\"usage\":{{\"prompt_tokens\":{inp_toks},\"completion_tokens\":5}}}}\n\n\
                     data: [DONE]\n\n"
                );
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    sse_body.len(),
                    sse_body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });

    let temp_dir = std::env::temp_dir().join(format!("realmodel_e2e_{}", uuid::Uuid::new_v4()));
    let store = AppStorage::new(&temp_dir).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));

    // Run 1: Live Dual-Endpoint (Official Anthropic Native vs Authentic OpenAI-Compatible Mirror)
    let live_req = StartAuditRequest {
        report_title: Some("Cross-Protocol Authentic Mirror E2E".to_string()),
        official: OfficialReferenceInput::LiveEndpoint {
            endpoint: EphemeralEndpointConfig {
                label: "Official Anthropic".to_string(),
                protocol: ProtocolType::AnthropicMessages,
                base_url: format!("http://{}", off_addr),
                model_id: "claude-sonnet-4-6".to_string(),
                api_key: EphemeralSecret("sk-ant-ephemeral-secret".to_string()),
            },
            baseline_save_name: Some("Saved Sonnet Baseline".to_string()),
        },
        suspect: EphemeralEndpointConfig {
            label: "Honest Relay".to_string(),
            protocol: ProtocolType::OpenAiChat,
            base_url: format!("http://{}", mirror_addr),
            model_id: "claude-sonnet-4-6".to_string(),
            api_key: EphemeralSecret("sk-relay-ephemeral-secret".to_string()),
        },
        tier: AuditTier::Quick,
        enable_vision: false,
        force_full_run: false,
        custom_seed: Some("e2e-fixed-seed".to_string()),
    };

    let rep_authentic = execute_full_audit(live_req, &store, &cancel, |_| {})
        .await
        .expect("Live E2E audit should succeed");
    assert_eq!(rep_authentic.verdict, VerdictLevel::Authentic);
    assert!(rep_authentic.calibrated_similarity >= 95.0);

    // Verify zero API key leakage in SQLite file bytes!
    let db_raw_bytes = std::fs::read(temp_dir.join("realmodel_v1.db")).unwrap();
    let db_lossy = String::from_utf8_lossy(&db_raw_bytes);
    assert!(!db_lossy.contains("sk-ant-ephemeral-secret"));
    assert!(!db_lossy.contains("sk-relay-ephemeral-secret"));

    // Run 2: Reuse Saved Official Baseline (ZERO Official API calls!) against Spoofed Provider
    let baselines = store.list_baselines().unwrap();
    assert_eq!(baselines.len(), 1);

    let reuse_req = StartAuditRequest {
        report_title: Some("Spoofed Relay Detection E2E".to_string()),
        official: OfficialReferenceInput::SavedBaseline {
            baseline_id: baselines[0].id.clone(),
            strategy: BaselineReuseStrategy::SnapshotLock,
        },
        suspect: EphemeralEndpointConfig {
            label: "Shady Fake Relay".to_string(),
            protocol: ProtocolType::OpenAiChat,
            base_url: format!("http://{}", fake_addr),
            model_id: "claude-sonnet-4-6".to_string(),
            api_key: EphemeralSecret("sk-shady-secret".to_string()),
        },
        tier: AuditTier::Quick,
        enable_vision: false,
        force_full_run: false,
        custom_seed: None,
    };

    let rep_fake = execute_full_audit(reuse_req, &store, &cancel, |_| {})
        .await
        .expect("Saved baseline replay audit should succeed");
    assert_eq!(rep_fake.verdict, VerdictLevel::SpoofedOrReplaced);
    assert!(rep_fake.calibrated_similarity < 55.0);
    assert!(!rep_fake.red_line_alerts.is_empty());

    let _ = std::fs::remove_dir_all(&temp_dir);
}


#[test]
fn test_multi_page_pdf_1_4_builder() {
    use crate::export::{build_pdf_from_jpeg_pages, PdfPagePayload};

    // Minimal valid SOI..EOI JPEG stream for PDF structure verification
    let dummy_jpeg = vec![0xFFu8, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0xFF, 0xD9];
    let b64 = base64::engine::general_purpose::STANDARD.encode(&dummy_jpeg);

    let pages = vec![
        PdfPagePayload {
            width_px: 1190,
            height_px: 1684,
            jpeg_base64: format!("data:image/jpeg;base64,{}", b64),
        },
        PdfPagePayload {
            width_px: 1190,
            height_px: 1684,
            jpeg_base64: b64,
        },
    ];

    let pdf = build_pdf_from_jpeg_pages(&pages).expect("PDF builder should succeed");
    assert!(pdf.starts_with(b"%PDF-1.4\n"));
    let pdf_str = String::from_utf8_lossy(&pdf);
    assert!(pdf_str.contains("/Count 2"));
    assert!(pdf_str.contains("/Filter /DCTDecode"));
    assert!(pdf_str.trim_end().ends_with("%%EOF"));
}
