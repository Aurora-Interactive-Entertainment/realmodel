mod answers;
pub mod gmm;
pub mod probability;
mod statistics;
use crate::{
    evidence::{self, is_scorable},
    models::*,
};
pub use statistics::{
    compute_self_baselines, compute_tokenizer_regression, stylometric_similarity,
    verify_logprobs_authenticity,
};

// 按表达风格和选择偏好分组核对重复性，避免混在一个均值中。
pub(crate) const MIN_STYLE_REPEATABILITY: f64 = 0.50;
const MIN_VALID_PROBES: usize = 8;
const MIN_DIMENSIONS: usize = 3;
pub(crate) const HIGH_SIMILARITY: f64 = 92.5;
pub(crate) const LOW_SIMILARITY: f64 = 75.0;
const EARLY_STOP: f64 = 44.0;
const METER_TOLERANCE: f64 = 0.15;
const MIN_METER_TOKENS: u32 = 80;
const METER_OFFSET_TOKENS: f64 = 32.0;

#[derive(Debug, Clone, Default)]
pub struct PairScoreDetail {
    pub raw_similarity: f64,
    pub js_divergence: Option<f64>,
    pub anomaly_tags: Vec<String>,
    pub forensic_note: String,
    pub official_correct: Option<bool>,
    pub suspect_correct: Option<bool>,
}

pub fn compare_trace_pair(
    probe: &CanonicalProbeRequest,
    official: &CanonicalTrace,
    suspect: &CanonicalTrace,
) -> PairScoreDetail {
    if !official.is_usable() || !suspect.is_usable() || !crate::diagnostics::comparable(official, suspect) {
        return PairScoreDetail {
            anomaly_tags: vec!["REQUEST_ERROR".into()],
            forensic_note: "未取得有效对照证据".into(),
            ..Default::default()
        };
    }
    let mut anomaly_tags = Vec::new();
    if suspect.timing.is_pseudo_stream && !official.timing.is_pseudo_stream {
        anomaly_tags.push("PSEUDO_STREAM".into());
    }
    match &probe.rubric {
        ProbeRubric::StylometricProfile => {
            let raw_similarity = stylometric_similarity(&official.text, &suspect.text);
            PairScoreDetail {
                raw_similarity,
                anomaly_tags,
                forensic_note: format!("排版、标点和字符三元组相似度 {:.1}%", raw_similarity * 100.0),
                ..Default::default()
            }
        }
        ProbeRubric::TieBreakerChoice { valid_tokens } => {
            let a = answers::choice(&official.text, valid_tokens);
            let b = answers::choice(&suspect.text, valid_tokens);
            let style = stylometric_similarity(&official.text, &suspect.text);
            let same = a.is_some() && a == b;
            if a.is_none() || b.is_none() {
                anomaly_tags.push("CHOICE_UNCLEAR".into());
            } else if !same {
                anomaly_tags.push("TIE_BREAKER_DIVERGED".into());
            }
            // 缺少明确选项时不把另一侧的选择差异归入风格分。
            let pick = if same || official.text.trim() == suspect.text.trim() {
                1.0
            } else {
                0.0
            };
            PairScoreDetail {
                raw_similarity: (pick + style) / 2.0,
                anomaly_tags,
                forensic_note: format!(
                    "官方选择 {}，待测选择 {}，格式相似度 {:.1}%",
                    a.unwrap_or("未提取到唯一选择"),
                    b.unwrap_or("未提取到唯一选择"),
                    style * 100.0
                ),
                ..Default::default()
            }
        }
        ProbeRubric::LogprobsBranching => {
            if !suspect.logprobs.is_empty() && !verify_logprobs_authenticity(&suspect.logprobs) {
                anomaly_tags.push("FAKE_LOGPROBS".to_string());
                return PairScoreDetail {
                    raw_similarity: 0.0,
                    js_divergence: None,
                    anomaly_tags,
                    forensic_note: "待测端概率数据不满足有效分布约束，需核查上游或协议转换".to_string(),
                    ..Default::default()
                };
            }

            if let (Ok(p), Ok(q)) = (
                probability::distribution(official),
                probability::distribution(suspect),
            ) {
                let jsd_norm = probability::js_divergence(p, q);
                let sim = 1.0 - jsd_norm.sqrt();
                PairScoreDetail {
                    raw_similarity: sim,
                    js_divergence: Some(jsd_norm),
                    anomaly_tags,
                    forensic_note: format!(
                        "比较 1 个位置（答案首 token），JS 散度 {jsd_norm:.4}。A / B / 其他的概率：官方 {:.2}% / {:.2}% / {:.2}%，待测 {:.2}% / {:.2}% / {:.2}%。",
                        p[0]*100.0, p[1]*100.0, p[2]*100.0, q[0]*100.0, q[1]*100.0, q[2]*100.0
                    ),
                    ..Default::default()
                }
            } else {
                PairScoreDetail {
                    raw_similarity: 0.0,
                    js_divergence: None,
                    anomaly_tags,
                    forensic_note: "未取得同一答案位置上的完整概率证据。".into(),
                    ..Default::default()
                }
            }
        }
        ProbeRubric::SystemPromptSniffer {
            canary_token,
            min_expected_words,
        } => {
            let passes =
                |t: &CanonicalTrace| answers::format_pass(t.text.trim(), canary_token, *min_expected_words);
            let a = passes(official);
            let b = passes(suspect);
            if !a {
                anomaly_tags.push("REFERENCE_FORMAT_MISMATCH".into());
            }
            if !b {
                anomaly_tags.push("VERBOSITY_SUPPRESSED".into());
            }
            let label = |ok| if ok { "达标" } else { "未达标" };
            PairScoreDetail {
                raw_similarity: if a == b { 1.0 } else { 0.0 },
                anomaly_tags,
                forensic_note: format!(
                    "格式与篇幅，官方{}，待测{}。仅检查编号、词数、重复填充和末尾标记，未核验语义。",
                    label(a),
                    label(b)
                ),
                ..Default::default()
            }
        }
        _ => {
            let (same, a, b) = answers::compare(probe, official, suspect);
            if !b {
                anomaly_tags.push(answers::failure(probe, suspect).into());
            }
            if !a {
                anomaly_tags.push("REFERENCE_INCORRECT".into());
            }
            let label = |ok| if ok { "正确" } else { "错误" };
            let agreement = if same { "结果相同" } else { "结果不同" };
            let mut note = format!(
                "{}，{}。官方{}，待测{}。",
                answers::task(probe),
                agreement,
                label(a),
                label(b)
            );
            if probe.dimension == ProbeDimension::TokenizerWrapper {
                if let (Some(x), Some(y)) = (official.usage.input_tokens, suspect.usage.input_tokens) {
                    if x > MIN_METER_TOKENS && x.abs_diff(y) as f64 > METER_TOLERANCE * x as f64 {
                        anomaly_tags.push("INPUT_TOKEN_MISMATCH".into());
                    }
                }
            }
            if probe.dimension == ProbeDimension::ThinkingChain {
                if suspect.has_faked_think_tag {
                    anomaly_tags.push("FAKED_THINK_TAG".into());
                }
                let visible = |t: &CanonicalTrace| {
                    if t.has_native_thinking_block {
                        "可见"
                    } else {
                        "不可见"
                    }
                };
                note.push_str(&format!(
                    "协议思考字段官方{}，待测{}，不计分",
                    visible(official),
                    visible(suspect)
                ));
            }
            PairScoreDetail {
                raw_similarity: if same { 1.0 } else { 0.0 },
                official_correct: Some(a),
                suspect_correct: Some(b),
                forensic_note: note,
                anomaly_tags,
                ..Default::default()
            }
        }
    }
}

