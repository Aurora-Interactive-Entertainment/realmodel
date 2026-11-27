pub mod gmm;

use std::collections::{HashMap, HashSet};

use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;

use crate::models::{
    AuditReport, AuditTier, BaselineProbeRecord, CanonicalProbeRequest, CanonicalTrace,
    DimensionScore, DimensionSelfBaseline, OfficialBaselineSummary, ProbeComparisonItem,
    ProbeDimension, ProbeRubric, ProtocolType, RedLineAlert, TokenLogprobStep,
    TokenizerRegressionStats, VerdictLevel,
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
    if let Some(err) = &suspect.error {
        return PairScoreDetail {
            raw_similarity: 0.0,
            js_divergence: None,
            logprobs_fabricated: false,
            anomaly_tags: vec!["REQUEST_ERROR".to_string()],
            forensic_note: format!("待测端请求失败：{}", err),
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
                (None, None) => 1.0,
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
                    "T=0 平局默认决策对比: 官方选 {:?}, 待测选 {:?}；结构相似度 {:.1}%",
                    off_pick,
                    sus_pick,
                    style_sim * 100.0
                ),
                middle_context_dropped: false,
            }
        }
        ProbeRubric::LogprobsBranching => {
            if !suspect.logprobs.is_empty() && !verify_logprobs_authenticity(&suspect.logprobs) {
                anomaly_tags.push("FAKE_LOGPROBS".to_string());
                return PairScoreDetail {
                    raw_similarity: 0.05,
                    js_divergence: Some(1.0),
                    logprobs_fabricated: true,
                    anomaly_tags,
                    forensic_note: "待测端返回的 Logprobs 违反概率公理或呈固定常数伪造特征！".to_string(),
                    middle_context_dropped: false,
                };
            }

            if !official.logprobs.is_empty() && !suspect.logprobs.is_empty() {
                let (jsd_norm, top_overlap) =
                    compute_logprobs_jsd_and_overlap(&official.logprobs, &suspect.logprobs);
                let dist_sim = (1.0 - jsd_norm.sqrt()).clamp(0.0, 1.0);
                let text_sim = stylometric_similarity(&official.text, &suspect.text);
                let sim = (0.55 * dist_sim + 0.25 * top_overlap + 0.20 * text_sim).clamp(0.0, 1.0);
                if jsd_norm > 0.22 {
                    anomaly_tags.push("HIGH_LOGPROBS_DRIFT".to_string());
                }
                PairScoreDetail {
                    raw_similarity: sim,
                    js_divergence: Some(jsd_norm),
                    logprobs_fabricated: false,
                    anomaly_tags,
                    forensic_note: format!(
                        "归一化 JS 散度 = {:.4}，Top-K 候选重合率 = {:.1}%",
                        jsd_norm,
                        top_overlap * 100.0
                    ),
                    middle_context_dropped: false,
                }
            } else {
                // Fallback when one or both protocols don't return logprobs
                let sim = stylometric_similarity(&official.text, &suspect.text);
                PairScoreDetail {
                    raw_similarity: sim,
                    js_divergence: None,
                    logprobs_fabricated: false,
                    anomaly_tags,
                    forensic_note: "至少一端未开放原生 Logprobs，自动回退至受限续写词法分布对比".to_string(),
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
                (false, false) => token_jaccard(&official.text, &suspect.text).max(0.85),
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
            if let Some(obj) = st.arguments_json.as_ref().and_then(|v| v.as_object()) {
                for rk in required_keys {
                    if obj.contains_key(rk) {
                        key_hits += 1;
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
                anomaly_tags.push("INVALID_TOOL_JSON".to_string());
            }

            let key_score = key_hits as f64 / (required_keys.len().max(1) as f64);
            let val_score = val_hits as f64 / (expected_key_values.len().max(1) as f64);
            let sim = (0.30 * name_score + 0.30 * key_score + 0.40 * val_score).clamp(0.0, 1.0);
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

/// Extracts a 14-dimensional surface/stylometric feature vector + character 3-gram Jaccard.
pub fn stylometric_similarity(a: &str, b: &str) -> f64 {
    let a_trim = a.trim();
    let b_trim = b.trim();
    if a_trim.is_empty() && b_trim.is_empty() {
        return 1.0;
    }
    if a_trim.is_empty() || b_trim.is_empty() {
        return 0.0;
    }

    let va = extract_style_vector(a_trim);
    let vb = extract_style_vector(b_trim);
    let cos = cosine_sim(&va, &vb);
    let tri = char_trigram_jaccard(a_trim, b_trim);

    // Map cosine gently and blend with surface trigram overlap
    (0.68 * cos + 0.32 * tri.sqrt()).clamp(0.0, 1.0)
}

fn extract_style_vector(s: &str) -> [f64; 14] {
    let total_chars = s.chars().count().max(1) as f64;
    let lines: Vec<&str> = s.lines().collect();
    let line_count = lines.len().max(1) as f64;

    let bullet_lines = lines
        .iter()
        .filter(|l| {
            let t = l.trim_start();
            t.starts_with("- ") || t.starts_with("* ") || t.starts_with("• ")
        })
        .count() as f64;
    let numbered_lines = lines
        .iter()
        .filter(|l| {
            let t = l.trim_start();
            t.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false)
                && (t.contains(". ") || t.contains(") ") || t.contains("、"))
        })
        .count() as f64;
    let header_lines = lines
        .iter()
        .filter(|l| l.trim_start().starts_with('#'))
        .count() as f64;

    let bold_marks = s.matches("**").count() as f64;
    let code_ticks = s.matches('`').count() as f64;
    let colons = s.chars().filter(|&c| c == ':' || c == '：').count() as f64;
    let semicolons = s.chars().filter(|&c| c == ';' || c == '；').count() as f64;
    let commas = s.chars().filter(|&c| c == ',' || c == '，' || c == '、').count() as f64;
    let periods = s.chars().filter(|&c| c == '.' || c == '。').count() as f64;
    let parens = s
        .chars()
        .filter(|&c| matches!(c, '(' | ')' | '（' | '）'))
        .count() as f64;
    let cjk_chars = s
        .chars()
        .filter(|&c| ('\u{4e00}'..='\u{9fff}').contains(&c))
        .count() as f64;
    let digits = s.chars().filter(|c| c.is_ascii_digit()).count() as f64;

    [
        (total_chars.ln() / 7.0).clamp(0.0, 1.5),
        (line_count / 12.0).clamp(0.0, 1.5),
        bullet_lines / line_count,
        numbered_lines / line_count,
        header_lines / line_count,
        (bold_marks * 10.0 / total_chars).clamp(0.0, 1.5),
        (code_ticks * 10.0 / total_chars).clamp(0.0, 1.5),
        (colons * 20.0 / total_chars).clamp(0.0, 1.5),
        (semicolons * 30.0 / total_chars).clamp(0.0, 1.5),
        (commas * 12.0 / total_chars).clamp(0.0, 1.5),
        (periods * 15.0 / total_chars).clamp(0.0, 1.5),
        (parens * 20.0 / total_chars).clamp(0.0, 1.5),
        cjk_chars / total_chars,
        (digits * 15.0 / total_chars).clamp(0.0, 1.5),
    ]
}

fn cosine_sim(a: &[f64], b: &[f64]) -> f64 {
    let mut dot = 0.0;
    let mut na = 0.0;
    let mut nb = 0.0;
    for (x, y) in a.iter().zip(b.iter()) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na <= 1e-12 || nb <= 1e-12 {
        return 0.0;
    }
    (dot / (na.sqrt() * nb.sqrt())).clamp(0.0, 1.0)
}

fn char_trigram_jaccard(a: &str, b: &str) -> f64 {
    let ca: Vec<char> = a.chars().filter(|c| !c.is_whitespace()).collect();
    let cb: Vec<char> = b.chars().filter(|c| !c.is_whitespace()).collect();
    if ca.len() < 3 || cb.len() < 3 {
        return if ca == cb { 1.0 } else { 0.2 };
    }
    let set_a: HashSet<(char, char, char)> = ca.windows(3).map(|w| (w[0], w[1], w[2])).collect();
    let set_b: HashSet<(char, char, char)> = cb.windows(3).map(|w| (w[0], w[1], w[2])).collect();
    let inter = set_a.intersection(&set_b).count() as f64;
    let union = set_a.union(&set_b).count().max(1) as f64;
    inter / union
}

fn token_jaccard(a: &str, b: &str) -> f64 {
    let sa: HashSet<&str> = a.split_whitespace().collect();
    let sb: HashSet<&str> = b.split_whitespace().collect();
    if sa.is_empty() && sb.is_empty() {
        return 1.0;
    }
    let inter = sa.intersection(&sb).count() as f64;
    let union = sa.union(&sb).count().max(1) as f64;
    inter / union
}

/// Validates that returned logprobs satisfy probability axioms and aren't fabricated dummy values.
pub fn verify_logprobs_authenticity(steps: &[TokenLogprobStep]) -> bool {
    if steps.is_empty() {
        return true;
    }
    let mut chosen_lps = Vec::new();
    for step in steps {
        if !step.logprob.is_finite() || step.logprob > 0.005 {
            return false;
        }
        chosen_lps.push(step.logprob);
        if !step.top_candidates.is_empty() {
            let mut prob_sum = 0.0;
            let mut max_lp = f64::NEG_INFINITY;
            for c in &step.top_candidates {
                if !c.logprob.is_finite() || c.logprob > 0.005 {
                    return false;
                }
                prob_sum += c.logprob.exp();
                if c.logprob > max_lp {
                    max_lp = c.logprob;
                }
            }
            if prob_sum > 1.04 {
                return false;
            }
            if step.logprob > max_lp + 0.02 {
                return false;
            }
        }
    }

    // Degenerate constant logprob fabrication check (e.g. relay returning -0.01 on every single token)
    if chosen_lps.len() >= 10 {
        let first = chosen_lps[0];
        let all_identical = chosen_lps.iter().all(|&v| (v - first).abs() < 1e-9);
        if all_identical && first != 0.0 {
            return false;
        }
        // Also if >= 12 tokens have literally 0.0000000 logprob on an open branching prompt
        let all_zero = chosen_lps.iter().all(|&v| v.abs() < 1e-12);
        if all_zero && chosen_lps.len() >= 12 {
            return false;
        }
    }

    true
}

/// Computes normalized Jensen-Shannon Divergence in [0, 1] and Top-K candidate Jaccard overlap.
pub fn compute_logprobs_jsd_and_overlap(
    off_steps: &[TokenLogprobStep],
    sus_steps: &[TokenLogprobStep],
) -> (f64, f64) {
    let min_len = off_steps.len().min(sus_steps.len()).min(24);
    if min_len == 0 {
        return (1.0, 0.0);
    }

    let mut jsd_sum = 0.0;
    let mut overlap_sum = 0.0;
    let mut valid_steps = 0usize;

    for idx in 0..min_len {
        let o = &off_steps[idx];
        let s = &sus_steps[idx];

        let mut map_o: HashMap<&str, f64> = HashMap::new();
        let mut map_s: HashMap<&str, f64> = HashMap::new();

        if o.top_candidates.is_empty() {
            map_o.insert(o.token.as_str(), o.logprob.exp().clamp(1e-6, 1.0));
        } else {
            for c in &o.top_candidates {
                map_o.insert(c.token.as_str(), c.logprob.exp().clamp(1e-9, 1.0));
            }
        }

        if s.top_candidates.is_empty() {
            map_s.insert(s.token.as_str(), s.logprob.exp().clamp(1e-6, 1.0));
        } else {
            for c in &s.top_candidates {
                map_s.insert(c.token.as_str(), c.logprob.exp().clamp(1e-9, 1.0));
            }
        }

        let keys_o: HashSet<&str> = map_o.keys().copied().collect();
        let keys_s: HashSet<&str> = map_s.keys().copied().collect();
        let union_keys: Vec<&str> = keys_o.union(&keys_s).copied().collect();
        if union_keys.is_empty() {
            continue;
        }
        overlap_sum += keys_o.intersection(&keys_s).count() as f64 / union_keys.len() as f64;

        // Add residual tail mass bucket "__OTHER__" and normalize to proper probability simplex
        let sum_o: f64 = map_o.values().sum::<f64>();
        let sum_s: f64 = map_s.values().sum::<f64>();
        let rem_o = (1.0 - sum_o).max(1e-6);
        let rem_s = (1.0 - sum_s).max(1e-6);
        let norm_o = sum_o + rem_o;
        let norm_s = sum_s + rem_s;

        let mut kl_om = 0.0;
        let mut kl_sm = 0.0;
        for k in &union_keys {
            let po = map_o.get(k).copied().unwrap_or(1e-7) / norm_o;
            let ps = map_s.get(k).copied().unwrap_or(1e-7) / norm_s;
            let m = 0.5 * (po + ps);
            kl_om += po * (po / m).ln();
            kl_sm += ps * (ps / m).ln();
        }
        let po_rem = rem_o / norm_o;
        let ps_rem = rem_s / norm_s;
        let m_rem = 0.5 * (po_rem + ps_rem);
        kl_om += po_rem * (po_rem / m_rem).ln();
        kl_sm += ps_rem * (ps_rem / m_rem).ln();

        let jsd = 0.5 * (kl_om + kl_sm);
        let jsd_norm = (jsd / std::f64::consts::LN_2).clamp(0.0, 1.0);
        jsd_sum += jsd_norm;
        valid_steps += 1;

        // Once the generated tokens diverge, subsequent conditional distributions naturally drift;
        // stop prefix-aligned JSD after first hard token mismatch beyond step 3
        if o.token.trim() != s.token.trim() && idx >= 2 {
            break;
        }
    }

    if valid_steps == 0 {
        return (1.0, 0.0);
    }
    (
        jsd_sum / valid_steps as f64,
        overlap_sum / valid_steps as f64,
    )
}

/// Computes OLS Linear Regression y = beta * x + alpha on (official_input_tokens, suspect_input_tokens).
/// Separates Tokenizer Mismatch (beta != 1.0) from Hidden System Prompt Injection (alpha >> 0, beta ~= 1.0).
pub fn compute_tokenizer_regression(
    pairs: &[(u32, u32)],
) -> Option<TokenizerRegressionStats> {
    if pairs.len() < 4 {
        return None;
    }
    let n = pairs.len() as f64;
    let mean_x = pairs.iter().map(|(x, _)| *x as f64).sum::<f64>() / n;
    let mean_y = pairs.iter().map(|(_, y)| *y as f64).sum::<f64>() / n;

    let mut sxx = 0.0;
    let mut sxy = 0.0;
    let mut syy = 0.0;
    for &(x, y) in pairs {
        let dx = x as f64 - mean_x;
        let dy = y as f64 - mean_y;
        sxx += dx * dx;
        sxy += dx * dy;
        syy += dy * dy;
    }

    if sxx < 25.0 {
        return None;
    }

    let slope_beta = sxy / sxx;
    let intercept_alpha = mean_y - slope_beta * mean_x;
    let r_squared = if syy > 1e-6 {
        ((sxy * sxy) / (sxx * syy)).clamp(0.0, 1.0)
    } else {
        1.0
    };

    let tokenizer_consistent = (slope_beta - 1.0).abs() <= 0.085;
    let estimated_hidden_prompt_tokens = if tokenizer_consistent && intercept_alpha > 0.0 {
        intercept_alpha
    } else {
        0.0
    };

    Some(TokenizerRegressionStats {
        sample_pairs: pairs.len(),
        slope_beta,
        intercept_alpha,
        r_squared,
        estimated_hidden_prompt_tokens,
        tokenizer_consistent,
    })
}

pub fn compute_self_baselines(records: &[BaselineProbeRecord]) -> Vec<DimensionSelfBaseline> {
    let mut out = Vec::new();
    for dim in ProbeDimension::all() {
        let vals: Vec<f64> = records
            .iter()
            .filter(|r| r.probe.dimension == dim)
            .filter_map(|r| r.self_similarity)
            .collect();

        if vals.is_empty() {
            // Sensible conservative default self-consistency ceiling when no double-run anchor exists
            let default_self = match dim {
                ProbeDimension::LexicalStyle => 0.89,
                ProbeDimension::LogprobsDist => 0.94,
                ProbeDimension::TokenizerWrapper => 0.96,
                ProbeDimension::ThinkingChain => 0.90,
                ProbeDimension::CapabilityTool => 0.95,
                ProbeDimension::LongContextVision => 0.96,
            };
            out.push(DimensionSelfBaseline {
                dimension: dim,
                mean_self_sim: default_self,
                std_self_sim: 0.03,
                sample_count: 0,
            });
        } else {
            let mean = (vals.iter().sum::<f64>() / vals.len() as f64).clamp(0.74, 1.0);
            let var = vals.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / vals.len() as f64;
            out.push(DimensionSelfBaseline {
                dimension: dim,
                mean_self_sim: mean,
                std_self_sim: var.sqrt(),
                sample_count: vals.len(),
            });
        }
    }
    out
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
        .map(|b| (b.dimension, b.mean_self_sim.clamp(0.74, 1.0)))
        .collect();

    let mut probe_items: Vec<ProbeComparisonItem> = Vec::new();
    let mut usage_pairs: Vec<(u32, u32)> = Vec::new();
    let mut any_fake_logprobs = false;
    let mut any_middle_ctx_dropped = false;
    let mut off_native_thinking_count = 0usize;
    let mut sus_native_thinking_count = 0usize;
    let mut sus_faked_think_tag_count = 0usize;
    let mut off_native_tool_count = 0usize;
    let mut sus_native_tool_count = 0usize;
    let mut sniffer_suppressed_count = 0usize;

    for (rec, sus) in records.iter().zip(suspect_traces.iter()) {
        let detail = compare_trace_pair(&rec.probe, &rec.official_primary, sus);
        if detail.logprobs_fabricated {
            any_fake_logprobs = true;
        }
        if detail.middle_context_dropped {
            any_middle_ctx_dropped = true;
        }
        if detail.anomaly_tags.iter().any(|t| t == "VERBOSITY_SUPPRESSED") {
            sniffer_suppressed_count += 1;
        }

        if rec.probe.dimension == ProbeDimension::ThinkingChain {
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

        if matches!(rec.probe.rubric, ProbeRubric::NativeToolCall { .. }) {
            if !rec.official_primary.tool_calls.is_empty() {
                off_native_tool_count += 1;
            }
            if !sus.tool_calls.is_empty() {
                sus_native_tool_count += 1;
            }
        }

        if let (Some(oi), Some(si)) = (
            rec.official_primary.usage.input_tokens,
            sus.usage.input_tokens,
        ) {
            if oi > 0 && si > 0 {
                usage_pairs.push((oi, si));
            }
        }

        let self_ceil = self_map
            .get(&rec.probe.dimension)
            .copied()
            .unwrap_or(0.92);
        let cal_01 = (detail.raw_similarity / self_ceil).clamp(0.0, 1.0);

        let preview: String = rec.probe.user_prompt.chars().take(96).collect();
        probe_items.push(ProbeComparisonItem {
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
        });
    }

    // Channel Dilution ("号池掺水") GMM Bimodal Clustering
    let dilution = gmm::analyze_channel_dilution(&mut probe_items);

    // Tokenizer & Wrapper OLS Regression
    let tokenizer_regression = compute_tokenizer_regression(&usage_pairs);

    // Determine active dimensions & aggregate dimension scores
    let both_have_logprobs = probe_items
        .iter()
        .any(|it| it.dimension == ProbeDimension::LogprobsDist && it.js_divergence.is_some());

    let mut dim_scores_temp: Vec<(ProbeDimension, bool, f64, f64, f64, usize, String)> = Vec::new();
    for dim in ProbeDimension::all() {
        let items_d: Vec<&ProbeComparisonItem> =
            probe_items.iter().filter(|it| it.dimension == dim).collect();

        if items_d.is_empty() {
            dim_scores_temp.push((
                dim,
                false,
                0.0,
                self_map.get(&dim).copied().unwrap_or(0.92) * 100.0,
                0.0,
                0,
                "当前测试档位未启用该维度探针（或因前序实锤熔断跳过）".to_string(),
            ));
            continue;
        }

        if dim == ProbeDimension::LogprobsDist && !both_have_logprobs {
            // Still show reference lexical continuation score, but weight Logprobs dimension lightly
            let raw_avg =
                items_d.iter().map(|i| i.raw_similarity).sum::<f64>() / items_d.len() as f64;
            let cal_avg =
                items_d.iter().map(|i| i.calibrated_similarity).sum::<f64>() / items_d.len() as f64;
            dim_scores_temp.push((
                dim,
                false,
                raw_avg,
                self_map.get(&dim).copied().unwrap_or(0.94) * 100.0,
                cal_avg,
                items_d.len(),
                "接口未开放原生 Logprobs（如 Claude/推理模型），不计入概率散度权重".to_string(),
            ));
            continue;
        }

        let raw_avg = items_d.iter().map(|i| i.raw_similarity).sum::<f64>() / items_d.len() as f64;
        let self_base = self_map.get(&dim).copied().unwrap_or(0.92) * 100.0;
        let cal_avg = (raw_avg / self_base * 100.0).clamp(0.0, 100.0);

        let status_note = if cal_avg >= 93.0 {
            "与官方自洽波动区间高度吻合".to_string()
        } else if cal_avg >= 80.0 {
            "存在轻度偏移（可能为量化精度损耗、跨协议转换或号池波动）".to_string()
        } else {
            "显著背离官方基准特征".to_string()
        };

        dim_scores_temp.push((
            dim,
            true,
            raw_avg,
            self_base,
            cal_avg,
            items_d.len(),
            status_note,
        ));
    }

    let active_weight_sum: f64 = dim_scores_temp
        .iter()
        .filter(|(_, active, ..)| *active)
        .map(|(dim, ..)| dim.default_weight())
        .sum::<f64>()
        .max(1e-6);

    let mut dimension_scores: Vec<DimensionScore> = Vec::new();
    let mut calibrated_total = 0.0;
    let mut raw_total = 0.0;

    for (dim, active, raw_avg, self_base, mut cal_avg, cnt, mut note) in dim_scores_temp {
        // Apply OLS tokenizer regression penalty directly into D3 if slope diverges!
        if dim == ProbeDimension::TokenizerWrapper {
            if let Some(reg) = &tokenizer_regression {
                if !reg.tokenizer_consistent {
                    let slope_err = (reg.slope_beta - 1.0).abs();
                    let penalty_factor = (1.0 - slope_err * 2.5).clamp(0.15, 0.70);
                    cal_avg *= penalty_factor;
                    note = format!(
                        "计费分词回归斜率 β={:.3} 显著偏离 1.000，底层分词器不匹配！",
                        reg.slope_beta
                    );
                } else if reg.estimated_hidden_prompt_tokens >= 32.0 {
                    cal_avg = (cal_avg - 12.0).max(0.0);
                    note = format!(
                        "分词斜率一致 (β={:.3})，但检出固定正截距 α=+{:.0} Tokens（疑似前置提示词注入）",
                        reg.slope_beta, reg.intercept_alpha
                    );
                }
            }
        }

        let w_norm = if active {
            dim.default_weight() / active_weight_sum
        } else {
            0.0
        };
        calibrated_total += w_norm * cal_avg;
        raw_total += w_norm * raw_avg;

        dimension_scores.push(DimensionScore {
            dimension: dim,
            code: dim.code().to_string(),
            title: dim.title().to_string(),
            active,
            weight_normalized: w_norm,
            raw_similarity: raw_avg,
            official_self_baseline: self_base,
            calibrated_similarity: cal_avg,
            probe_count: cnt,
            status_note: note,
        });
    }

    // Bootstrap 95% Confidence Interval (B = 1000 deterministic resamples)
    let (ci_95_low, ci_95_high) = bootstrap_confidence_interval(&probe_items, calibrated_total);

    // Evaluate Hard-Veto Red Lines
    let mut red_lines: Vec<RedLineAlert> = Vec::new();
    let mut hard_species_veto = false;
    let mut wrapper_or_cap_veto = false;

    if let Some(reg) = &tokenizer_regression {
        if !reg.tokenizer_consistent && reg.r_squared >= 0.80 {
            // Note: across different protocols (e.g. Anthropic Messages vs OpenAI Chat), chat template wrapper overhead affects intercept alpha, NOT slope beta!
            // Slope beta != 1.0 means the underlying BPE vocabulary itself is a different model family!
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
        hard_species_veto = true;
        red_lines.push(RedLineAlert {
            code: "FABRICATED_LOGPROBS".to_string(),
            severity: "critical".to_string(),
            title: "检出伪造 Logprobs 概率报文（一票否决）".to_string(),
            evidence: "待测接口返回的候选对数概率和越界或呈固定常数序列，属网关层伪造返回。".to_string(),
        });
    }

    if off_native_thinking_count >= 2 && sus_native_thinking_count == 0 {
        wrapper_or_cap_veto = true;
        let detail_msg = if sus_faked_think_tag_count > 0 {
            "官方返回协议原生 Thinking 块，而待测端仅在普通文本中拼接 `<think>` 标签（疑似非原生封装或旧版逆向转发）。"
        } else {
            "官方稳定返回原生 Thinking 思考链，而待测端完全缺失思考输出（疑似将推理模型偷换为普通非思考模型或阉割全部思考预算）。"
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
            evidence: "官方正常输出结构化函数调用 AST，待测端无法触发原生 tool_calls（常见于网页端逆向转 API 假渠道）。".to_string(),
        });
    }

    if any_middle_ctx_dropped {
        wrapper_or_cap_veto = true;
        red_lines.push(RedLineAlert {
            code: "LONG_CONTEXT_TRUNCATED".to_string(),
            severity: "critical".to_string(),
            title: "长上下文深水区（45%~75%）暗桩丢失".to_string(),
            evidence: "官方完整召回全段 4 处深水区凭证，待测端丢失中段信息（疑似网关暗中截断上下文或中间摘要压缩省钱）。".to_string(),
        });
    }

    let failed_requests = probe_items
        .iter()
        .filter(|p| p.suspect_trace.error.is_some())
        .count();
    if failed_requests * 3 > probe_items.len().max(1) {
        red_lines.push(RedLineAlert {
            code: "HIGH_ERROR_RATE".to_string(),
            severity: "critical".to_string(),
            title: "待测渠道请求失败率过高".to_string(),
            evidence: format!(
                "共 {}/{} 条探测请求发生 HTTP/流中断错误，大幅拉低有效同源分。",
                failed_requests,
                probe_items.len()
            ),
        });
    }

    // Final Four-Tier Verdict Classification
    let (verdict, verdict_summary) = if hard_species_veto || calibrated_total < 75.0 {
        (
            VerdictLevel::SpoofedOrReplaced,
            format!(
                "经官方自洽基线校准，待测模型综合同源相似度仅为 {:.1}%（95% CI [{:.1}%, {:.1}%]）{}，多项底层指纹与官方原版存在物种级差异，判定为非官方原版模型（疑似低阶替换或逆向伪装）。",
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
                "综合校准相似度为 {:.1}%，但单请求聚类检出显著双峰分化：约 {:.0}% 流量与官方满血模型吻合（均值 {:.1}%），约 {:.0}% 流量混入低质/异构渠道（均值 {:.1}%），判定为负载均衡“号池掺水”。",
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
                "综合校准相似度为 {:.1}%（95% CI [{:.1}%, {:.1}%]），底层分词与核心语言习惯指向同家族模型，但存在{}一致性损耗，判定为“同源有损”（疑似低比特量化缩水、推理模板差异或网关套壳限制）。",
                calibrated_total,
                ci_95_low,
                ci_95_high,
                if wrapper_or_cap_veto { "能力阉割/前置提示词注入等" } else { "轻微分布偏移与" }
            ),
        )
    } else {
        (
            VerdictLevel::Authentic,
            format!(
                "综合校准同源相似度高达 {:.1}%（95% CI [{:.1}%, {:.1}%]），未触发任何红线否决且呈健康单峰分布，各项词法微习惯、推理能力与分词特征均落在官方原版模型固有波动区间内，判定为“同源满血”。",
                calibrated_total, ci_95_low, ci_95_high
            ),
        )
    };

    AuditReport {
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

fn bootstrap_confidence_interval(
    items: &[ProbeComparisonItem],
    point_estimate: f64,
) -> (f64, f64) {
    if items.len() < 3 {
        return (
            (point_estimate - 5.0).max(0.0),
            (point_estimate + 5.0).min(100.0),
        );
    }
    let mut rng = ChaCha8Rng::seed_from_u64(0x5245_414c_4d4f_444c);
    let n = items.len();
    let mut boot_means = Vec::with_capacity(1000);

    for _ in 0..1000 {
        let mut sum = 0.0;
        let mut w_sum = 0.0;
        for _ in 0..n {
            let idx = rng.gen_range(0..n);
            let w = items[idx].dimension.default_weight();
            sum += items[idx].calibrated_similarity * w;
            w_sum += w;
        }
        boot_means.push(if w_sum > 0.0 { sum / w_sum } else { point_estimate });
    }

    boot_means.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let raw_low = boot_means[25];
    let raw_high = boot_means[974];

    // Shift centered around weighted dimension point estimate
    let boot_med = boot_means[500];
    let low = (point_estimate - (boot_med - raw_low).max(0.4)).clamp(0.0, point_estimate);
    let high = (point_estimate + (raw_high - boot_med).max(0.4)).clamp(point_estimate, 100.0);
    (low, high)
}
