use crate::models::{DilutionAnalysis, ProbeComparisonItem, ProbeDimension, VerdictLevel};

const MIN_PER_MODE: usize = 2;
const MAX_REPEAT_REQUESTS: usize = 6;
const MIN_SAMPLES: usize = 8;
const VARIANCE_FLOOR: [f64; 2] = [12.0, 0.01];
const EM_ITERATIONS: usize = 60;
const BIC_THRESHOLD: f64 = 10.0;
const MIN_SCORE_SEPARATION: f64 = 20.0;
const HIGH_CLUSTER_FLOOR: f64 = 86.0;
const LOW_CLUSTER_CEILING: f64 = 72.0;
const LOW_CLUSTER_WEIGHT: std::ops::RangeInclusive<f64> = 0.10..=0.85;

#[derive(Clone, Copy)]
struct Gaussian {
    mean: [f64; 2],
    variance: [f64; 2],
}

impl Gaussian {
    fn fit(points: &[[f64; 2]], weights: &[f64]) -> Self {
        let total = weights.iter().sum::<f64>().max(f64::EPSILON);
        let mean = std::array::from_fn(|axis| {
            points.iter().zip(weights).map(|(p, w)| p[axis] * w).sum::<f64>() / total
        });
        let variance = std::array::from_fn(|axis| {
            (points
                .iter()
                .zip(weights)
                .map(|(p, w)| (p[axis] - mean[axis]).powi(2) * w)
                .sum::<f64>()
                / total)
                .max(VARIANCE_FLOOR[axis])
        });
        Self { mean, variance }
    }
    fn density(self, point: [f64; 2]) -> f64 {
        (0..2)
            .map(|axis| {
                (-(point[axis] - self.mean[axis]).powi(2) / (2.0 * self.variance[axis])).exp()
                    / (2.0 * std::f64::consts::PI * self.variance[axis]).sqrt()
            })
            .product::<f64>()
            .max(1e-100)
    }
}

/// 同时建模相似度和相对首包延迟；相对官方延迟抵消不同探针长度的影响。
#[cfg(test)]
pub fn analyze_channel_dilution(items: &mut [ProbeComparisonItem]) -> DilutionAnalysis {
    analyze_covered(items, &[])
}

