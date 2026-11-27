use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use rand::seq::SliceRandom;
use tokio::sync::Semaphore;

use crate::adapters::{build_system_http_client, execute_probe_with_retry, mask_endpoint_host};
use crate::models::{
    AuditProgressEvent, AuditReport, AuditTier, BaselineProbeRecord, BaselineReuseStrategy,
    CanonicalProbeRequest, CanonicalTrace, EphemeralEndpointConfig, OfficialBaselineSummary,
    OfficialReferenceInput, RecordBaselineOnlyRequest, StartAuditRequest,
};
use crate::probes::{derive_seed_bytes, generate_probe_suite};
use crate::scoring::{
    build_full_audit_report, compare_trace_pair, compute_self_baselines,
    compute_tokenizer_regression,
};
use crate::storage::AppStorage;

const CONCURRENCY_LIMIT: usize = 4;

pub async fn record_official_baseline_flow<F>(
    req: &RecordBaselineOnlyRequest,
    storage: &AppStorage,
    cancel_flag: &Arc<AtomicBool>,
    mut emit_progress: F,
) -> Result<(OfficialBaselineSummary, Vec<BaselineProbeRecord>), String>
where
    F: FnMut(AuditProgressEvent),
{
    let (seed_hex, seed32) = derive_seed_bytes(req.custom_seed.as_deref());
    let probes = generate_probe_suite(req.tier, req.enable_vision, seed32);
    let anchor_count = probes.iter().filter(|p| p.is_self_cal_anchor).count();
    let total_steps = probes.len() + anchor_count;

    let client = build_system_http_client();
    let mut completed = 0usize;
    let mut est_tokens = 0u64;

    emit_progress(AuditProgressEvent {
        phase: "official_baseline".to_string(),
        stage: 1,
        completed_steps: 0,
        total_steps,
        current_probe_title: "初始化官方模型采样队列...".to_string(),
        message: format!(
            "正在连接官方模型 `{}` 生成基准指纹（共 {} 条探针 + {} 条自洽波动校准锚点）",
            req.official.model_id,
            probes.len(),
            anchor_count
        ),
        est_tokens_used: 0,
    });

    let primary_traces = run_batch_probes(
        &client,
        &req.official,
        &probes,
        cancel_flag,
        |probe, trace| {
            completed += 1;
            est_tokens += estimate_trace_tokens(trace);
            emit_progress(AuditProgressEvent {
                phase: "official_baseline".to_string(),
                stage: probe.stage,
                completed_steps: completed,
                total_steps,
                current_probe_title: probe.title.clone(),
                message: format!("官方主采样完成: {}", probe.title),
                est_tokens_used: est_tokens,
            });
        },
    )
    .await?;

    let err_count = primary_traces.iter().filter(|t| t.error.is_some()).count();
    if err_count * 2 >= probes.len().max(1) {
        let first_err = primary_traces
            .iter()
            .find_map(|t| t.error.clone())
            .unwrap_or_else(|| "未知错误".to_string());
        return Err(format!(
            "官方接口超过半数请求失败（{}/{}），首条错误：{}。请检查官方 URL、模型名与 API Key 后重试。",
            err_count,
            probes.len(),
            first_err
        ));
    }

    // Run 2nd pass on anchor probes for Official Self-Consistency Calibration
    let anchor_probes: Vec<CanonicalProbeRequest> = probes
        .iter()
        .filter(|p| p.is_self_cal_anchor)
        .cloned()
        .collect();

    let secondary_traces = run_batch_probes(
        &client,
        &req.official,
        &anchor_probes,
        cancel_flag,
        |probe, trace| {
            completed += 1;
            est_tokens += estimate_trace_tokens(trace);
            emit_progress(AuditProgressEvent {
                phase: "self_calibration".to_string(),
                stage: probe.stage,
                completed_steps: completed,
                total_steps,
                current_probe_title: probe.title.clone(),
                message: format!("官方双次自洽波动校准: {}", probe.title),
                est_tokens_used: est_tokens,
            });
        },
    )
    .await?;

    let mut sec_iter = secondary_traces.into_iter();
    let mut records: Vec<BaselineProbeRecord> = Vec::with_capacity(probes.len());
    let mut supports_logprobs = false;
    let mut supports_native_thinking = false;

    for (probe, prim) in probes.into_iter().zip(primary_traces.into_iter()) {
        if !prim.logprobs.is_empty() {
            supports_logprobs = true;
        }
        if prim.has_native_thinking_block {
            supports_native_thinking = true;
        }

        if probe.is_self_cal_anchor {
            let sec = sec_iter.next();
            let self_sim = sec
                .as_ref()
                .filter(|s| s.error.is_none() && prim.error.is_none())
                .map(|s| compare_trace_pair(&probe, &prim, s).raw_similarity);
            records.push(BaselineProbeRecord {
                probe,
                official_primary: prim,
                official_secondary: sec,
                self_similarity: self_sim,
            });
        } else {
            records.push(BaselineProbeRecord {
                probe,
                official_primary: prim,
                official_secondary: None,
                self_similarity: None,
            });
        }
    }

    let self_baselines = compute_self_baselines(&records);
    let summary = OfficialBaselineSummary {
        id: format!("base-{}", uuid::Uuid::new_v4()),
        name: if req.baseline_name.trim().is_empty() {
            format!(
                "{} ({})",
                req.official.model_id,
                req.tier.display_name()
            )
        } else {
            req.baseline_name.trim().to_string()
        },
        model_id: req.official.model_id.clone(),
        protocol: req.official.protocol,
        tier: req.tier,
        enable_vision: req.enable_vision,
        seed_hex,
        created_at: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        probe_count: records.len(),
        supports_logprobs,
        supports_native_thinking,
        self_baselines,
    };

    storage.save_baseline(&summary, &records)?;
    Ok((summary, records))
}

