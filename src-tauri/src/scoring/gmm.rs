use crate::models::{DilutionAnalysis, ProbeComparisonItem};

const MIN_VARIANCE: f64 = 12.0; // Std floor ~3.46% to prevent singularity spikes on identical 100% scores

fn gaussian_pdf(x: f64, mean: f64, var: f64) -> f64 {
    let v = var.max(MIN_VARIANCE);
    let diff = x - mean;
    let coeff = 1.0 / (2.0 * std::f64::consts::PI * v).sqrt();
    coeff * (-0.5 * diff * diff / v).exp()
}

/// Runs 1D/Latency-assisted 2-component Gaussian Mixture EM vs 1-component Gaussian
/// to detect mixed backend channel pools ("号池掺水") and tag individual probe items.
pub fn analyze_channel_dilution(items: &mut [ProbeComparisonItem]) -> DilutionAnalysis {
    let valid_indices: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(_, it)| it.suspect_trace.error.is_none())
        .map(|(idx, _)| idx)
        .collect();

    let n = valid_indices.len();
    if n < 8 {
        for it in items.iter_mut() {
            it.cluster_label = "authentic_like".to_string();
        }
        return DilutionAnalysis {
            is_diluted_bimodal: false,
            delta_bic: 0.0,
            high_cluster_mean: mean_of_items(items, &valid_indices),
            low_cluster_mean: mean_of_items(items, &valid_indices),
            estimated_authentic_ratio: 1.0,
            estimated_diluted_ratio: 0.0,
            high_cluster_ttft_ms: median_ttft(items, &valid_indices),
            low_cluster_ttft_ms: median_ttft(items, &valid_indices),
            summary: "样本量较少（Quick 档或请求异常），未观察到明显双峰号池掺水特征。".to_string(),
        };
    }

    let scores: Vec<f64> = valid_indices
        .iter()
        .map(|&idx| items[idx].calibrated_similarity)
        .collect();

    let n_f = n as f64;
    let mean_1 = scores.iter().sum::<f64>() / n_f;
    let var_1 = (scores
        .iter()
        .map(|&s| (s - mean_1).powi(2))
        .sum::<f64>()
        / n_f)
        .max(MIN_VARIANCE);

    let ll_1: f64 = scores
        .iter()
        .map(|&s| gaussian_pdf(s, mean_1, var_1).max(1e-30).ln())
        .sum();
    // k=1 free parameters: mean, var => 2
    let bic_1 = 2.0 * n_f.ln() - 2.0 * ll_1;

    // Initialize k=2 at 25th and 80th percentiles
    let mut sorted = scores.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mut mu_low = sorted[(n * 22) / 100];
    let mut mu_high = sorted[(n * 80) / 100];
    if (mu_high - mu_low).abs() < 4.0 {
        mu_low = (mean_1 - 8.0).max(0.0);
        mu_high = (mean_1 + 8.0).min(100.0);
    }

    let mut var_low = var_1;
    let mut var_high = var_1;
    let mut w_low = 0.35f64;
    let mut w_high = 0.65f64;
    let mut resp_low = vec![0.0f64; n];

    for _ in 0..45 {
        // E-step
        for (i, &x) in scores.iter().enumerate() {
            let p_low = w_low * gaussian_pdf(x, mu_low, var_low);
            let p_high = w_high * gaussian_pdf(x, mu_high, var_high);
            let denom = (p_low + p_high).max(1e-30);
            resp_low[i] = p_low / denom;
        }

        // M-step
        let sum_low: f64 = resp_low.iter().sum::<f64>().max(1e-6);
        let sum_high: f64 = (n_f - sum_low).max(1e-6);

        w_low = (sum_low / n_f).clamp(0.03, 0.97);
        w_high = 1.0 - w_low;

        mu_low = resp_low
            .iter()
            .zip(scores.iter())
            .map(|(r, x)| r * x)
            .sum::<f64>()
            / sum_low;
        mu_high = resp_low
            .iter()
            .zip(scores.iter())
            .map(|(r, x)| (1.0 - r) * x)
            .sum::<f64>()
            / sum_high;

        var_low = (resp_low
            .iter()
            .zip(scores.iter())
            .map(|(r, x)| r * (x - mu_low).powi(2))
            .sum::<f64>()
            / sum_low)
            .max(MIN_VARIANCE);
        var_high = (resp_low
            .iter()
            .zip(scores.iter())
            .map(|(r, x)| (1.0 - r) * (x - mu_high).powi(2))
            .sum::<f64>()
            / sum_high)
            .max(MIN_VARIANCE);
    }

    // Ensure high >= low ordering
    if mu_low > mu_high {
        std::mem::swap(&mut mu_low, &mut mu_high);
        std::mem::swap(&mut var_low, &mut var_high);
        std::mem::swap(&mut w_low, &mut w_high);
        for r in resp_low.iter_mut() {
            *r = 1.0 - *r;
        }
    }

    let ll_2: f64 = scores
        .iter()
        .map(|&s| {
            let mix = w_low * gaussian_pdf(s, mu_low, var_low)
                + w_high * gaussian_pdf(s, mu_high, var_high);
            mix.max(1e-30).ln()
        })
        .sum();
    // k=2 free parameters: w_low, mu_low, var_low, mu_high, var_high => 5
    let bic_2 = 5.0 * n_f.ln() - 2.0 * ll_2;
    let delta_bic = bic_1 - bic_2;

    let separation = mu_high - mu_low;
    let is_diluted = delta_bic > 10.0
        && mu_high >= 86.0
        && mu_low <= 72.0
        && separation >= 20.0
        && w_low >= 0.10
        && w_high >= 0.15;

    let mut high_indices = Vec::new();
    let mut low_indices = Vec::new();

    for (pos, &item_idx) in valid_indices.iter().enumerate() {
        if is_diluted {
            if resp_low[pos] >= 0.5 {
                items[item_idx].cluster_label = "degraded_cluster".to_string();
                low_indices.push(item_idx);
            } else {
                items[item_idx].cluster_label = "authentic_like".to_string();
                high_indices.push(item_idx);
            }
        } else {
            if items[item_idx].calibrated_similarity < (mean_1 - 25.0).min(60.0) {
                items[item_idx].cluster_label = "outlier".to_string();
            } else {
                items[item_idx].cluster_label = "authentic_like".to_string();
            }
        }
    }

    let high_ttft = if high_indices.is_empty() {
        median_ttft(items, &valid_indices)
    } else {
        median_ttft(items, &high_indices)
    };
    let low_ttft = if low_indices.is_empty() {
        high_ttft
    } else {
        median_ttft(items, &low_indices)
    };

    if is_diluted {
        DilutionAnalysis {
            is_diluted_bimodal: true,
            delta_bic,
            high_cluster_mean: mu_high,
            low_cluster_mean: mu_low,
            estimated_authentic_ratio: w_high,
            estimated_diluted_ratio: w_low,
            high_cluster_ttft_ms: high_ttft,
            low_cluster_ttft_ms: low_ttft,
            summary: format!(
                "检出显著双峰混合分布（ΔBIC = {:.1}）：约 {:.0}% 请求表现接近官方原版（均值 {:.1}%，首包 {:.0}ms），约 {:.0}% 请求落入劣化/替换簇（均值 {:.1}%，首包 {:.0}ms），高度疑似负载均衡号池掺水。",
                delta_bic,
                w_high * 100.0,
                mu_high,
                high_ttft,
                w_low * 100.0,
                mu_low,
                low_ttft
            ),
        }
    } else {
        DilutionAnalysis {
            is_diluted_bimodal: false,
            delta_bic,
            high_cluster_mean: mu_high,
            low_cluster_mean: mu_low,
            estimated_authentic_ratio: if mean_1 >= 78.0 { 1.0 } else { 0.0 },
            estimated_diluted_ratio: 0.0,
            high_cluster_ttft_ms: median_ttft(items, &valid_indices),
            low_cluster_ttft_ms: median_ttft(items, &valid_indices),
            summary: format!(
                "单请求得分呈单峰一致分布（ΔBIC = {:.1}），未发现按比例混发真假渠道的号池掺水迹象。",
                delta_bic
            ),
        }
    }
}

fn mean_of_items(items: &[ProbeComparisonItem], idxs: &[usize]) -> f64 {
    if idxs.is_empty() {
        return 0.0;
    }
    idxs.iter().map(|&i| items[i].calibrated_similarity).sum::<f64>() / idxs.len() as f64
}

fn median_ttft(items: &[ProbeComparisonItem], idxs: &[usize]) -> f64 {
    if idxs.is_empty() {
        return 0.0;
    }
    let mut vals: Vec<f64> = idxs
        .iter()
        .map(|&i| items[i].suspect_trace.timing.ttft_ms)
        .collect();
    vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    vals[vals.len() / 2]
}