pub(super) fn analyze_covered(
    items: &mut [ProbeComparisonItem],
    dimensions: &[crate::models::DimensionScore],
) -> DilutionAnalysis {
    let indices: Vec<_> = items
        .iter()
        .enumerate()
        .filter(|(_, p)| {
            crate::evidence::is_scorable(p)
                // 主观偏好、风格和纯格式题没有稳定的标准答案，不能据此触发付费复测。
                && (p.official_correct.is_some() || p.dimension==ProbeDimension::LogprobsDist)
                && (dimensions.is_empty()
                    || dimensions.iter().any(|d| d.dimension == p.dimension && d.active))
                && p.calibrated_similarity.is_finite()
                && p.suspect_trace.timing.ttft_ms.is_finite()
                && p.official_trace.timing.ttft_ms.is_finite()
                && p.suspect_trace.timing.ttft_ms > 0.0
                && p.official_trace.timing.ttft_ms > 0.0
        })
        .map(|(i, _)| i)
        .collect();
    for item in items.iter_mut() {
        item.cluster_label = "unclassified".into();
    }
    let probability_noise = dimensions
        .iter()
        .find(|d| d.dimension == ProbeDimension::LogprobsDist)
        .map_or(0.0, |d| 100.0 - d.official_self_baseline);
    let points: Vec<_> = indices
        .iter()
        .map(|&i| {
            [
                // 仅在聚类中扣除官方自身的平均概率波动，不修改原始行为分。
                cluster_score(&items[i], items[i].calibrated_similarity, probability_noise),
                ((items[i].suspect_trace.timing.ttft_ms + 1.0)
                    / (items[i].official_trace.timing.ttft_ms + 1.0))
                    .ln(),
            ]
        })
        .collect();
    let n = points.len();
    let single = Gaussian::fit(&points, &vec![1.0; n]);
    let mut result = DilutionAnalysis {
        is_diluted_bimodal: false,
        delta_bic: 0.0,
        high_cluster_mean: single.mean[0],
        low_cluster_mean: single.mean[0],
        estimated_authentic_ratio: 0.0,
        estimated_diluted_ratio: 0.0,
        high_cluster_ttft_ms: 0.0,
        low_cluster_ttft_ms: 0.0,
        summary: "有效的确定题和概率时序样本不足，未评估双峰。".into(),
    };
    if n < MIN_SAMPLES {
        return result;
    }
    let mut sorted = points.clone();
    sorted.sort_by(|a, b| a[0].total_cmp(&b[0]));
    // 同时尝试四分位和最大间隔，避免少数簇完全落在四分位之外。
    let gap = (2..=n - 2)
        .max_by(|&a, &b| (sorted[a][0] - sorted[a - 1][0]).total_cmp(&(sorted[b][0] - sorted[b - 1][0])))
        .unwrap();
    let likelihood1 = points.iter().map(|p| single.density(*p).ln()).sum::<f64>();
    let (likelihood2, low, high, weight) = [(n / 4, n * 3 / 4), (gap / 2, (gap + n) / 2)]
        .into_iter()
        .map(|(start, end)| {
            let mut low = Gaussian {
                mean: sorted[start],
                ..single
            };
            let mut high = Gaussian {
                mean: sorted[end],
                ..single
            };
            let mut weight = 0.5;
            let mut probabilities = vec![0.5; n];
            for _ in 0..EM_ITERATIONS {
                for (i, p) in points.iter().enumerate() {
                    let a = weight * low.density(*p);
                    let b = (1.0 - weight) * high.density(*p);
                    probabilities[i] = a / (a + b);
                }
                low = Gaussian::fit(&points, &probabilities);
                high = Gaussian::fit(
                    &points,
                    &probabilities.iter().map(|p| 1.0 - p).collect::<Vec<_>>(),
                );
                weight = (probabilities.iter().sum::<f64>() / n as f64).clamp(0.01, 0.99);
            }
            if low.mean[0] > high.mean[0] {
                std::mem::swap(&mut low, &mut high);
                weight = 1.0 - weight;
            }
            let likelihood = points
                .iter()
                .map(|p| (weight * low.density(*p) + (1.0 - weight) * high.density(*p)).ln())
                .sum::<f64>();
            (likelihood, low, high, weight)
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .unwrap();
    let mut probabilities = vec![0.0; n];
    // 二维对角协方差，单高斯 4 个参数，双高斯 9 个参数。
    result.delta_bic = (4.0 - 9.0) * (n as f64).ln() + 2.0 * (likelihood2 - likelihood1);
    for (i, p) in points.iter().enumerate() {
        let a = weight * low.density(*p);
        probabilities[i] = a / (a + (1.0 - weight) * high.density(*p));
    }
    // 要求同一题型内部出现两簇，防止把不同任务的难度误认为路由差异。
    let within_dimension_split = indices.iter().any(|&index| {
        let mut counts = [0usize; 2];
        for (pos, &other) in indices.iter().enumerate() {
            if items[index].dimension == items[other].dimension && items[index].task == items[other].task {
                counts[usize::from(probabilities[pos] >= 0.5)] += 1;
            }
        }
        counts.into_iter().all(|n| n >= MIN_PER_MODE)
    });
    result.is_diluted_bimodal = result.delta_bic > BIC_THRESHOLD
        && high.mean[0] >= HIGH_CLUSTER_FLOOR
        && low.mean[0] <= LOW_CLUSTER_CEILING
        && high.mean[0] - low.mean[0] >= MIN_SCORE_SEPARATION
        && LOW_CLUSTER_WEIGHT.contains(&weight)
        && within_dimension_split;
    let mut low_times = Vec::new();
    let mut high_times = Vec::new();
    for (pos, &index) in indices.iter().enumerate() {
        let degraded = probabilities[pos] >= 0.5;
        items[index].cluster_label = if !result.is_diluted_bimodal {
            "observed"
        } else if degraded {
            "degraded_cluster"
        } else {
            "high_cluster"
        }
        .into();
        if degraded {
            low_times.push(items[index].suspect_trace.timing.ttft_ms);
        } else {
            high_times.push(items[index].suspect_trace.timing.ttft_ms);
        }
    }
    let median = |values: &mut Vec<f64>| {
        values.sort_by(f64::total_cmp);
        values.get(values.len() / 2).copied().unwrap_or(0.0)
    };
    result.high_cluster_mean = high.mean[0];
    result.low_cluster_mean = low.mean[0];
    result.high_cluster_ttft_ms = median(&mut high_times);
    result.low_cluster_ttft_ms = median(&mut low_times);
    if result.is_diluted_bimodal {
        // 展示实际分入低分簇的样本数，确保占比和筛选结果一致。
        result.estimated_diluted_ratio = low_times.len() as f64 / n as f64;
        result.estimated_authentic_ratio = 1.0 - result.estimated_diluted_ratio;
        result.summary = format!(
            "确定题和扣除官方波动后的概率样本呈双峰（ΔBIC={:.1}），低分簇 {}/{n} 条。该占比仅描述本次样本，不能推断流量比例。",
            result.delta_bic, low_times.len()
        );
    } else {
        result.summary = format!(
            "当前样本未满足双峰判据（ΔBIC={:.1}），不代表已排除混用。",
            result.delta_bic
        );
    }
    result
}

fn cluster_score(item: &ProbeComparisonItem, score: f64, probability_noise: f64) -> f64 {
    if item.dimension == ProbeDimension::LogprobsDist {
        (score + probability_noise).min(100.0)
    } else {
        score
    }
}

/// 一轮最多抽取三对同题型的高低分样本，复测不改变样本权重或证据分母。
pub(crate) fn repeat_indices(report: &crate::models::AuditReport) -> Vec<usize> {
    if report.verdict == VerdictLevel::Inconclusive
        || !report.dilution.is_diluted_bimodal
        || report.early_stopped
        || !report.repeat_checks.is_empty()
    {
        return Vec::new();
    }
    let mut selected = Vec::new();
    let items = &report.probe_items;
    for (i, p) in items
        .iter()
        .enumerate()
        .filter(|(_, p)| p.cluster_label == "degraded_cluster")
    {
        let same = |q: &&ProbeComparisonItem| q.dimension == p.dimension && q.task == p.task;
        if items
            .iter()
            .filter(same)
            .filter(|q| q.cluster_label == "degraded_cluster")
            .count()
            < MIN_PER_MODE
        {
            continue;
        }
        let high: Vec<_> = items
            .iter()
            .enumerate()
            .filter(|(_, q)| same(q) && q.cluster_label == "high_cluster")
            .map(|(j, _)| j)
            .collect();
        if high.len() < MIN_PER_MODE {
            continue;
        }
        if let Some(j) = high.into_iter().find(|j| !selected.contains(j)) {
            selected.extend([i, j]);
        }
        if selected.len() == MAX_REPEAT_REQUESTS {
            break;
        }
    }
    selected
}

pub(crate) fn add_repeats(
    report: &mut crate::models::AuditReport,
    records: &[crate::models::BaselineProbeRecord],
    indices: &[usize],
    traces: Vec<crate::models::CanonicalTrace>,
) {
    let mut valid = 0;
    let mut crossed = 0;
    for (&i, mut trace) in indices.iter().zip(traces) {
        let original = &report.probe_items[i];
        let reference = &original.official_trace;
        crate::diagnostics::enforce_comparable(reference, &mut trace);
        let status = crate::evidence::pair_status(original.dimension, reference, &trace);
        let similarity = (status == crate::evidence::ScoringStatus::Scored)
            .then(|| super::compare_trace_pair(&records[i].probe, reference, &trace).raw_similarity * 100.0);
        let switched = similarity.is_some_and(|score| {
            valid += 1;
            let mid = (report.dilution.low_cluster_mean + report.dilution.high_cluster_mean) / 2.0;
            let noise = report
                .dimension_scores
                .iter()
                .find(|d| d.dimension == original.dimension)
                .map_or(0.0, |d| 100.0 - d.official_self_baseline);
            let before = cluster_score(original, original.calibrated_similarity, noise);
            let score = cluster_score(original, score, noise);
            (score - before).abs() >= MIN_SCORE_SEPARATION
                && ((before < mid && score > mid) || (before > mid && score < mid))
        });
        if switched {
            crossed += 1;
        }
        report.repeat_checks.push(crate::models::RepeatCheck {
            probe_id: original.probe_id.clone(),
            trace,
            similarity,
            crossed: switched,
        });
    }
    let note = format!(
        "同题复测 {} 条，有效 {valid} 条，跨簇 {crossed} 条。",
        report.repeat_checks.len()
    );
    report.dilution.summary.push_str(&note);
    if crossed > 0 {
        report
            .verdict_summary
            .push_str(&format!("{note}同题表现不稳定，原因待核查。"));
        report.red_line_alerts.push(crate::models::RedLineAlert {
            code: "REPEAT_VARIATION".into(),
            title: "同题复测出现跨簇变化".into(),
            severity: "warning".into(),
            evidence: note,
        });
    }
}