pub async fn execute_full_audit<F>(
    req: StartAuditRequest,
    storage: &AppStorage,
    cancel_flag: &Arc<AtomicBool>,
    mut emit_progress: F,
) -> Result<AuditReport, String>
where
    F: FnMut(AuditProgressEvent),
{
    cancel_flag.store(false, Ordering::SeqCst);

    // Step 1: Obtain Official Baseline (Live record + persist, OR load from saved SQLite baseline)
    let (reference_mode, baseline_summary, mut selected_records) = match &req.official {
        OfficialReferenceInput::LiveEndpoint {
            endpoint,
            baseline_save_name,
        } => {
            let save_name = baseline_save_name
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| {
                    format!(
                        "{} · {} ({})",
                        endpoint.model_id,
                        req.tier.display_name(),
                        chrono::Local::now().format("%m-%d %H:%M")
                    )
                });
            let rec_req = RecordBaselineOnlyRequest {
                baseline_name: save_name,
                official: endpoint.clone(),
                tier: req.tier,
                enable_vision: req.enable_vision,
                custom_seed: req.custom_seed.clone(),
            };
            let (summary, records) =
                record_official_baseline_flow(&rec_req, storage, cancel_flag, &mut emit_progress)
                    .await?;
            ("live_dual".to_string(), summary, records)
        }
        OfficialReferenceInput::SavedBaseline {
            baseline_id,
            strategy,
        } => {
            let bundle = storage.load_baseline_bundle(baseline_id)?;
            let filtered = select_records_from_saved_baseline(
                bundle.probes,
                req.tier,
                req.enable_vision,
                *strategy,
            );
            if filtered.is_empty() {
                return Err("所选官方基准中无可用探针记录".to_string());
            }
            ("saved_baseline".to_string(), bundle.summary, filtered)
        }
    };

    if cancel_flag.load(Ordering::SeqCst) {
        return Err("任务已手动取消".to_string());
    }

    // Sort records by stage (Stage 1 -> Stage 2 -> Stage 3) so Funnel Circuit Breaker works cleanly
    selected_records.sort_by_key(|r| r.probe.stage);

    let total_suspect_probes = selected_records.len();
    let client = build_system_http_client();
    let mut suspect_traces: Vec<CanonicalTrace> = Vec::with_capacity(total_suspect_probes);
    let mut completed_records: Vec<BaselineProbeRecord> = Vec::with_capacity(total_suspect_probes);
    let mut completed_count = 0usize;
    let mut est_tokens = 0u64;
    let mut early_stopped = false;
    let mut early_stop_reason: Option<String> = None;

    for current_stage in 1..=3u8 {
        let stage_records: Vec<BaselineProbeRecord> = selected_records
            .iter()
            .filter(|r| r.probe.stage == current_stage)
            .cloned()
            .collect();

        if stage_records.is_empty() {
            continue;
        }

        // Before executing expensive Stage 3 (Long-Context & Vision), check Smart Funnel Circuit Breaker
        if current_stage == 3 && !req.force_full_run && completed_records.len() >= 10 {
            if let Some(reason) =
                check_stage2_circuit_breaker(&baseline_summary, &completed_records, &suspect_traces)
            {
                early_stopped = true;
                early_stop_reason = Some(reason.clone());
                emit_progress(AuditProgressEvent {
                    phase: "early_stopped".to_string(),
                    stage: 3,
                    completed_steps: completed_count,
                    total_steps: total_suspect_probes,
                    current_probe_title: "触发高消耗探针省流熔断".to_string(),
                    message: reason,
                    est_tokens_used: est_tokens,
                });
                break;
            }
        }

        let stage_probes: Vec<CanonicalProbeRequest> =
            stage_records.iter().map(|r| r.probe.clone()).collect();

        let traces = run_batch_probes(
            &client,
            &req.suspect,
            &stage_probes,
            cancel_flag,
            |probe, trace| {
                completed_count += 1;
                est_tokens += estimate_trace_tokens(trace);
                emit_progress(AuditProgressEvent {
                    phase: "suspect_probing".to_string(),
                    stage: current_stage,
                    completed_steps: completed_count,
                    total_steps: total_suspect_probes,
                    current_probe_title: probe.title.clone(),
                    message: format!(
                        "待测渠道探测 (Stage {}/3): {}",
                        current_stage, probe.title
                    ),
                    est_tokens_used: est_tokens,
                });
            },
        )
        .await?;

        completed_records.extend(stage_records);
        suspect_traces.extend(traces);
    }

    emit_progress(AuditProgressEvent {
        phase: "scoring".to_string(),
        stage: 3,
        completed_steps: completed_count,
        total_steps: completed_count.max(1),
        current_probe_title: "正在执行统计校准、OLS分词回归与GMM掺水聚类...".to_string(),
        message: "正在生成取证级对比报告...".to_string(),
        est_tokens_used: est_tokens,
    });

    let report_id = format!("rep-{}", uuid::Uuid::new_v4());
    let created_at = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let title = req
        .report_title
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| {
            format!(
                "{} vs 官方 {}",
                req.suspect.label.trim(),
                baseline_summary.model_id
            )
        });

    let report = build_full_audit_report(
        report_id,
        title,
        created_at,
        req.tier,
        reference_mode,
        &baseline_summary,
        req.suspect.label.trim().to_string(),
        req.suspect.protocol,
        mask_endpoint_host(&req.suspect.base_url),
        req.suspect.model_id.trim().to_string(),
        &completed_records,
        &suspect_traces,
        early_stopped,
        early_stop_reason,
    );

    storage.save_report(&report)?;

    emit_progress(AuditProgressEvent {
        phase: "completed".to_string(),
        stage: 3,
        completed_steps: completed_count,
        total_steps: completed_count.max(1),
        current_probe_title: "评测已完成".to_string(),
        message: format!(
            "评测完成！校准同源相似度 {:.1}% · {}",
            report.calibrated_similarity,
            report.verdict.badge_text()
        ),
        est_tokens_used: est_tokens,
    });

    Ok(report)
}

