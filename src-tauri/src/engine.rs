use futures_util::{stream, StreamExt};
use tokio_util::sync::CancellationToken;

use crate::adapters::{build_system_http_client, execute_probe_with_retry, mask_endpoint_host};
use crate::models::{
    AuditProgressEvent, AuditReport, BaselineProbeRecord, DimensionSelfBaseline,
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
    cancel_flag: &CancellationToken,
    mut emit_progress: F,
) -> Result<(OfficialBaselineSummary, Vec<BaselineProbeRecord>), String>
where
    F: FnMut(AuditProgressEvent),
{
    crate::baseline::validate_endpoint(&req.official)?;
    if cancel_flag.is_cancelled() { return Err("任务已手动取消".into()); }
    let (seed_hex, seed32) = derive_seed_bytes(req.custom_seed.as_deref());
    let mut probes = generate_probe_suite(req.tier, req.enable_vision, seed32);
    for probe in &mut probes {probe.execution=Some(crate::execution::ExecutionPlan::for_probe(&req.official,probe)?);}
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
                message: progress_message("官方主采样",probe,trace),
                est_tokens_used: est_tokens,
            });
        },
    )
    .await?;

    let mut invalid = probes.iter().zip(&primary_traces).filter(|(p,t)| !crate::baseline::can_record(p,t));
    let first_invalid = invalid.next();
    let err_count = usize::from(first_invalid.is_some()) + invalid.count();
    if err_count > 0 {
        let first_err = first_invalid.and_then(|(_,t)|t.error.clone())
            .unwrap_or_else(|| "未知错误".to_string());
        return Err(format!(
            "官方基准存在无效采样（{}/{}），未保存不完整基准。首条错误：{}。请检查配置后重新采集。",
            err_count,
            probes.len(),
            first_err
        ));
    }

    // 自洽校准及待测采样继承主采样最终生效的预算与必要参数。
    for (probe,trace) in probes.iter_mut().zip(&primary_traces) {
        probe.execution=trace.diagnostics.request.plan.clone();
        if let Some(temperature)=crate::diagnostics::temperature(trace) {probe.temperature=temperature;}
    }
    let anchor_probes: Vec<CanonicalProbeRequest> = probes
        .iter()
        .filter(|p| p.is_self_cal_anchor)
        .map(reference_locked_probe)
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
                message: progress_message("官方自洽校准",probe,trace),
                est_tokens_used: est_tokens,
            });
        },
    )
    .await?;

    if let Some((_,trace))=anchor_probes.iter().zip(&secondary_traces).find(|(p,t)| !crate::baseline::can_record(p,t)) {
        let reason=trace.error.as_deref().unwrap_or("没有有效响应");
        return Err(format!("自洽校准采样失败，未保存基准：{reason}"));
    }
    let mut sec_iter = secondary_traces.into_iter();
    let mut records: Vec<BaselineProbeRecord> = Vec::with_capacity(probes.len());
    let mut supports_logprobs = false;
    let mut supports_native_thinking = false;

    for (probe, prim) in probes.into_iter().zip(primary_traces) {
        if !prim.logprobs.is_empty() {
            supports_logprobs = true;
        }
        if prim.has_native_thinking_block {
            supports_native_thinking = true;
        }

        if probe.is_self_cal_anchor {
            let sec = sec_iter.next();
            if sec.as_ref().is_some_and(|s|s.is_usable() && prim.is_usable() && !crate::diagnostics::comparable(&prim,s)) {
                return Err("两次官方采样的预算或思考参数不同，未保存不可比较的基准；请提高首次预算并重新采集".into());
            }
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
        sampling: req.official.options.sampling.clone(),
        probe_revision: crate::baseline::PROBE_REVISION,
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
    cancel_flag: &CancellationToken,
    mut emit_progress: F,
) -> Result<AuditReport, String>
where
    F: FnMut(AuditProgressEvent),
{
    crate::baseline::validate_endpoint(&req.suspect)?;
    if cancel_flag.is_cancelled() { return Err("任务已手动取消".into()); }

    // Step 1: Obtain Official Baseline (Live record + persist, OR load from saved SQLite baseline)
    let (reference_mode, mut baseline_summary, mut selected_records) = match &req.official {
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
            let summary = bundle.summary.clone();
            let filtered = crate::baseline::select_records(
                bundle,
                req.tier,
                req.enable_vision,
                *strategy,
            )?;
            if filtered.is_empty() {
                return Err("所选官方基准中无可用探针记录".to_string());
            }
            ("saved_baseline".to_string(), summary, filtered)
        }
    };

    if cancel_flag.is_cancelled() {
        return Err("任务已手动取消".to_string());
    }

    // Sort records by stage (Stage 1 -> Stage 2 -> Stage 3) so Funnel Circuit Breaker works cleanly
    selected_records.sort_by_key(|r| r.probe.stage);
    baseline_summary.self_baselines = compute_self_baselines(&selected_records);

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
            stage_records.iter().map(|r| reference_locked_probe(&r.probe)).collect();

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
                    message: progress_message("待测渠道探测",probe,trace),
                    est_tokens_used: est_tokens,
                });
            },
        )
        .await?;

        completed_records.extend(stage_records);
        suspect_traces.extend(traces);
        for (record,trace) in completed_records.iter().zip(&mut suspect_traces) {crate::diagnostics::enforce_comparable(&record.official_primary,trace);}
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

    if cancel_flag.is_cancelled() { return Err("任务已手动取消".into()); }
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

