use crate::models::*;
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;
use std::collections::HashSet;

pub fn stylometric_similarity(a: &str, b: &str) -> f64 {
    let (a, b) = (a.trim(), b.trim());
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let va = style_vector(a);
    let vb = style_vector(b);
    let dot: f64 = va.iter().zip(vb).map(|(a, b)| a * b).sum();
    let norm = va.iter().map(|a| a * a).sum::<f64>().sqrt() * vb.iter().map(|b| b * b).sum::<f64>().sqrt();
    let cosine = if norm > 0.0 { dot / norm } else { 0.0 };
    let ca: Vec<_> = a.chars().filter(|c| !c.is_whitespace()).collect();
    let cb: Vec<_> = b.chars().filter(|c| !c.is_whitespace()).collect();
    let overlap = if ca.len() < 3 || cb.len() < 3 {
        if ca == cb {
            1.0
        } else {
            0.2
        }
    } else {
        let sa: HashSet<_> = ca.windows(3).collect();
        let sb: HashSet<_> = cb.windows(3).collect();
        sa.intersection(&sb).count() as f64 / sa.union(&sb).count().max(1) as f64
    };
    (0.68 * cosine + 0.32 * overlap.sqrt()).clamp(0.0, 1.0)
}

fn style_vector(s: &str) -> [f64; 14] {
    let chars = s.chars().count().max(1) as f64;
    let lines: Vec<_> = s.lines().map(str::trim_start).collect();
    let count = lines.len().max(1) as f64;
    let rate = |pattern: &[char], scale: f64| {
        (s.chars().filter(|c| pattern.contains(c)).count() as f64 * scale / chars).clamp(0.0, 1.5)
    };
    [
        (chars.ln() / 7.0).clamp(0.0, 1.5),
        (count / 12.0).clamp(0.0, 1.5),
        lines
            .iter()
            .filter(|l| l.starts_with("- ") || l.starts_with("* ") || l.starts_with("• "))
            .count() as f64
            / count,
        lines
            .iter()
            .filter(|l| {
                l.chars().next().is_some_and(|c| c.is_ascii_digit())
                    && (l.contains(". ") || l.contains(") ") || l.contains('、'))
            })
            .count() as f64
            / count,
        lines.iter().filter(|l| l.starts_with('#')).count() as f64 / count,
        (s.matches("**").count() as f64 * 10.0 / chars).clamp(0.0, 1.5),
        rate(&['`'], 10.0),
        rate(&[':', '：'], 20.0),
        rate(&[';', '；'], 30.0),
        rate(&[',', '，', '、'], 12.0),
        rate(&['.', '。'], 15.0),
        rate(&['(', ')', '（', '）'], 20.0),
        s.chars()
            .filter(|c| ('\u{4e00}'..='\u{9fff}').contains(c))
            .count() as f64
            / chars,
        (s.chars().filter(|c| c.is_ascii_digit()).count() as f64 * 15.0 / chars).clamp(0.0, 1.5),
    ]
}

pub fn verify_logprobs_authenticity(steps: &[TokenLogprobStep]) -> bool {
    for step in steps {
        if !step.logprob.is_finite() || step.logprob > 0.0 {
            return false;
        }
        let mut seen = HashSet::new();
        let mut sum = 0.0;
        for candidate in &step.top_candidates {
            if !candidate.logprob.is_finite() || candidate.logprob > 0.0 || !seen.insert(&candidate.token) {
                return false;
            }
            sum += candidate.logprob.exp();
            if candidate.token == step.token && (candidate.logprob - step.logprob).abs() > 0.02 {
                return false;
            }
        }
        if sum > 1.0001 {
            return false;
        }
    }
    // 合法的确定性分布也可能连续返回零或相同值，不能仅据此指控伪造。
    true
}

pub fn compute_tokenizer_regression(pairs: &[(u32, u32)]) -> Option<TokenizerRegressionStats> {
    const MIN_PAIRS: usize = 4;
    const SLOPE_TOLERANCE: f64 = 0.085;
    if pairs.len() < MIN_PAIRS {
        return None;
    }
    let n = pairs.len() as f64;
    let mx = pairs.iter().map(|p| p.0 as f64).sum::<f64>() / n;
    let my = pairs.iter().map(|p| p.1 as f64).sum::<f64>() / n;
    let (mut xx, mut xy, mut yy) = (0.0, 0.0, 0.0);
    for &(x, y) in pairs {
        let (x, y) = (x as f64 - mx, y as f64 - my);
        xx += x * x;
        xy += x * y;
        yy += y * y;
    }
    if xx < 25.0 || yy < 1e-6 {
        return None;
    }
    let slope_beta = xy / xx;
    let intercept_alpha = my - slope_beta * mx;
    let r_squared = (xy * xy / (xx * yy)).clamp(0.0, 1.0);
    let tokenizer_consistent = (slope_beta - 1.0).abs() <= SLOPE_TOLERANCE;
    Some(TokenizerRegressionStats {
        sample_pairs: pairs.len(),
        slope_beta,
        intercept_alpha,
        r_squared,
        estimated_hidden_prompt_tokens: if tokenizer_consistent && r_squared >= 0.8 {
            intercept_alpha.max(0.0)
        } else {
            0.0
        },
        tokenizer_consistent,
    })
}