fn select_records_from_saved_baseline(
    mut pool: Vec<BaselineProbeRecord>,
    target_tier: AuditTier,
    enable_vision: bool,
    strategy: BaselineReuseStrategy,
) -> Vec<BaselineProbeRecord> {
    if !enable_vision {
        pool.retain(|r| r.probe.image_png_base64.is_none());
    }

    if strategy == BaselineReuseStrategy::SnapshotLock {
        let max_cap = match target_tier {
            AuditTier::Quick => 20usize,
            AuditTier::Standard => 54usize,
            AuditTier::Deep => 140usize,
        };
        if pool.len() <= max_cap {
            return pool;
        }
        // Deterministic stride selection across dimensions when running Quick against a Deep saved snapshot
        let step = (pool.len() as f64 / max_cap as f64).max(1.0);
        let mut picked = Vec::with_capacity(max_cap);
        for k in 0..max_cap {
            let idx = ((k as f64 * step) as usize).min(pool.len() - 1);
            picked.push(pool[idx].clone());
        }
        picked
    } else {
        // PoolSample: randomized order/subset from local cached official pool to defeat relay request caching
        let mut rng = rand::thread_rng();
        pool.shuffle(&mut rng);
        let target_n = match target_tier {
            AuditTier::Quick => 18usize,
            AuditTier::Standard => 44usize,
            AuditTier::Deep => 96usize,
        };
        pool.truncate(target_n);
        pool
    }
}