fn compare_items(records: &[BaselineProbeRecord], traces: &[CanonicalTrace]) -> Vec<ProbeComparisonItem> {
    let calibration = statistics::calibration(records);
    records
        .iter()
        .zip(traces)
        .map(|(record, trace)| {
            let probe = &record.probe;
            let title = match probe.rubric {
                ProbeRubric::ThinkingVerification { .. }
                | ProbeRubric::SystemPromptSniffer { .. }
                | ProbeRubric::LongContextNeedles { .. }
                | ProbeRubric::CapabilityExact { .. }
                | ProbeRubric::TokenizerCalibration { .. } => format!(
                    "{} #{}",
                    answers::task(probe),
                    probe.probe_id.rsplit('-').next().unwrap_or_default()
                ),
                _ => probe.title.clone(),
            };
            let mut suspect = trace.clone();
            crate::diagnostics::enforce_comparable(&record.official_primary, &mut suspect);
            let detail = compare_trace_pair(probe, &record.official_primary, &suspect);
            let anchor = calibration.get(answers::task(probe));
            let ready = anchor.is_some_and(DimensionSelfBaseline::calibration_ready);
            let mut item = ProbeComparisonItem {
                task: answers::task(probe).into(),
                official_correct: detail.official_correct,
                suspect_correct: detail.suspect_correct,
                scoring_status: None,
                scoring_note: None,
                probe_id: probe.probe_id.clone(),
                title,
                stage: probe.stage,
                dimension: probe.dimension,
                prompt_preview: probe.user_prompt.chars().take(96).collect(),
                full_prompt: probe.user_prompt.clone(),
                raw_similarity: detail.raw_similarity * 100.0,
                calibrated_similarity: detail.raw_similarity * 100.0,
                js_divergence: detail.js_divergence,
                cluster_label: "unclassified".into(),
                anomaly_tags: detail.anomaly_tags,
                forensic_note: detail.forensic_note,
                official_trace: record.official_primary.clone(),
                suspect_trace: suspect,
            };
            evidence::assign_status(&mut item, ready);
            if item.scoring_status == Some(evidence::ScoringStatus::MissingCalibration)
                && probe.dimension != ProbeDimension::LogprobsDist
            {
                let rule = if probe.dimension == ProbeDimension::LexicalStyle {
                    format!("该题型均值须达到 {:.0}%", MIN_STYLE_REPEATABILITY * 100.0)
                } else {
                    "每个官方锚点的两次作答结果须一致".to_owned()
                };
                let reason = match anchor {
                    Some(b) => format!(
                        "{}的官方重复得分均值 {:.2}%，最低 {:.2}%，{rule}",
                        item.task,
                        b.mean_self_sim * 100.0,
                        b.min_self_sim.unwrap_or_default() * 100.0
                    ),
                    None => format!("{}缺少完整的官方重复采样，{rule}", item.task),
                };
                item.scoring_note = Some(format!("{reason}，未计行为分。{}", item.forensic_note));
            }
            if !is_scorable(&item) {
                item.calibrated_similarity = 0.0;
                if item.scoring_status != Some(evidence::ScoringStatus::MissingCalibration) {
                    item.official_correct = None;
                    item.suspect_correct = None;
                }
            }
            item
        })
        .collect()
}