pub fn compute_self_baselines(records: &[BaselineProbeRecord]) -> Vec<DimensionSelfBaseline> {
    ProbeDimension::all()
        .into_iter()
        .map(|dimension| {
            let values: Vec<_> = records
                .iter()
                .filter(|r| r.probe.dimension == dimension && r.probe.is_self_cal_anchor)
                .filter(|r| {
                    r.official_secondary.as_ref().is_some_and(|s| {
                        crate::evidence::pair_status(dimension, &r.official_primary, s)
                            == crate::evidence::ScoringStatus::Scored
                    })
                })
                .filter_map(|r| r.self_similarity)
                .filter(|v| v.is_finite() && (0.0..=1.0).contains(v))
                .collect();
            let mean = values.iter().sum::<f64>() / values.len().max(1) as f64;
            let variance =
                values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / values.len().max(1) as f64;
            DimensionSelfBaseline {
                dimension,
                mean_self_sim: mean,
                std_self_sim: variance.sqrt(),
                sample_count: values.len(),
                min_self_sim: values.into_iter().reduce(f64::min),
            }
        })
        .collect()
}

fn mean(group: &[&ProbeComparisonItem]) -> f64 {
    group.iter().map(|p| p.raw_similarity).sum::<f64>() / group.len().max(1) as f64
}

pub(super) fn dimensions(
    items: &[ProbeComparisonItem],
    plan: &[BaselineProbeRecord],
    anchors: &[DimensionSelfBaseline],
) -> Vec<DimensionScore> {
    ProbeDimension::all()
        .into_iter()
        .map(|dimension| {
            let planned: Vec<_> = plan.iter().filter(|r| r.probe.dimension == dimension).collect();
            let valid: Vec<_> = items
                .iter()
                .filter(|p| p.dimension == dimension && crate::evidence::is_scorable(p))
                .collect();
            let mut tasks: Vec<TaskScore> = Vec::new();
            for r in &planned {
                let name = super::answers::task(&r.probe);
                if let Some(task) = tasks.iter_mut().find(|t| t.name == name) {
                    task.planned += 1;
                    continue;
                }
                let group: Vec<_> = valid.iter().copied().filter(|p| p.task == name).collect();
                let correct = |side: fn(&ProbeComparisonItem) -> Option<bool>| {
                    let answers: Vec<_> = group.iter().filter_map(|p| side(p)).collect();
                    (!answers.is_empty()).then(|| answers.into_iter().filter(|ok| *ok).count())
                };
                tasks.push(TaskScore {
                    name: name.into(),
                    planned: 1,
                    scored: group.len(),
                    similarity: (!group.is_empty()).then(|| mean(&group)),
                    official_correct: correct(|p| p.official_correct),
                    suspect_correct: correct(|p| p.suspect_correct),
                });
            }
            let baseline = anchors.iter().find(|b| b.dimension == dimension);
            let active =
                crate::evidence::covered(valid.len(), planned.len()) && tasks.iter().all(|t| t.scored > 0);
            let raw = mean(&valid);
            let mut note = if planned.is_empty() {
                "未纳入计划".into()
            } else {
                format!(
                    "可评分 {}/{}，{}",
                    valid.len(),
                    planned.len(),
                    if active {
                        "覆盖达标"
                    } else {
                        "未达 80% 或缺少整类任务，暂停综合裁决"
                    }
                )
            };
            if let Some(b) = baseline.filter(|_| !planned.is_empty()) {
                note.push_str(&format!(
                    "。官方有效锚点 {} 个，均值 {:.1}%，最低 {}",
                    b.sample_count,
                    b.mean_self_sim * 100.0,
                    b.min_self_sim
                        .map_or_else(|| "未取得".into(), |v| format!("{:.1}%", v * 100.0))
                ));
                if dimension == ProbeDimension::LogprobsDist {
                    note.push_str(if b.calibration_ready() {
                        "，通过校准"
                    } else {
                        "，未通过重复性校准，D2 未评分"
                    });
                }
            }
            DimensionScore {
                dimension,
                code: dimension.code().into(),
                title: dimension.title().into(),
                active,
                weight_normalized: 0.0,
                raw_similarity: raw,
                calibrated_similarity: raw,
                official_self_baseline: baseline.map_or(0.0, |b| b.mean_self_sim * 100.0),
                probe_count: valid.len(),
                planned_count: planned.len(),
                tasks,
                status_note: note,
            }
        })
        .collect()
}

/// 维度等权、维度内按有效题目等权。重复采样只说明稳定性，禁止拿它作分母。
pub(super) fn aggregate(groups: &[Vec<f64>]) -> f64 {
    groups
        .iter()
        .map(|g| g.iter().sum::<f64>() / g.len() as f64)
        .sum::<f64>()
        / groups.len().max(1) as f64
}

pub(super) fn groups(items: &[ProbeComparisonItem]) -> Vec<Vec<f64>> {
    ProbeDimension::all()
        .into_iter()
        .map(|d| {
            items
                .iter()
                .filter(|p| p.dimension == d && crate::evidence::is_scorable(p))
                .map(|p| p.raw_similarity)
                .collect::<Vec<_>>()
        })
        .filter(|g| !g.is_empty())
        .collect()
}

/// 按原样本数在维度内重采样，区间只描述本组探针行为分的波动。
pub(super) fn confidence_interval(groups: &[Vec<f64>]) -> (f64, f64) {
    const RESAMPLES: usize = 1000;
    let mut rng = ChaCha8Rng::seed_from_u64(0x5245_414c_4d4f_444c);
    let mut scores = Vec::with_capacity(RESAMPLES);
    let mut sample = groups.to_vec();
    for _ in 0..RESAMPLES {
        for (values, source) in sample.iter_mut().zip(groups) {
            for v in values {
                *v = source[rng.gen_range(0..source.len())];
            }
        }
        scores.push(aggregate(&sample));
    }
    scores.sort_by(f64::total_cmp);
    (scores[RESAMPLES * 25 / 1000], scores[RESAMPLES * 975 / 1000 - 1])
}