fn check_stage2_circuit_breaker(
    baseline: &OfficialBaselineSummary,
    records: &[BaselineProbeRecord],
    suspect_traces: &[CanonicalTrace],
) -> Option<String> {
    let mut cal_scores = Vec::new();
    let mut usage_pairs = Vec::new();

    for (rec, sus) in records.iter().zip(suspect_traces.iter()) {
        let d = compare_trace_pair(&rec.probe, &rec.official_primary, sus);
        let self_ceil = baseline
            .self_baselines
            .iter()
            .find(|b| b.dimension == rec.probe.dimension)
            .map(|b| b.mean_self_sim)
            .unwrap_or(0.92);
        cal_scores.push((d.raw_similarity / self_ceil).clamp(0.0, 1.0) * 100.0);

        if let (Some(oi), Some(si)) = (
            rec.official_primary.usage.input_tokens,
            sus.usage.input_tokens,
        ) {
            if oi > 0 && si > 0 {
                usage_pairs.push((oi, si));
            }
        }
    }

    let mean_cal = cal_scores.iter().sum::<f64>() / (cal_scores.len().max(1) as f64);
    if mean_cal < 44.0 {
        return Some(format!(
            "前两阶段核心指纹校准分仅为 {:.1}% (< 45% 熔断线)，已实锤非目标官方模型，自动跳过高成本长上下文与视觉探针以节省开销。",
            mean_cal
        ));
    }

    if let Some(reg) = compute_tokenizer_regression(&usage_pairs) {
        if (reg.slope_beta - 1.0).abs() > 0.16 && reg.r_squared > 0.85 && mean_cal < 68.0 {
            return Some(format!(
                "前两阶段检出底层 Tokenizer 计费斜率严重背离 (β={:.3}) 且综合相似度仅 {:.1}%，已确认底层模型被替换，自动跳过 Stage 3 高成本长上下文探针。",
                reg.slope_beta, mean_cal
            ));
        }
    }

    None
}

async fn run_batch_probes<C>(
    client: &reqwest::Client,
    endpoint: &EphemeralEndpointConfig,
    probes: &[CanonicalProbeRequest],
    cancel_flag: &Arc<AtomicBool>,
    mut on_each_done: C,
) -> Result<Vec<CanonicalTrace>, String>
where
    C: FnMut(&CanonicalProbeRequest, &CanonicalTrace),
{
    let sem = Arc::new(Semaphore::new(CONCURRENCY_LIMIT));
    let mut handles = Vec::with_capacity(probes.len());

    for (idx, probe) in probes.iter().cloned().enumerate() {
        let sem_clone = sem.clone();
        let client_clone = client.clone();
        let ep_clone = endpoint.clone();
        let cancel_clone = cancel_flag.clone();

        let handle = tokio::spawn(async move {
            let _permit = sem_clone.acquire_owned().await.ok();
            if cancel_clone.load(Ordering::SeqCst) {
                let mut cancelled = CanonicalTrace::default();
                cancelled.error = Some("已取消".to_string());
                return (idx, probe, cancelled);
            }
            let trace = execute_probe_with_retry(&client_clone, &ep_clone, &probe).await;
            (idx, probe, trace)
        });
        handles.push(handle);
    }

    let mut indexed_results: Vec<(usize, CanonicalTrace)> = Vec::with_capacity(probes.len());
    for h in handles {
        let (idx, probe, trace) = h.await.map_err(|e| format!("并发任务异常: {}", e))?;
        if cancel_flag.load(Ordering::SeqCst) {
            return Err("任务已手动取消".to_string());
        }
        on_each_done(&probe, &trace);
        indexed_results.push((idx, trace));
    }

    indexed_results.sort_by_key(|(idx, _)| *idx);
    Ok(indexed_results.into_iter().map(|(_, t)| t).collect())
}

fn estimate_trace_tokens(trace: &CanonicalTrace) -> u64 {
    let inp = trace
        .usage
        .input_tokens
        .unwrap_or(trace.usage.reference_bpe_input) as u64;
    let out = trace
        .usage
        .output_tokens
        .unwrap_or(trace.usage.reference_bpe_output) as u64;
    inp + out
}