fn check_stage2_circuit_breaker(
    baseline: &OfficialBaselineSummary,
    records: &[BaselineProbeRecord],
    suspect_traces: &[CanonicalTrace],
) -> Option<String> {
    let mut cal_scores = Vec::new();
    let mut usage_pairs = Vec::new();

    for (rec, sus) in records.iter().zip(suspect_traces.iter()) {
        if crate::evidence::pair_status(rec.probe.dimension,&rec.official_primary,sus)!=crate::evidence::ScoringStatus::Scored {continue;}
        let d = compare_trace_pair(&rec.probe, &rec.official_primary, sus);
        let self_ceil = baseline
            .self_baselines
            .iter()
            .find(|b| b.dimension == rec.probe.dimension)
            .map(DimensionSelfBaseline::usable_ceiling)
            .unwrap_or(0.0);
        if self_ceil <= 0.0 { continue; }
        cal_scores.push((d.raw_similarity / self_ceil).clamp(0.0, 1.0) * 100.0);

        if let (Some(oi), Some(si)) = (
            rec.official_primary.usage.input_tokens,
            sus.usage.input_tokens,
        ) {
            if rec.probe.dimension == crate::models::ProbeDimension::TokenizerWrapper && oi > 0 && si > 0 {
                usage_pairs.push((oi, si));
            }
        }
    }

    if cal_scores.len() * 5 < records.len() * 4 { return None; }
    let mean_cal = cal_scores.iter().sum::<f64>() / (cal_scores.len().max(1) as f64);
    if mean_cal < 44.0 {
        return Some(format!(
            "前两阶段行为相似度为 {:.1}% (< 44% 省流阈值)，差异较大，已跳过长上下文与视觉探针；结论仅覆盖实际执行范围。",
            mean_cal
        ));
    }

    if let Some(reg) = compute_tokenizer_regression(&usage_pairs) {
        if (reg.slope_beta - 1.0).abs() > 0.16 && reg.r_squared > 0.85 && mean_cal < 68.0 {
            return Some(format!(
                "前两阶段计量斜率差异较大 (β={:.3}) 且行为相似度为 {:.1}%，已跳过第三阶段；该结果不能单独证明模型替换。",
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
    cancel_flag: &CancellationToken,
    mut on_each_done: C,
) -> Result<Vec<CanonicalTrace>, String>
where
    C: FnMut(&CanonicalProbeRequest, &CanonicalTrace),
{
    // 有界并发按完成顺序反馈；取消时释放整个请求集合和重试等待，不遗留后台任务。
    let mut pending = stream::iter(probes.iter().cloned().enumerate()).map(|(idx,probe)| async move {
        let trace = execute_probe_with_retry(client, endpoint, &probe).await;
        (idx, probe, trace)
    }).buffer_unordered(CONCURRENCY_LIMIT);
    let mut indexed_results: Vec<(usize, CanonicalTrace)> = Vec::with_capacity(probes.len());
    loop {
        let result = tokio::select! {
            biased;
            _ = cancel_flag.cancelled() => return Err("任务已手动取消".into()),
            result = pending.next() => result,
        };
        let Some((idx, probe, trace)) = result else { break; };
        on_each_done(&probe, &trace);
        indexed_results.push((idx, trace));
    }

    indexed_results.sort_by_key(|(idx, _)| *idx);
    Ok(indexed_results.into_iter().map(|(_, t)| t).collect())
}

fn estimate_trace_tokens(trace: &CanonicalTrace) -> u64 {
    if !trace.diagnostics.attempts.is_empty() {
        return trace.diagnostics.attempts.iter().map(|attempt| {
            u64::from(attempt.usage.input_tokens.unwrap_or(attempt.usage.reference_bpe_input))
                +u64::from(attempt.usage.output_tokens.unwrap_or(attempt.usage.reference_bpe_output))
        }).sum();
    }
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

fn progress_message(label:&str,probe:&CanonicalProbeRequest,trace:&CanonicalTrace)->String {
    format!("{label}：{} · {}{}",probe.title,trace.error.as_deref().unwrap_or("完成"),
        if trace.timing.retry_count>0 {format!(" · 重试 {} 次",trace.timing.retry_count)} else {String::new()})
}

fn reference_locked_probe(probe:&CanonicalProbeRequest)->CanonicalProbeRequest {
    let mut probe=probe.clone();
    if let Some(plan)=&mut probe.execution {plan.budget_retry_mode=crate::execution::BudgetRetryMode::FixedReference;}
    probe
}
