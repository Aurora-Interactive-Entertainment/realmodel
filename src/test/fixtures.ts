import type { AuditReport, AuditReportListItem, CanonicalTrace, OfficialBaselineSummary, ProbeComparisonItem } from "../types";

export function baseline(overrides: Partial<OfficialBaselineSummary> = {}): OfficialBaselineSummary {
  return { id: "base-1", probe_revision: 3, name: "测试基准", model_id: "fixture-model", protocol: "open_ai_chat",
    tier: "standard", enable_vision: true, seed_hex: "abcdef", created_at: "2026-11-27", probe_count: 48,
    supports_logprobs: true, supports_native_thinking: true, self_baselines: [], ...overrides };
}

export function trace(overrides: Partial<CanonicalTrace> = {}): CanonicalTrace {
  return { text: "有效正文", thinking_text: "思考过程", has_native_thinking_block: true, has_faked_think_tag: false,
    tool_calls: [{ name: "tool", arguments_raw: '{"ok":true}', arguments_json: { ok: true } }], logprobs: [],
    usage: { input_tokens: 100, output_tokens: 50, reasoning_tokens: 10, reference_bpe_input: 95, reference_bpe_output: 45 },
    timing: { ttft_ms: 200, total_ms: 500, tpot_p50_ms: 20, tpot_cv: 0.2, chunk_count: 10, avg_chars_per_chunk: 5, is_pseudo_stream: false, retry_count: 0 },
    finish_reason: "stop", error: null, ...overrides };
}

export function probe(overrides: Partial<ProbeComparisonItem> = {}): ProbeComparisonItem {
  return { probe_id: "p1", title: "词法探针", stage: 1, dimension: "lexical_style", prompt_preview: "题目",
    full_prompt: "题目".repeat(400), raw_similarity: 90, calibrated_similarity: 95, js_divergence: null,
    cluster_label: "authentic_like", anomaly_tags: [], forensic_note: "对照证据", official_trace: trace(), suspect_trace: trace(), ...overrides };
}

export function report(overrides: Partial<AuditReport> = {}): AuditReport {
  return { id: "rep-1", report_title: "测试报告", created_at: "2026-11-27", tier: "standard", seed_hex: "abcdef",
    reference_mode: "saved_baseline", baseline_id: "base-1", baseline_name: "测试基准", official_model_id: "fixture-model",
    official_protocol: "open_ai_chat", suspect_label: "测试渠道", suspect_protocol: "open_ai_chat", suspect_host_masked: "https://example.com",
    suspect_model_id: "fixture-model", calibrated_similarity: 95, raw_similarity: 90, ci_95_low: 91, ci_95_high: 99,
    verdict: "authentic", verdict_summary: "有效探针内行为高度一致", early_stopped: false, early_stop_reason: null,
    red_line_alerts: [], tokenizer_regression: { sample_pairs: 8, slope_beta: 1, intercept_alpha: 0, r_squared: 0.99, estimated_hidden_prompt_tokens: 0, tokenizer_consistent: true },
    dilution: { is_diluted_bimodal: false, delta_bic: -5, high_cluster_mean: 95, low_cluster_mean: 95, estimated_authentic_ratio: 0, estimated_diluted_ratio: 0,
      high_cluster_ttft_ms: 200, low_cluster_ttft_ms: 200, summary: "未满足混合判据" },
    dimension_scores: ["lexical_style", "logprobs_dist", "tokenizer_wrapper", "thinking_chain", "capability_tool", "long_context_vision"].map((dimension, index) => ({
      dimension: dimension as ProbeComparisonItem["dimension"], code: `D${index+1}`, title: `测试维度${index+1}`, active: index !== 1,
      weight_normalized: index === 1 ? 0 : 0.2, raw_similarity: 90, official_self_baseline: 95, calibrated_similarity: 95-index*8,
      probe_count: 4, status_note: "有效观测" })),
    probe_items: [probe(), probe({ probe_id: "p2", title: "工具探针", dimension: "capability_tool", calibrated_similarity: 60,
      cluster_label: "degraded_cluster", anomaly_tags: ["TOOL_SCHEMA_INVALID"], suspect_trace: trace({ has_faked_think_tag: true }) })], ...overrides };
}

export function reportItem(overrides: Partial<AuditReportListItem> = {}): AuditReportListItem {
  const r = report();
  return { ...r, dilution_rate: 0, red_line_count: 0, ...overrides };
}
