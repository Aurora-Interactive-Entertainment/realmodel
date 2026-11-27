use crate::models::{DilutionAnalysis, ProbeComparisonItem};

const MIN_SAMPLES: usize = 8;
const VARIANCE_FLOOR: [f64; 2] = [12.0, 0.01];
const EM_ITERATIONS: usize = 60;
const BIC_THRESHOLD: f64 = 10.0;
const MIN_SCORE_SEPARATION: f64 = 20.0;

#[derive(Clone, Copy)]
struct Gaussian { mean: [f64; 2], variance: [f64; 2] }

impl Gaussian {
    fn fit(points: &[[f64; 2]], weights: &[f64]) -> Self {
        let total = weights.iter().sum::<f64>().max(f64::EPSILON);
        let mean = std::array::from_fn(|axis| points.iter().zip(weights).map(|(p,w)| p[axis]*w).sum::<f64>() / total);
        let variance = std::array::from_fn(|axis| (points.iter().zip(weights)
            .map(|(p,w)| (p[axis]-mean[axis]).powi(2)*w).sum::<f64>() / total).max(VARIANCE_FLOOR[axis]));
        Self { mean, variance }
    }
    fn density(self, point: [f64; 2]) -> f64 {
        (0..2).map(|axis| (-(point[axis]-self.mean[axis]).powi(2)/(2.0*self.variance[axis])).exp()
            / (2.0*std::f64::consts::PI*self.variance[axis]).sqrt()).product::<f64>().max(1e-100)
    }
}

/// 同时建模相似度和相对首包延迟；相对官方延迟抵消不同探针长度的影响。
pub fn analyze_channel_dilution(items: &mut [ProbeComparisonItem]) -> DilutionAnalysis {
    let indices: Vec<_> = items.iter().enumerate().filter(|(_,p)| p.official_trace.is_usable()
        && p.suspect_trace.is_usable() && p.calibrated_similarity.is_finite()
        && p.suspect_trace.timing.ttft_ms.is_finite() && p.official_trace.timing.ttft_ms.is_finite()
        && p.suspect_trace.timing.ttft_ms > 0.0 && p.official_trace.timing.ttft_ms > 0.0)
        .map(|(i,_)| i).collect();
    for item in items.iter_mut() { item.cluster_label = "unclassified".into(); }
    let points: Vec<_> = indices.iter().map(|&i| [items[i].calibrated_similarity,
        ((items[i].suspect_trace.timing.ttft_ms + 1.0)/(items[i].official_trace.timing.ttft_ms + 1.0)).ln()]).collect();
    let n = points.len();
    let single = Gaussian::fit(&points, &vec![1.0; n]);
    let mut result = DilutionAnalysis { is_diluted_bimodal: false, delta_bic: 0.0,
        high_cluster_mean: single.mean[0], low_cluster_mean: single.mean[0],
        estimated_authentic_ratio: 0.0, estimated_diluted_ratio: 0.0,
        high_cluster_ttft_ms: 0.0, low_cluster_ttft_ms: 0.0,
        summary: "有效时序样本不足，无法评估混合渠道。".into() };
    if n < MIN_SAMPLES { return result; }
    let mut sorted = points.clone();
    sorted.sort_by(|a,b| a[0].total_cmp(&b[0]));
    let mut low = Gaussian { mean: sorted[n/4], ..single };
    let mut high = Gaussian { mean: sorted[n*3/4], ..single };
    let mut weight = 0.5;
    let mut probabilities = vec![0.5; n];
    for _ in 0..EM_ITERATIONS {
        for (i,p) in points.iter().enumerate() {
            let a = weight*low.density(*p);
            let b = (1.0-weight)*high.density(*p);
            probabilities[i] = a/(a+b);
        }
        low = Gaussian::fit(&points, &probabilities);
        high = Gaussian::fit(&points, &probabilities.iter().map(|p| 1.0-p).collect::<Vec<_>>());
        weight = (probabilities.iter().sum::<f64>()/n as f64).clamp(0.01, 0.99);
    }
    if low.mean[0] > high.mean[0] {
        std::mem::swap(&mut low, &mut high);
        weight = 1.0-weight;
    }
    // 二维对角协方差：单高斯 4 个参数，双高斯 9 个参数。
    let likelihood1 = points.iter().map(|p| single.density(*p).ln()).sum::<f64>();
    let likelihood2 = points.iter().map(|p| (weight*low.density(*p)+(1.0-weight)*high.density(*p)).ln()).sum::<f64>();
    result.delta_bic = (4.0-9.0)*(n as f64).ln()+2.0*(likelihood2-likelihood1);
    for (i,p) in points.iter().enumerate() {
        let a = weight*low.density(*p);
        probabilities[i] = a/(a+(1.0-weight)*high.density(*p));
    }
    // 同一维度内部也要出现两簇，避免把模型的学科强弱误认为渠道混用。
    let within_dimension_split = crate::models::ProbeDimension::all().iter().any(|dimension| {
        let selected: Vec<_> = indices.iter().enumerate().filter(|(_,i)| items[**i].dimension == *dimension).collect();
        selected.iter().filter(|(p,_)| probabilities[*p] >= 0.5).count() >= 2
            && selected.iter().filter(|(p,_)| probabilities[*p] < 0.5).count() >= 2
    });
    result.is_diluted_bimodal = result.delta_bic > BIC_THRESHOLD && high.mean[0] >= 86.0
        && low.mean[0] <= 72.0 && high.mean[0]-low.mean[0] >= MIN_SCORE_SEPARATION
        && (0.10..=0.85).contains(&weight) && within_dimension_split;
    let mut low_times = Vec::new();
    let mut high_times = Vec::new();
    for (pos,&index) in indices.iter().enumerate() {
        let degraded = probabilities[pos] >= 0.5;
        items[index].cluster_label = if result.is_diluted_bimodal && degraded { "degraded_cluster" } else { "authentic_like" }.into();
        if degraded { low_times.push(items[index].suspect_trace.timing.ttft_ms); }
        else { high_times.push(items[index].suspect_trace.timing.ttft_ms); }
    }
    let median = |values: &mut Vec<f64>| {
        values.sort_by(f64::total_cmp);
        values.get(values.len()/2).copied().unwrap_or(0.0)
    };
    result.high_cluster_mean = high.mean[0];
    result.low_cluster_mean = low.mean[0];
    result.high_cluster_ttft_ms = median(&mut high_times);
    result.low_cluster_ttft_ms = median(&mut low_times);
    if result.is_diluted_bimodal {
        result.estimated_authentic_ratio = 1.0-weight;
        result.estimated_diluted_ratio = weight;
        result.summary = format!("相似度与相对首包延迟呈双峰（ΔBIC={:.1}），低分簇约 {:.0}%。这是疑似混合行为线索，不能单独证明号池来源。", result.delta_bic, weight*100.0);
    } else {
        result.summary = format!("当前样本未满足混合渠道判据（ΔBIC={:.1}），不代表已排除混用。", result.delta_bic);
    }
    result
}
