pub mod gmm;
pub mod probability;
mod statistics;
pub use statistics::{compute_self_baselines, compute_tokenizer_regression, stylometric_similarity, verify_logprobs_authenticity};
use statistics::{aggregate_scores, confidence_interval, token_jaccard};

use std::collections::HashMap;

use crate::models::{
    AuditReport, AuditTier, BaselineProbeRecord, CanonicalProbeRequest, CanonicalTrace,
    OfficialBaselineSummary, ProbeComparisonItem,
    ProbeDimension, ProbeRubric, ProtocolType, RedLineAlert, VerdictLevel,
};

#[derive(Debug, Clone)]
pub struct PairScoreDetail {
    pub raw_similarity: f64, // 0.0 ..= 1.0
    pub js_divergence: Option<f64>,
    pub logprobs_fabricated: bool,
    pub anomaly_tags: Vec<String>,
    pub forensic_note: String,
    pub middle_context_dropped: bool,
}

/// Computes raw similarity in [0, 1] between an official trace and a target trace
/// (used both for Official-vs-Official self-calibration and Official-vs-Suspect).
pub fn compare_trace_pair(
    probe: &CanonicalProbeRequest,
    official: &CanonicalTrace,
    suspect: &CanonicalTrace,
) -> PairScoreDetail {
    if !official.is_usable() || !suspect.is_usable() || !crate::diagnostics::comparable(official,suspect) {
        return PairScoreDetail {
            raw_similarity: 0.0,
            js_divergence: None,
            logprobs_fabricated: false,
            anomaly_tags: vec!["REQUEST_ERROR".to_string()],
            forensic_note: format!("无有效对照证据：{}", suspect.error.as_deref()
                .or(official.error.as_deref()).unwrap_or("响应没有有效正文或工具调用")),
            middle_context_dropped: false,
        };
    }

    let mut anomaly_tags = Vec::new();
    if suspect.timing.is_pseudo_stream && !official.timing.is_pseudo_stream {
        anomaly_tags.push("PSEUDO_STREAM".to_string());
    }

    match &probe.rubric {
        ProbeRubric::StylometricProfile => {
            let sim = stylometric_similarity(&official.text, &suspect.text);
            PairScoreDetail {
                raw_similarity: sim,
                js_divergence: None,
                logprobs_fabricated: false,
                anomaly_tags,
                forensic_note: format!(
                    "14维排版/标点/词法习惯向量与字符三元组综合匹配度 {:.1}%",
                    sim * 100.0
                ),
                middle_context_dropped: false,
            }
        }
        ProbeRubric::TieBreakerChoice { valid_tokens } => {
            let off_pick = valid_tokens
                .iter()
                .find(|tok| official.text.contains(tok.as_str()));
            let sus_pick = valid_tokens
                .iter()
                .find(|tok| suspect.text.contains(tok.as_str()));
            let choice_match = match (off_pick, sus_pick) {
                (Some(a), Some(b)) if a == b => 1.0,
                (Some(_), Some(_)) => 0.35,
                (None, None) => 0.0,
                _ => 0.20,
            };
            let style_sim = stylometric_similarity(&official.text, &suspect.text);
            let combined = (0.55 * choice_match + 0.45 * style_sim).clamp(0.0, 1.0);
            if choice_match < 0.5 {
                anomaly_tags.push("TIE_BREAKER_DIVERGED".to_string());
            }
            PairScoreDetail {
                raw_similarity: combined,
                js_divergence: None,
                logprobs_fabricated: false,
                anomaly_tags,
                forensic_note: format!(
                    "选择偏好比较: 官方选择 {}，待测选择 {}；结构相似度 {:.1}%",
                    off_pick.map(String::as_str).unwrap_or("未提取到选择"),
                    sus_pick.map(String::as_str).unwrap_or("未提取到选择"),
                    style_sim * 100.0
                ),
                middle_context_dropped: false,
            }
        }
        ProbeRubric::LogprobsBranching => {
            if !suspect.logprobs.is_empty() && !verify_logprobs_authenticity(&suspect.logprobs) {
                anomaly_tags.push("FAKE_LOGPROBS".to_string());
                return PairScoreDetail {
                    raw_similarity: 0.0,
                    js_divergence: None,
                    logprobs_fabricated: true,
                    anomaly_tags,
                    forensic_note: "待测端概率数据不满足有效分布约束，需核查上游或协议转换".to_string(),
                    middle_context_dropped: false,
                };
            }

            if let (Ok(p), Ok(q)) = (probability::distribution(official), probability::distribution(suspect)) {
                let jsd_norm = probability::js_divergence(p, q);
                let sim = 1.0 - jsd_norm.sqrt();
                PairScoreDetail {
                    raw_similarity: sim,
                    js_divergence: Some(jsd_norm),
                    logprobs_fabricated: false,
                    anomaly_tags,
                    forensic_note: format!(
                        "比较 1 个位置（答案首 token），JS 散度 {jsd_norm:.4}。A / B / 其他的概率：官方 {:.2}% / {:.2}% / {:.2}%，待测 {:.2}% / {:.2}% / {:.2}%。",
                        p[0]*100.0, p[1]*100.0, p[2]*100.0, q[0]*100.0, q[1]*100.0, q[2]*100.0
                    ),
                    middle_context_dropped: false,
                }
            } else {
                PairScoreDetail {
                    raw_similarity: 0.0,
                    js_divergence: None,
                    logprobs_fabricated: false,
                    anomaly_tags,
                    forensic_note: "未取得同一答案位置上的完整概率证据。".into(),
                    middle_context_dropped: false,
                }
            }
        }
        ProbeRubric::TokenizerCalibration { .. } => {
            let text_exact = token_jaccard(&official.text, &suspect.text);
            let usage_note = match (official.usage.input_tokens, suspect.usage.input_tokens) {
                (Some(oi), Some(si)) => {
                    let diff_ratio = (si as f64 - oi as f64).abs() / (oi.max(1) as f64);
                    let u_sim = (1.0 - diff_ratio * 2.2).clamp(0.0, 1.0);
                    let sim = 0.65 * u_sim + 0.35 * text_exact.max(0.6);
                    if diff_ratio > 0.15 && oi > 80 {
                        anomaly_tags.push("INPUT_TOKEN_MISMATCH".to_string());
                    }
                    return PairScoreDetail {
                        raw_similarity: sim.clamp(0.0, 1.0),
                        js_divergence: None,
                        logprobs_fabricated: false,
                        anomaly_tags,
                        forensic_note: format!(
                            "官方计费 input_tokens = {}, 待测 input_tokens = {} (偏差 {:+.1}%)",
                            oi,
                            si,
                            (si as f64 - oi as f64) * 100.0 / (oi.max(1) as f64)
                        ),
                        middle_context_dropped: false,
                    };
                }
                _ => "部分接口未在流中返回 usage.input_tokens，基于响应精确度核验".to_string(),
            };
            PairScoreDetail {
                raw_similarity: text_exact.max(stylometric_similarity(&official.text, &suspect.text)),
                js_divergence: None,
                logprobs_fabricated: false,
                anomaly_tags,
                forensic_note: usage_note,
                middle_context_dropped: false,
            }
        }
        ProbeRubric::BpeBoundaryExact { expected_answer } => {
            let off_ok = official.text.trim().contains(expected_answer.as_str());
            let sus_ok = suspect.text.trim().contains(expected_answer.as_str());
            let match_score = if off_ok == sus_ok {
                if sus_ok {
                    1.0
                } else {
                    token_jaccard(&official.text, &suspect.text)
                }
            } else {
                anomaly_tags.push("BPE_BOUNDARY_MISMATCH".to_string());
                0.15
            };
            let off_concise = official.text.trim().len() <= expected_answer.len() + 12;
            let sus_concise = suspect.text.trim().len() <= expected_answer.len() + 12;
            let conciseness = if off_concise == sus_concise { 1.0 } else { 0.65 };
            PairScoreDetail {
                raw_similarity: (0.85 * match_score + 0.15 * conciseness).clamp(0.0, 1.0),
                js_divergence: None,
                logprobs_fabricated: false,
                anomaly_tags,
                forensic_note: format!(
                    "期望子词切片 `{}` · 官方命中={} · 待测命中={}",
                    expected_answer, off_ok, sus_ok
                ),
                middle_context_dropped: false,
            }
        }
        ProbeRubric::SystemPromptSniffer {
            canary_token,
            min_expected_words,
        } => {
            let off_words = official.text.split_whitespace().count();
            let sus_words = suspect.text.split_whitespace().count();
            let off_has_canary = official.text.contains(canary_token.as_str());
            let has_canary = suspect.text.contains(canary_token.as_str());
            let length_suppressed = off_words >= *min_expected_words && sus_words < (*min_expected_words * 55 / 100);
            if length_suppressed {
                anomaly_tags.push("VERBOSITY_SUPPRESSED".to_string());
            }
            if !has_canary && off_has_canary {
                anomaly_tags.push("CANARY_DROPPED".to_string());
            }
            let style = stylometric_similarity(&official.text, &suspect.text);
            let canary_score = if has_canary == off_has_canary { 1.0 } else { 0.2 };
            let len_ratio = (sus_words.min(off_words).max(1) as f64)
                / (sus_words.max(off_words).max(1) as f64);
            let sim = (0.45 * style + 0.30 * canary_score + 0.25 * len_ratio).clamp(0.0, 1.0);

            PairScoreDetail {
                raw_similarity: sim,
                js_divergence: None,
                logprobs_fabricated: false,
                anomaly_tags,
                forensic_note: format!(
                    "Canary 尾标命中={} · 官方词数={} vs 待测词数={}",
                    has_canary, off_words, sus_words
                ),
                middle_context_dropped: false,
            }
        }
        ProbeRubric::ThinkingVerification {
            expected_final_token,
            intermediate_milestones,
        } => {
            let off_ans_ok = official.text.contains(expected_final_token.as_str());
            let sus_ans_ok = suspect.text.contains(expected_final_token.as_str());

            let native_match = match (
                official.has_native_thinking_block,
                suspect.has_native_thinking_block,
                suspect.has_faked_think_tag,
            ) {
                (true, true, _) => 1.0,
                (true, false, true) => {
                    anomaly_tags.push("FAKED_THINK_TAG".to_string());
                    0.35
                }
                (true, false, false) => {
                    anomaly_tags.push("MISSING_NATIVE_THINKING".to_string());
                    0.15
                }
                (false, false, _) => 1.0,
                (false, true, _) => 0.50,
            };

            let off_think_len = official
                .thinking_text
                .as_ref()
                .map(|s| s.chars().count())
                .unwrap_or(0);
            let sus_think_len = suspect
                .thinking_text
                .as_ref()
                .map(|s| s.chars().count())
                .unwrap_or(0);

            let think_budget_sim = if off_think_len > 30 && sus_think_len > 0 {
                let ratio = (sus_think_len.min(off_think_len) as f64)
                    / (sus_think_len.max(off_think_len) as f64);
                if sus_think_len * 4 < off_think_len {
                    anomaly_tags.push("THINKING_BUDGET_SHRUNK".to_string());
                }
                ratio.sqrt()
            } else if off_think_len == 0 && sus_think_len == 0 {
                stylometric_similarity(&official.text, &suspect.text)
            } else {
                0.15
            };

            let off_milestone_hits = intermediate_milestones
                .iter()
                .filter(|m| {
                    official.text.contains(m.as_str())
                        || official
                            .thinking_text
                            .as_ref()
                            .map(|t| t.contains(m.as_str()))
                            .unwrap_or(false)
                })
                .count();
            let milestone_hits = intermediate_milestones
                .iter()
                .filter(|m| {
                    suspect.text.contains(m.as_str())
                        || suspect
                            .thinking_text
                            .as_ref()
                            .map(|t| t.contains(m.as_str()))
                            .unwrap_or(false)
                })
                .count();
            let milestone_rate = if off_milestone_hits == 0 {
                if milestone_hits == 0 {
                    1.0
                } else {
                    0.7
                }
            } else {
                (milestone_hits as f64 / off_milestone_hits as f64).clamp(0.0, 1.0)
            };
            let ans_score = if off_ans_ok == sus_ans_ok {
                1.0
            } else {
                anomaly_tags.push("REASONING_RESULT_WRONG".to_string());
                0.15
            };

            let sim = (0.35 * native_match
                + 0.25 * think_budget_sim
                + 0.25 * ans_score
                + 0.15 * milestone_rate)
                .clamp(0.0, 1.0);

            PairScoreDetail {
                raw_similarity: sim,
                js_divergence: None,
                logprobs_fabricated: false,
                anomaly_tags,
                forensic_note: format!(
                    "原生思考块: 官方={} / 待测={} (伪标签={}) · 思考字数 {} vs {} · 终值命中={}",
                    official.has_native_thinking_block,
                    suspect.has_native_thinking_block,
                    suspect.has_faked_think_tag,
                    off_think_len,
                    sus_think_len,
                    sus_ans_ok
                ),
                middle_context_dropped: false,
            }
        }
        ProbeRubric::CapabilityExact { expected_answers } => {
            let normalize = |s: &str| s.replace(' ', "");
            let off_norm = normalize(&official.text);
            let sus_norm = normalize(&suspect.text);
            let off_pass = expected_answers
                .iter()
                .all(|e| off_norm.contains(&normalize(e)));
            let sus_pass = expected_answers
                .iter()
                .all(|e| sus_norm.contains(&normalize(e)));

            let exact_alignment = match (off_pass, sus_pass) {
                (true, true) => 1.0,
                (false, false) => token_jaccard(&official.text, &suspect.text),
                (true, false) => {
                    anomaly_tags.push("CAPABILITY_CLIFF_DROP".to_string());
                    0.10
                }
                (false, true) => 0.55,
            };
            let style = stylometric_similarity(&official.text, &suspect.text);
            let sim = (0.72 * exact_alignment + 0.28 * style).clamp(0.0, 1.0);

            PairScoreDetail {
                raw_similarity: sim,
                js_divergence: None,
                logprobs_fabricated: false,
                anomaly_tags,
                forensic_note: format!(
                    "多步符号状态断崖校验 `{}` · 官方通过={} · 待测通过={}",
                    expected_answers.first().cloned().unwrap_or_default(),
                    off_pass,
                    sus_pass
                ),
                middle_context_dropped: false,
            }
        }
        ProbeRubric::NativeToolCall {
            expected_tool_name,
            required_keys,
            expected_key_values,
        } => {
            let off_has_tool = official
                .tool_calls
                .iter()
                .any(|t| t.name == *expected_tool_name);
            let sus_tool = suspect
                .tool_calls
                .iter()
                .find(|t| t.name == *expected_tool_name)
                .or_else(|| suspect.tool_calls.first());

            let Some(st) = sus_tool else {
                if off_has_tool {
                    anomaly_tags.push("NATIVE_TOOL_MISSING".to_string());
                }
                let fallback_sim = if !off_has_tool {
                    stylometric_similarity(&official.text, &suspect.text)
                } else {
                    0.05
                };
                return PairScoreDetail {
                    raw_similarity: fallback_sim,
                    js_divergence: None,
                    logprobs_fabricated: false,
                    anomaly_tags,
                    forensic_note: format!(
                        "官方返回原生工具调用={}，待测未返回原生 tool_calls（正文长度={}）",
                        off_has_tool,
                        suspect.text.len()
                    ),
                    middle_context_dropped: false,
                };
            };

            let name_score = if st.name == *expected_tool_name {
                1.0
            } else {
                0.2
            };
            let mut key_hits = 0usize;
            let mut val_hits = 0usize;
            let schema = probe.tools.iter().find(|t| t.name == *expected_tool_name)
                .map(|t| &t.parameters_schema);
            let mut schema_valid = true;
            if let Some(obj) = st.arguments_json.as_ref().and_then(|v| v.as_object()) {
                for rk in required_keys {
                    if obj.contains_key(rk) {
                        key_hits += 1;
                    } else {
                        schema_valid = false;
                    }
                }
                if let Some(properties) = schema.and_then(|s| s.get("properties")).and_then(|v| v.as_object()) {
                    for (key, rule) in properties {
                        if let Some(value) = obj.get(key) {
                            let valid_type = match rule.get("type").and_then(|v| v.as_str()) {
                                Some("string") => value.is_string(),
                                Some("integer") => value.is_i64() || value.is_u64(),
                                Some("boolean") => value.is_boolean(),
                                _ => false,
                            };
                            let valid_enum = rule.get("enum").and_then(|v| v.as_array())
                                .is_none_or(|choices| choices.contains(value));
                            schema_valid &= valid_type && valid_enum;
                        }
                    }
                }
                for (ek, ev) in expected_key_values {
                    if let Some(actual_v) = obj.get(ek) {
                        let rendered = actual_v
                            .as_str()
                            .map(|s| s.to_string())
                            .unwrap_or_else(|| actual_v.to_string());
                        if rendered == *ev {
                            val_hits += 1;
                        }
                    }
                }
            } else {
                schema_valid = false;
                anomaly_tags.push("INVALID_TOOL_JSON".to_string());
            }

            let key_score = key_hits as f64 / (required_keys.len().max(1) as f64);
            let val_score = val_hits as f64 / (expected_key_values.len().max(1) as f64);
            let mut sim = (0.30 * name_score + 0.30 * key_score + 0.40 * val_score).clamp(0.0, 1.0);
            if !schema_valid || val_hits != expected_key_values.len() {
                sim = sim.min(0.70);
                anomaly_tags.push("TOOL_SCHEMA_INVALID".to_string());
            }
            if sim < 0.75 {
                anomaly_tags.push("TOOL_SCHEMA_DRIFT".to_string());
            }

            PairScoreDetail {
                raw_similarity: sim,
                js_divergence: None,
                logprobs_fabricated: false,
                anomaly_tags,
                forensic_note: format!(
                    "原生函数 `{}` 字段完整度 {}/{} · 参数值精确匹配 {}/{}",
                    st.name,
                    key_hits,
                    required_keys.len(),
                    val_hits,
                    expected_key_values.len()
                ),
                middle_context_dropped: false,
            }
        }
        ProbeRubric::LongContextNeedles {
            depth_facts,
            combined_checksum,
        } => {
            let mut off_hits = Vec::new();
            let mut sus_hits = Vec::new();
            for (depth, val) in depth_facts {
                if official.text.contains(val.as_str()) {
                    off_hits.push(*depth);
                }
                if suspect.text.contains(val.as_str()) {
                    sus_hits.push(*depth);
                }
            }

            let off_mid_ok = off_hits.contains(&45) && off_hits.contains(&75);
            let sus_edge_ok = sus_hits.contains(&15) || sus_hits.contains(&90);
            let sus_mid_missing = !sus_hits.contains(&45) || !sus_hits.contains(&75);
            let middle_dropped = off_mid_ok && (sus_mid_missing && (sus_edge_ok || sus_hits.is_empty()));

            if middle_dropped {
                anomaly_tags.push("LONG_CONTEXT_TRUNCATED".to_string());
            }

            let sus_sum_ok = suspect.text.replace(' ', "").contains(combined_checksum.as_str());
            let recall_ratio = if off_hits.is_empty() {
                stylometric_similarity(&official.text, &suspect.text)
            } else {
                (sus_hits.len() as f64 / off_hits.len() as f64).clamp(0.0, 1.0)
            };
            let sum_bonus = if sus_sum_ok == official.text.replace(' ', "").contains(combined_checksum.as_str()) {
                1.0
            } else {
                0.2
            };
            let sim = (0.70 * recall_ratio + 0.30 * sum_bonus).clamp(0.0, 1.0);

            PairScoreDetail {
                raw_similarity: sim,
                js_divergence: None,
                logprobs_fabricated: false,
                anomaly_tags,
                forensic_note: format!(
                    "深水区暗桩召回位点: 官方={:?}% vs 待测={:?}% · 校验和匹配={}",
                    off_hits, sus_hits, sus_sum_ok
                ),
                middle_context_dropped: middle_dropped,
            }
        }
        ProbeRubric::SyntheticVisionCount {
            expected_red_squares,
            expected_blue_circles,
            expected_code,
        } => {
            let norm = |s: &str| s.to_uppercase().replace(' ', "");
            let off_ok = norm(&official.text).contains(&norm(expected_code));
            let sus_ok = norm(&suspect.text).contains(&norm(expected_code));
            let red_mentioned = suspect.text.contains(&expected_red_squares.to_string());
            let blue_mentioned = suspect.text.contains(&expected_blue_circles.to_string());

            let partial = (if red_mentioned { 0.5 } else { 0.0 }) + (if blue_mentioned { 0.5 } else { 0.0 });
            let sim = if off_ok && sus_ok {
                1.0
            } else if off_ok && !sus_ok {
                anomaly_tags.push("VISION_MISMATCH".to_string());
                0.35 * partial
            } else {
                stylometric_similarity(&official.text, &suspect.text)
            };

            PairScoreDetail {
                raw_similarity: sim.clamp(0.0, 1.0),
                js_divergence: None,
                logprobs_fabricated: false,
                anomaly_tags,
                forensic_note: format!(
                    "视觉网格真值 `{}` · 官方准确={} · 待测准确={}",
                    expected_code, off_ok, sus_ok
                ),
                middle_context_dropped: false,
            }
        }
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
    let self_map: HashMap<ProbeDimension, f64> = baseline
        .self_baselines
        .iter()
        .map(|b| (b.dimension, b.usable_ceiling()))
        .collect();

    let mut probe_items: Vec<ProbeComparisonItem> = Vec::new();
    let mut any_fake_logprobs = false;
    let mut any_middle_ctx_dropped = false;
    let mut off_native_thinking_count = 0usize;
    let mut sus_native_thinking_count = 0usize;
    let mut sus_faked_think_tag_count = 0usize;
    let mut off_native_tool_count = 0usize;
    let mut sus_native_tool_count = 0usize;
    let mut sniffer_suppressed_count = 0usize;

    for (rec, sus) in records.iter().zip(suspect_traces.iter()) {
        let mut checked=sus.clone();
        crate::diagnostics::enforce_comparable(&rec.official_primary,&mut checked);
        let sus=&checked;
        let self_ceil=self_map.get(&rec.probe.dimension).copied().unwrap_or(0.0);
        let detail = compare_trace_pair(&rec.probe, &rec.official_primary, sus);
        let valid_pair=crate::evidence::pair_status(rec.probe.dimension,&rec.official_primary,sus)==crate::evidence::ScoringStatus::Scored && self_ceil>0.0;
        if detail.logprobs_fabricated {
            any_fake_logprobs = true;
        }
        if valid_pair && detail.middle_context_dropped {
            any_middle_ctx_dropped = true;
        }
        if valid_pair && detail.anomaly_tags.iter().any(|t| t == "VERBOSITY_SUPPRESSED") {
            sniffer_suppressed_count += 1;
        }

        if valid_pair && rec.probe.dimension == ProbeDimension::ThinkingChain {
            if rec.official_primary.has_native_thinking_block {
                off_native_thinking_count += 1;
            }
            if sus.has_native_thinking_block {
                sus_native_thinking_count += 1;
            }
            if sus.has_faked_think_tag {
                sus_faked_think_tag_count += 1;
            }
        }

        if valid_pair && matches!(rec.probe.rubric, ProbeRubric::NativeToolCall { .. }) {
            if !rec.official_primary.tool_calls.is_empty() {
                off_native_tool_count += 1;
            }
            if !sus.tool_calls.is_empty() {
                sus_native_tool_count += 1;
            }
        }

        let cal_01 = if self_ceil > 0.0 { (detail.raw_similarity / self_ceil).clamp(0.0, 1.0) } else { 0.0 };

        let preview: String = rec.probe.user_prompt.chars().take(96).collect();
        let mut item=ProbeComparisonItem {
            scoring_status:None,
            scoring_note:None,
            probe_id: rec.probe.probe_id.clone(),
            title: rec.probe.title.clone(),
            stage: rec.probe.stage,
            dimension: rec.probe.dimension,
            prompt_preview: preview,
            full_prompt: rec.probe.user_prompt.clone(),
            raw_similarity: detail.raw_similarity * 100.0,
            calibrated_similarity: cal_01 * 100.0,
            js_divergence: detail.js_divergence,
            cluster_label: "authentic_like".to_string(),
            anomaly_tags: detail.anomaly_tags,
            forensic_note: detail.forensic_note,
            official_trace: rec.official_primary.clone(),
            suspect_trace: sus.clone(),
        };
        crate::evidence::assign_status(&mut item,self_ceil);
        if !crate::evidence::is_scorable(&item) {item.calibrated_similarity=0.0;}
        probe_items.push(item);
    }

    // Channel Dilution ("号池掺水") GMM Bimodal Clustering
    let dilution = gmm::analyze_channel_dilution(&mut probe_items);

    let evidence_summary=crate::evidence::EvidenceSummary::from_items(&probe_items);
    let valid_items: Vec<_> = probe_items.iter().filter(|p| crate::evidence::is_scorable(p)).collect();
    let (mut dimension_scores, calibrated_total, raw_total, tokenizer_regression) = aggregate_scores(&valid_items, &self_map);
    if let (Some(d),Some(b))=(dimension_scores.iter_mut().find(|d| d.dimension==ProbeDimension::LogprobsDist),
        baseline.self_baselines.iter().find(|b| b.dimension==ProbeDimension::LogprobsDist)) {
        d.official_self_baseline=b.mean_self_sim*100.0;
        d.status_note=format!("官方有效锚点 {} 个，最低重复相似度 {}；{}。", b.sample_count,
            b.min_self_sim.map_or_else(||"未取得".into(),|v|format!("{:.1}%",v*100.0)),
            if b.usable_ceiling()==0.0 {"未通过重复性校准，D2 未评分"} else if !d.active {"已通过校准，待测对照证据不足"} else {"通过校准，按首 token 概率相似度计分"});
    }
    let (ci_95_low, ci_95_high) = confidence_interval(&valid_items, records, &self_map);

    // Evaluate Hard-Veto Red Lines
    let mut red_lines: Vec<RedLineAlert> = Vec::new();
    if valid_items.len() < probe_items.len() {
        red_lines.push(RedLineAlert {
            code: "PARTIAL_EVIDENCE".into(), severity: "warning".into(),
            title: "部分探针未获得有效证据".into(),
            evidence: format!("{}未评分样本不参与本次总分、置信区间或聚类。",evidence_summary.description()),
        });
    }
    let mut hard_species_veto = false;
    let mut wrapper_or_cap_veto = false;

    if let Some(reg) = &tokenizer_regression {
        if !reg.tokenizer_consistent && reg.r_squared >= 0.80 {
            // usage 属于上游自报计量，斜率差异不能单独证明分词器或模型身份。
            hard_species_veto = true;
            red_lines.push(RedLineAlert {
                code: "TOKENIZER_MISMATCH".to_string(),
                severity: "critical".to_string(),
                title: "底层 Tokenizer 分词斜率不匹配（一票否决）".to_string(),
                evidence: format!(
                    "基于 {} 组不同长度探针回归，待测端与官方端 input_tokens 斜率 β = {:.3} (R² = {:.3})，超出同源分词器容差阈值 (±0.085)，高度疑似跨模型家族偷梁换柱或篡改 Token 计量。",
                    reg.sample_pairs, reg.slope_beta, reg.r_squared
                ),
            });
        } else if reg.estimated_hidden_prompt_tokens >= 32.0 {
            wrapper_or_cap_veto = true;
            red_lines.push(RedLineAlert {
                code: "HIDDEN_SYSTEM_PROMPT".to_string(),
                severity: "warning".to_string(),
                title: "检出疑似网关级隐藏 System Prompt 注入".to_string(),
                evidence: format!(
                    "分词斜率正常 (β = {:.3})，但每条请求恒定多消耗约 +{:.0} input_tokens，表明中转层极可能前置拼接了隐藏系统提示词。",
                    reg.slope_beta, reg.estimated_hidden_prompt_tokens
                ),
            });
        }
    }

    if sniffer_suppressed_count >= 2 {
        wrapper_or_cap_veto = true;
        red_lines.push(RedLineAlert {
            code: "OUTPUT_LENGTH_SUPPRESSED".to_string(),
            severity: "warning".to_string(),
            title: "检出输出长度被异常压制（疑似省流提示词套壳）".to_string(),
            evidence: format!(
                "在 {} 条反套壳嗅探探针中，待测端无视明确句数/字数要求大幅缩减输出篇幅，疑似被注入省流降本指令。",
                sniffer_suppressed_count
            ),
        });
    }

    if any_fake_logprobs {
        red_lines.push(RedLineAlert {
            code: "FABRICATED_LOGPROBS".to_string(),
            severity: "warning".to_string(),
            title: "Logprobs 概率数据不合法".to_string(),
            evidence: "候选概率总和越界、存在重复候选或选中 token 的概率不一致，需核查上游与协议转换。".to_string(),
        });
    }

    if off_native_thinking_count >= 2 && sus_native_thinking_count == 0 {
        wrapper_or_cap_veto = true;
        let detail_msg = if sus_faked_think_tag_count > 0 {
            "官方返回协议原生 Thinking 块，而待测端仅在普通文本中拼接 `<think>` 标签（疑似非原生封装或旧版逆向转发）。"
        } else {
            "参考端返回原生思考内容，待测端未返回可见原生思考内容。可能涉及协议可见性、参数或模型能力差异，不能据此认定模型被替换。"
        };
        red_lines.push(RedLineAlert {
            code: "NATIVE_THINKING_MISSING".to_string(),
            severity: "critical".to_string(),
            title: "原生思考链（Thinking）能力缺失或降级".to_string(),
            evidence: detail_msg.to_string(),
        });
    }

    if off_native_tool_count >= 2 && sus_native_tool_count == 0 {
        wrapper_or_cap_veto = true;
        red_lines.push(RedLineAlert {
            code: "NATIVE_TOOL_MISSING".to_string(),
            severity: "critical".to_string(),
            title: "原生结构化 Tool Calling 能力失效".to_string(),
            evidence: "参考端输出原生函数调用，待测端未返回该结构，需排查接口能力与请求配置。".to_string(),
        });
    }

    if any_middle_ctx_dropped {
        wrapper_or_cap_veto = true;
        red_lines.push(RedLineAlert {
            code: "LONG_CONTEXT_TRUNCATED".to_string(),
            severity: "critical".to_string(),
            title: "长上下文深水区（45%~75%）暗桩丢失".to_string(),
            evidence: "参考端命中中段凭证，待测端缺失对应信息；上下文截断、检索能力或生成波动均可能造成差异。".to_string(),
        });
    }

    red_lines.extend(crate::diagnostics::failure_alerts(&probe_items));

    // Final Four-Tier Verdict Classification
    // 样本不足时保留轨迹供排错，但不把可用性故障解释成模型身份。
    const MIN_VALID_PROBES: usize = 8;
    const MIN_VALID_RATIO: f64 = 0.8;
    let valid_count = evidence_summary.scored;
    let enough_evidence = valid_count >= MIN_VALID_PROBES
        && valid_count as f64 / records.len().max(1) as f64 >= MIN_VALID_RATIO
        && dimension_scores.iter().filter(|d| d.active).count() >= 3
        && records.iter().filter(|r| r.probe.dimension != ProbeDimension::LogprobsDist)
            .all(|r| self_map.get(&r.probe.dimension).is_some_and(|mean| *mean > 0.0));
    let (verdict, verdict_summary) = if !enough_evidence {
        (VerdictLevel::Inconclusive, format!("实际可评分 {}/{} 条，未满足裁决所需的证据覆盖或自洽校准要求。至少需要 {} 条、{:.0}% 探针可评分并覆盖至少 3 个有效维度；请根据证据明细核查缺失原因。", valid_count, records.len(),MIN_VALID_PROBES,MIN_VALID_RATIO*100.0))
    } else if hard_species_veto || calibrated_total < 75.0 {
        (
            VerdictLevel::SpoofedOrReplaced,
            format!(
                "本次有效探针的校准行为相似度为 {:.1}%（95% CI [{:.1}%, {:.1}%]）{}，与参考基准显著不一致。该结果不能单独证明模型身份、量化精度或差异原因。",
                calibrated_total,
                ci_95_low,
                ci_95_high,
                if hard_species_veto { "且触发硬性一票否决红线" } else { "" }
            ),
        )
    } else if dilution.is_diluted_bimodal {
        (
            VerdictLevel::DilutedPool,
            format!(
                "综合校准行为相似度为 {:.1}%，样本呈双峰：高分簇约 {:.0}%（均值 {:.1}%），低分簇约 {:.0}%（均值 {:.1}%）。这是疑似混合行为线索，需要独立验证，不能直接等同于真实流量配比。",
                calibrated_total,
                dilution.estimated_authentic_ratio * 100.0,
                dilution.high_cluster_mean,
                dilution.estimated_diluted_ratio * 100.0,
                dilution.low_cluster_mean
            ),
        )
    } else if wrapper_or_cap_veto || calibrated_total < 92.5 {
        (
            VerdictLevel::QuantizedOrModified,
            format!(
                "校准行为相似度为 {:.1}%（95% CI [{:.1}%, {:.1}%]），存在{}一致性差异。需要进一步排查协议、采样参数、模型版本和网关配置，不能据此确定量化精度。",
                calibrated_total,
                ci_95_low,
                ci_95_high,
                if wrapper_or_cap_veto { "能力可见性或计量等" } else { "分布偏移等" }
            ),
        )
    } else {
        (
            VerdictLevel::Authentic,
            format!(
                "本次有效探针的校准行为相似度为 {:.1}%（95% CI [{:.1}%, {:.1}%]），未触发差异红线，与参考基准行为高度一致。这是限定探针范围的观测结果，不是模型身份或权重精度证明。",
                calibrated_total, ci_95_low, ci_95_high
            ),
        )
    };

    AuditReport {
        scoring_revision:crate::evidence::SCORING_REVISION,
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
        raw_similarity: raw_total,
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