pub(crate) fn early_stop(
    baseline: &OfficialBaselineSummary,
    records: &[BaselineProbeRecord],
    traces: &[CanonicalTrace],
) -> Option<String> {
    let items = compare_items(records, traces);
    let dimensions = statistics::dimensions(&items, records, &baseline.self_baselines);
    let active = dimensions.iter().filter(|d| d.active);
    if active.clone().count() < MIN_DIMENSIONS
        || !evidence::covered(active.map(|d| d.probe_count).sum(), records.len())
    {
        return None;
    }
    let upper = statistics::possible_scores(&dimensions)[1];
    (upper<EARLY_STOP).then(||format!("前两阶段覆盖达标的维度行为分最高为 {upper:.1}%，低于省流阈值 {EARLY_STOP:.0}%，已跳过第三阶段并暂停综合裁决。"))
}

fn diagnostics(
    items: &[ProbeComparisonItem],
    summary: &evidence::EvidenceSummary,
    regression: Option<&TokenizerRegressionStats>,
) -> Vec<RedLineAlert> {
    let mut alerts = crate::diagnostics::failure_alerts(items);
    let mut warn = |code: &str, title: &str, detail: String| {
        alerts.push(RedLineAlert {
            code: code.into(),
            title: title.into(),
            severity: "warning".into(),
            evidence: detail,
        })
    };
    if summary.scored < summary.total {
        warn(
            "PARTIAL_EVIDENCE",
            "部分探针未取得有效证据",
            summary.description(),
        );
    }
    if let Some(reg) = regression
        .filter(|r| !r.tokenizer_consistent || r.estimated_hidden_prompt_tokens >= METER_OFFSET_TOKENS)
    {
        warn(
            "TOKENIZER_MISMATCH",
            "输入 Token 计量差异",
            format!(
                "{} 对计量，斜率 {:.3}，截距 {:.1}，R² {:.3}。仅供排查上游计量和协议差异，不参与评分。",
                reg.sample_pairs, reg.slope_beta, reg.intercept_alpha, reg.r_squared
            ),
        );
    }
    if summary.invalid_logprobs > 0 {
        warn(
            "INVALID_LOGPROBS",
            "概率证据不可比",
            format!("已排除 {} 条概率记录。", summary.invalid_logprobs),
        );
    }
    let valid: Vec<_> = items.iter().filter(|p| is_scorable(p)).collect();
    let thinking: Vec<_> = valid
        .iter()
        .filter(|p| p.dimension == ProbeDimension::ThinkingChain)
        .collect();
    let off = thinking
        .iter()
        .filter(|p| p.official_trace.has_native_thinking_block)
        .count();
    let sus = thinking
        .iter()
        .filter(|p| p.suspect_trace.has_native_thinking_block)
        .count();
    if off != sus {
        warn(
            "NATIVE_THINKING_MISSING",
            "思考字段可见性不同",
            format!(
                "推理题共 {} 条，官方可见 {off} 条，待测可见 {sus} 条。思考内容或摘要的篇幅不影响得分。",
                thinking.len()
            ),
        );
    }
    for (tag, code, title) in [
        ("NATIVE_TOOL_MISSING", "NATIVE_TOOL_MISSING", "缺少原生工具调用"),
        (
            "LONG_CONTEXT_TRUNCATED",
            "LONG_CONTEXT_TRUNCATED",
            "凭证或求和未通过",
        ),
        (
            "VERBOSITY_SUPPRESSED",
            "OUTPUT_LENGTH_SUPPRESSED",
            "格式或篇幅未达要求",
        ),
    ] {
        let count = valid
            .iter()
            .filter(|p| p.anomaly_tags.iter().any(|s| s == tag))
            .count();
        if count > 0 {
            warn(
                code,
                title,
                format!("待测端有 {count} 条未通过对应题目要求，请核查原始回答。"),
            );
        }
    }
    alerts
}

