use std::collections::{HashMap, HashSet};
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;
use crate::models::*;

pub fn stylometric_similarity(a: &str, b: &str) -> f64 {
    let (a, b) = (a.trim(), b.trim());
    if a.is_empty() || b.is_empty() { return 0.0; }
    let va = style_vector(a);
    let vb = style_vector(b);
    let dot: f64 = va.iter().zip(vb).map(|(a, b)| a * b).sum();
    let norm = va.iter().map(|a| a * a).sum::<f64>().sqrt()
        * vb.iter().map(|b| b * b).sum::<f64>().sqrt();
    let cosine = if norm > 0.0 { dot / norm } else { 0.0 };
    let ca: Vec<_> = a.chars().filter(|c| !c.is_whitespace()).collect();
    let cb: Vec<_> = b.chars().filter(|c| !c.is_whitespace()).collect();
    let overlap = if ca.len() < 3 || cb.len() < 3 {
        if ca == cb { 1.0 } else { 0.2 }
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
    let rate = |pattern: &[char], scale: f64| (s.chars().filter(|c| pattern.contains(c)).count() as f64 * scale / chars).clamp(0.0, 1.5);
    [
        (chars.ln() / 7.0).clamp(0.0, 1.5), (count / 12.0).clamp(0.0, 1.5),
        lines.iter().filter(|l| l.starts_with("- ") || l.starts_with("* ") || l.starts_with("• ")).count() as f64 / count,
        lines.iter().filter(|l| l.chars().next().is_some_and(|c| c.is_ascii_digit()) && (l.contains(". ") || l.contains(") ") || l.contains('、'))).count() as f64 / count,
        lines.iter().filter(|l| l.starts_with('#')).count() as f64 / count,
        (s.matches("**").count() as f64 * 10.0 / chars).clamp(0.0, 1.5),
        rate(&['`'], 10.0), rate(&[':', '：'], 20.0), rate(&[';', '；'], 30.0),
        rate(&[',', '，', '、'], 12.0), rate(&['.', '。'], 15.0), rate(&['(', ')', '（', '）'], 20.0),
        s.chars().filter(|c| ('\u{4e00}'..='\u{9fff}').contains(c)).count() as f64 / chars,
        (s.chars().filter(|c| c.is_ascii_digit()).count() as f64 * 15.0 / chars).clamp(0.0, 1.5),
    ]
}

pub(super) fn token_jaccard(a: &str, b: &str) -> f64 {
    let sa: HashSet<_> = a.split_whitespace().collect();
    let sb: HashSet<_> = b.split_whitespace().collect();
    sa.intersection(&sb).count() as f64 / sa.union(&sb).count().max(1) as f64
}

pub fn verify_logprobs_authenticity(steps: &[TokenLogprobStep]) -> bool {
    for step in steps {
        if !step.logprob.is_finite() || step.logprob > 0.0 { return false; }
        let mut seen = HashSet::new();
        let mut sum = 0.0;
        for candidate in &step.top_candidates {
            if !candidate.logprob.is_finite() || candidate.logprob > 0.0 || !seen.insert(&candidate.token) { return false; }
            sum += candidate.logprob.exp();
            if candidate.token == step.token && (candidate.logprob - step.logprob).abs() > 0.02 { return false; }
        }
        if sum > 1.0001 { return false; }
    }
    // 合法的确定性分布也可能连续返回零或相同值，不能仅据此指控伪造。
    true
}

pub fn compute_logprobs_jsd_and_overlap(off: &[TokenLogprobStep], sus: &[TokenLogprobStep]) -> (f64, f64) {
    const MAX_PREFIX_STEPS: usize = 24;
    let mut total = (0.0, 0.0, 0usize);
    for (o, s) in off.iter().zip(sus).take(MAX_PREFIX_STEPS) {
        let distribution = |step: &TokenLogprobStep| -> HashMap<String, f64> {
            if step.top_candidates.is_empty() { HashMap::from([(step.token.clone(), step.logprob.exp())]) }
            else { step.top_candidates.iter().map(|c| (c.token.clone(), c.logprob.exp())).collect() }
        };
        let (po, ps) = (distribution(o), distribution(s));
        let keys: HashSet<_> = po.keys().chain(ps.keys()).collect();
        let overlap = po.keys().filter(|k| ps.contains_key(*k)).count() as f64 / keys.len().max(1) as f64;
        let term = |p: f64, q: f64| {
            let m = (p + q) / 2.0;
            if m == 0.0 { 0.0 } else {
                (if p > 0.0 { p * (p / m).ln() } else { 0.0 }) / 2.0
                    + (if q > 0.0 { q * (q / m).ln() } else { 0.0 }) / 2.0
            }
        };
        let mut divergence = keys.iter().map(|k| term(*po.get(*k).unwrap_or(&0.0), *ps.get(*k).unwrap_or(&0.0))).sum::<f64>();
        divergence += term((1.0 - po.values().sum::<f64>()).max(0.0), (1.0 - ps.values().sum::<f64>()).max(0.0));
        total.0 += (divergence / std::f64::consts::LN_2).clamp(0.0, 1.0);
        total.1 += overlap;
        total.2 += 1;
        // 首个生成 token 不同之后，条件前缀已不同，不能再比较后续分布。
        if o.token != s.token { break; }
    }
    if total.2 == 0 { (1.0, 0.0) } else { (total.0 / total.2 as f64, total.1 / total.2 as f64) }
}

pub fn compute_tokenizer_regression(pairs: &[(u32, u32)]) -> Option<TokenizerRegressionStats> {
    const MIN_PAIRS: usize = 4;
    const SLOPE_TOLERANCE: f64 = 0.085;
    if pairs.len() < MIN_PAIRS { return None; }
    let n = pairs.len() as f64;
    let mx = pairs.iter().map(|p| p.0 as f64).sum::<f64>() / n;
    let my = pairs.iter().map(|p| p.1 as f64).sum::<f64>() / n;
    let (mut xx, mut xy, mut yy) = (0.0, 0.0, 0.0);
    for &(x, y) in pairs { let (x, y) = (x as f64 - mx, y as f64 - my); xx += x*x; xy += x*y; yy += y*y; }
    if xx < 25.0 || yy < 1e-6 { return None; }
    let slope_beta = xy / xx;
    let intercept_alpha = my - slope_beta * mx;
    let r_squared = (xy * xy / (xx * yy)).clamp(0.0, 1.0);
    let tokenizer_consistent = (slope_beta - 1.0).abs() <= SLOPE_TOLERANCE;
    Some(TokenizerRegressionStats { sample_pairs: pairs.len(), slope_beta, intercept_alpha, r_squared,
        estimated_hidden_prompt_tokens: if tokenizer_consistent && r_squared >= 0.8 { intercept_alpha.max(0.0) } else { 0.0 },
        tokenizer_consistent })
}

pub fn compute_self_baselines(records: &[BaselineProbeRecord]) -> Vec<DimensionSelfBaseline> {
    ProbeDimension::all().into_iter().map(|dimension| {
        let values: Vec<_> = records.iter().filter(|r| r.probe.dimension == dimension)
            .filter(|r|r.official_secondary.as_ref().is_some_and(|s|crate::evidence::pair_status(dimension,&r.official_primary,s)==crate::evidence::ScoringStatus::Scored))
            .filter_map(|r| r.self_similarity).filter(|v| v.is_finite() && (0.0..=1.0).contains(v)).collect();
        let mean = values.iter().sum::<f64>() / values.len().max(1) as f64;
        let variance = values.iter().map(|v| (v-mean).powi(2)).sum::<f64>() / values.len().max(1) as f64;
        DimensionSelfBaseline { dimension, mean_self_sim: mean, std_self_sim: variance.sqrt(), sample_count: values.len() }
    }).collect()
}

pub(super) fn aggregate_scores(items: &[&ProbeComparisonItem], ceilings: &HashMap<ProbeDimension, f64>) -> (Vec<DimensionScore>, f64, f64, Option<TokenizerRegressionStats>) {
    let pairs: Vec<_> = items.iter().filter(|p| p.dimension == ProbeDimension::TokenizerWrapper && crate::evidence::is_scorable(p))
        .filter_map(|p| p.official_trace.usage.input_tokens.zip(p.suspect_trace.usage.input_tokens))
        .filter(|(a,b)| *a > 0 && *b > 0).collect();
    let regression = compute_tokenizer_regression(&pairs);
    let mut dimensions: Vec<_> = ProbeDimension::all().into_iter().map(|dimension| {
        let selected: Vec<_> = items.iter().filter(|p| p.dimension == dimension && crate::evidence::is_scorable(p)).collect();
        let baseline = ceilings.get(&dimension).copied().unwrap_or(0.0);
        let active = !selected.is_empty() && baseline > 0.0;
        let raw = selected.iter().map(|p| p.raw_similarity).sum::<f64>() / selected.len().max(1) as f64;
        let mut calibrated = if active { (raw / baseline).clamp(0.0, 100.0) } else { 0.0 };
        let mut note = if active { "基于有效对照样本与实测自洽基线" } else { "缺少有效样本、自洽锚点或协议能力，不计权重" }.to_string();
        if active && dimension == ProbeDimension::TokenizerWrapper {
            if let Some(reg) = &regression {
                if reg.r_squared >= 0.8 && !reg.tokenizer_consistent {
                    calibrated *= (1.0 - (reg.slope_beta - 1.0).abs() * 2.5).clamp(0.15, 0.70);
                    note = format!("计量斜率存在差异 β={:.3}，需排查分词与协议计量", reg.slope_beta);
                } else if reg.estimated_hidden_prompt_tokens >= 32.0 {
                    calibrated = (calibrated - 12.0).max(0.0);
                    note = format!("存在固定计量偏移 α={:.0}，需排查协议模板与提示词", reg.intercept_alpha);
                }
            }
        }
        DimensionScore { dimension, code: dimension.code().into(), title: dimension.title().into(), active,
            weight_normalized: if active { dimension.default_weight() } else { 0.0 }, raw_similarity: raw,
            official_self_baseline: baseline * 100.0, calibrated_similarity: calibrated,
            probe_count: selected.len(), status_note: note }
    }).collect();
    let total_weight = dimensions.iter().map(|d| d.weight_normalized).sum::<f64>().max(f64::EPSILON);
    for d in &mut dimensions { d.weight_normalized /= total_weight; }
    let calibrated = dimensions.iter().map(|d| d.calibrated_similarity * d.weight_normalized).sum();
    let raw = dimensions.iter().map(|d| d.raw_similarity * d.weight_normalized).sum();
    (dimensions, calibrated, raw, regression)
}

/// 分层重采样保留各维度样本数，并使用与报告总分完全相同的校准和惩罚过程。
pub(super) fn confidence_interval(items: &[&ProbeComparisonItem], records: &[BaselineProbeRecord], ceilings: &HashMap<ProbeDimension, f64>) -> (f64, f64) {
    const RESAMPLES: usize = 1000;
    let mut rng = ChaCha8Rng::seed_from_u64(0x5245_414c_4d4f_444c);
    let mut scores = Vec::with_capacity(RESAMPLES);
    for _ in 0..RESAMPLES {
        let mut sample = Vec::with_capacity(items.len());
        let mut sampled_ceilings = ceilings.clone();
        for dimension in ProbeDimension::all() {
            let group: Vec<_> = items.iter().copied().filter(|p| p.dimension == dimension && crate::evidence::is_scorable(p)).collect();
            for _ in 0..group.len() { sample.push(group[rng.gen_range(0..group.len())]); }
            let anchors: Vec<_> = records.iter().filter(|r| r.probe.dimension == dimension)
                .filter(|r|r.official_secondary.as_ref().is_some_and(|s|crate::evidence::pair_status(dimension,&r.official_primary,s)==crate::evidence::ScoringStatus::Scored))
                .filter_map(|r| r.self_similarity).collect();
            if !anchors.is_empty() {
                let mean = (0..anchors.len()).map(|_| anchors[rng.gen_range(0..anchors.len())]).sum::<f64>() / anchors.len() as f64;
                sampled_ceilings.insert(dimension, mean);
            }
        }
        scores.push(aggregate_scores(&sample, &sampled_ceilings).1);
    }
    scores.sort_by(f64::total_cmp);
    (scores[RESAMPLES * 25 / 1000], scores[RESAMPLES * 975 / 1000 - 1])
}