// 复用原有的行为低分参考线。分项比较只看双方结果，一致的错误不会触发差异。
fn weak_tasks(dimensions: &[DimensionScore], missing: Option<f64>) -> Vec<&str> {
    dimensions
        .iter()
        .filter(|d| d.active && d.dimension != ProbeDimension::LexicalStyle)
        .flat_map(|d| &d.tasks)
        .filter(|t| t.format_passed.is_none())
        .filter_map(|t| {
            let score = t.similarity?;
            let value = missing.map_or(score, |fill| {
                (score * t.scored as f64 + fill * (t.planned - t.scored) as f64) / t.planned as f64
            });
            (value < LOW_SIMILARITY).then_some(t.name.as_str())
        })
        .collect()
}

fn behavior_level(score: f64, has_weak_task: bool) -> VerdictLevel {
    if score < LOW_SIMILARITY {
        VerdictLevel::SpoofedOrReplaced
    } else if score < HIGH_SIMILARITY || has_weak_task {
        VerdictLevel::QuantizedOrModified
    } else {
        VerdictLevel::Authentic
    }
}

#[allow(clippy::too_many_arguments)]
pub fn build_full_audit_report(
    report_id: String,
    report_title: String,
    created_at: String,
    tier: AuditTier,
    reference_mode: String,
    baseline: &OfficialBaselineSummary,
    suspect_label: String,
    suspect_protocol: ProtocolType,
    suspect_host_masked: String,
    suspect_model_id: String,
    records: &[BaselineProbeRecord],
    suspect_traces: &[CanonicalTrace],
    early_stopped: bool,
    early_stop_reason: Option<String>,
) -> AuditReport {
    let mut probe_items = compare_items(records, suspect_traces);
    let mut evidence_summary = evidence::EvidenceSummary::from_items(&probe_items);
    evidence_summary.total = records.len();
    evidence_summary.not_run = records.len() - probe_items.len();
    let pairs: Vec<_> = probe_items
        .iter()
        .filter(|p| is_scorable(p) && p.dimension == ProbeDimension::TokenizerWrapper)
        .filter_map(|p| {
            p.official_trace
                .usage
                .input_tokens
                .zip(p.suspect_trace.usage.input_tokens)
        })
        .filter(|(a, b)| *a > 0 && *b > 0)
        .collect();
    let tokenizer_regression = compute_tokenizer_regression(&pairs);
    let mut red_lines = diagnostics(&probe_items, &evidence_summary, tokenizer_regression.as_ref());
    let mut dimension_scores = statistics::dimensions(&probe_items, records, &baseline.self_baselines);
    let planned: Vec<_> = dimension_scores.iter().filter(|d| d.planned_count > 0).collect();
    let missing: Vec<_> = planned
        .iter()
        .filter(|d| !d.active)
        .map(|d| format!("{} {}/{}", d.code, d.probe_count, d.planned_count))
        .collect();
    let enough = !early_stopped
        && evidence_summary.not_run == 0
        && evidence_summary.scored >= MIN_VALID_PROBES
        && evidence::covered(evidence_summary.scored, evidence_summary.total)
        && planned.len() >= MIN_DIMENSIONS
        && missing.is_empty();
    let dilution = gmm::analyze_covered(&mut probe_items, &dimension_scores);
    let groups = statistics::groups(&probe_items);
    let observed = statistics::aggregate(&groups);
    let observed_behavior = (enough && evidence_summary.scored < evidence_summary.total).then(|| {
        let [minimum, maximum] = statistics::possible_scores(&dimension_scores);
        BehaviorRange {
            observed,
            minimum,
            maximum,
        }
    });
    let uncertain = observed_behavior.as_ref().is_some_and(|b| {
        behavior_level(b.minimum, !weak_tasks(&dimension_scores, Some(0.0)).is_empty())
            != behavior_level(b.maximum, !weak_tasks(&dimension_scores, Some(100.0)).is_empty())
    });
    let weak = weak_tasks(&dimension_scores, None).join("、");
    if !weak.is_empty() {
        red_lines.push(RedLineAlert {
            code: "TASK_BEHAVIOR_GAP".into(),
            severity: "warning".into(),
            title: "分项行为差异较大".into(),
            evidence: format!("{weak}的行为一致性低于 {LOW_SIMILARITY:.0}%，不能给出高度一致结论。"),
        });
    }
    let (calibrated_total, (ci_95_low, ci_95_high)) = if enough && !uncertain {
        for d in dimension_scores.iter_mut().filter(|d| d.active) {
            d.weight_normalized = 1.0 / groups.len() as f64;
        }
        (observed, statistics::confidence_interval(&groups))
    } else {
        (0.0, (0.0, 0.0))
    };
    let performance = statistics::performance(&probe_items);
    for task in dimension_scores.iter().flat_map(|d| &d.tasks) {
        if let Some(delta) = task.capability_delta_pp.filter(|d| *d != 0.0) {
            red_lines.push(RedLineAlert {
                code: "TASK_ACCURACY_GAP".into(),
                severity: "warning".into(),
                title: format!("{}正确率差异", task.name),
                evidence: format!(
                    "{} 条同题对照，待测正确率相对官方 {delta:+.1} 个百分点。单列展示，未调整行为分。",
                    task.evaluated
                ),
            });
        }
    }
    for d in dimension_scores
        .iter()
        .filter(|d| d.active && d.official_self_baseline < LOW_SIMILARITY)
    {
        red_lines.push(RedLineAlert {
            code: "REFERENCE_VARIATION".into(),
            title: format!("{} 官方重复得分偏低", d.code),
            severity: "warning".into(),
            evidence: format!(
                "{}。解读该维度时请考虑基准自身的波动，未据此放大分数。",
                d.status_note
            ),
        });
    }
    let (verdict, verdict_summary) = if !enough {
        let reason = if missing.is_empty() {
            String::new()
        } else {
            format!("未达标维度 {}。", missing.join("、"))
        };
        let note = format!(
            "{}{}总体和每个计划维度均须达到 {}%，每个计划题型也须达到同一门槛，\
             且至少有 {MIN_VALID_PROBES} 条、{MIN_DIMENSIONS} 个维度。未完成计划或未达标，暂停综合裁决。",
            evidence_summary.description(),
            reason,
            evidence::MIN_COVERAGE_PERCENT
        );
        (VerdictLevel::Inconclusive, note)
    } else if uncertain {
        (
            VerdictLevel::Inconclusive,
            "缺失请求可能使综合或分项行为分跨越裁决线，暂停综合裁决。".into(),
        )
    } else {
        let level = behavior_level(calibrated_total, !weak.is_empty());
        let note = format!(
            "{}。计划维度等权，行为分 {calibrated_total:.1}%，探针重采样区间 [{ci_95_low:.1}%, {ci_95_high:.1}%]。\
             确定题比较作答结果，两端正确率和能力差异单独列出。仅描述本次行为，不能证明模型身份或流量配比。",
            level.badge_text()
        );
        (level, note)
    };
    AuditReport {
        observed_behavior,
        performance,
        repeat_checks: Vec::new(),
        scoring_revision: crate::evidence::SCORING_REVISION,
        evidence_summary,
        id: report_id,
        report_title,
        created_at,
        tier,
        seed_hex: baseline.seed_hex.clone(),
        reference_mode,
        baseline_id: baseline.id.clone(),
        baseline_name: baseline.name.clone(),
        official_model_id: baseline.model_id.clone(),
        official_protocol: baseline.protocol,
        suspect_label,
        suspect_protocol,
        suspect_host_masked,
        suspect_model_id,
        calibrated_similarity: calibrated_total,
        raw_similarity: calibrated_total,
        ci_95_low,
        ci_95_high,
        verdict,
        verdict_summary,
        early_stopped,
        early_stop_reason,
        red_line_alerts: red_lines,
        tokenizer_regression,
        dilution,
        dimension_scores,
        probe_items,
    }
}
