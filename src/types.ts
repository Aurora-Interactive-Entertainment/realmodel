export type ProtocolType =
  | "open_ai_chat"
  | "open_ai_responses"
  | "anthropic_messages"
  | "gemini_native";

export type AuditTier = "quick" | "standard" | "deep";

export type ProbeDimension =
  | "lexical_style"
  | "logprobs_dist"
  | "tokenizer_wrapper"
  | "thinking_chain"
  | "capability_tool"
  | "long_context_vision";

export type BaselineReuseStrategy = "snapshot_lock" | "pool_sample";

export type ApiDialect="auto"|"open_ai"|"deep_seek"|"legacy_chat";
export type ReasoningMode="provider_default"|"enabled"|"disabled";
export interface SamplingPolicy {
  reasoning_mode:ReasoningMode;
  reasoning_effort:"low"|"medium"|"high";
  initial_output_tokens:number;
  max_output_tokens:number;
  max_budget_retries:number;
}
export interface ExecutionPlan {
  budget_retry_mode?:"adaptive"|"fixed_reference";
  dialect:ApiDialect;
  sampling:SamplingPolicy;
  reasoning_mode:ReasoningMode;
  output_tokens:number;
  omit_optional:boolean;
}
export interface RequestSnapshot {plan?:ExecutionPlan|null;parameters:unknown}
export interface TraceDiagnostics {
  logprobs?:{requested:boolean;parsed_tokens:number;malformed?:boolean;observed_tokens:Record<string,number>}|null;
  request:RequestSnapshot;
  failure_kind?:string|null;
  http_status?:number|null;
  terminal_event?:string|null;
  termination_reason?:string|null;
  attempts:AttemptDiagnostic[];
}
export interface AttemptDiagnostic extends Omit<TraceDiagnostics,"attempts"> {usage:TokenUsage;timing:StreamTiming}

export type VerdictLevel =
  | "inconclusive"
  | "authentic"
  | "quantized_or_modified"
  | "diluted_pool"
  | "spoofed_or_replaced";

export interface EphemeralEndpointConfig {
  options?:{dialect:ApiDialect;sampling:SamplingPolicy};
  label: string;
  protocol: ProtocolType;
  base_url: string;
  model_id: string;
  api_key: string;
}

export type OfficialReferenceInput =
  | {
      mode: "live_endpoint";
      endpoint: EphemeralEndpointConfig;
      baseline_save_name?: string | null;
    }
  | {
      mode: "saved_baseline";
      baseline_id: string;
      strategy: BaselineReuseStrategy;
    };

export interface StartAuditRequest {
  report_title?: string | null;
  official: OfficialReferenceInput;
  suspect: EphemeralEndpointConfig;
  tier: AuditTier;
  enable_vision: boolean;
  force_full_run: boolean;
  custom_seed?: string | null;
}

export interface RecordBaselineOnlyRequest {
  baseline_name: string;
  official: EphemeralEndpointConfig;
  tier: AuditTier;
  enable_vision: boolean;
  custom_seed?: string | null;
}

export interface ConnectionTestResult {
  ok: boolean;
  latency_ms: number;
  model_echo: string;
  supports_streaming: boolean;
  supports_logprobs: boolean;
  supports_native_thinking: boolean;
  message: string;
}

export interface DimensionSelfBaseline {
  dimension: ProbeDimension;
  mean_self_sim: number;
  std_self_sim: number;
  sample_count: number;
}

export interface OfficialBaselineSummary {
  sampling?:SamplingPolicy;
  probe_revision: number;
  id: string;
  name: string;
  model_id: string;
  protocol: ProtocolType;
  tier: AuditTier;
  enable_vision: boolean;
  seed_hex: string;
  created_at: string;
  probe_count: number;
  supports_logprobs: boolean;
  supports_native_thinking: boolean;
  self_baselines: DimensionSelfBaseline[];
}

export interface NormalizedToolCall {
  name: string;
  arguments_raw: string;
  arguments_json?: unknown;
}

export interface TokenCandidateProb {
  token: string;
  logprob: number;
}

export interface TokenLogprobStep {
  token: string;
  logprob: number;
  top_candidates: TokenCandidateProb[];
}

export interface TokenUsage {
  input_tokens?: number | null;
  output_tokens?: number | null;
  reasoning_tokens?: number | null;
  reference_bpe_input: number;
  reference_bpe_output: number;
}

export interface StreamTiming {
  ttft_ms: number;
  total_ms: number;
  tpot_p50_ms: number;
  tpot_cv: number;
  chunk_count: number;
  avg_chars_per_chunk: number;
  is_pseudo_stream: boolean;
  retry_count: number;
}

export interface CanonicalTrace {
  diagnostics?:TraceDiagnostics;
  streamed?: boolean;
  text: string;
  thinking_text?: string | null;
  has_native_thinking_block: boolean;
  has_faked_think_tag: boolean;
  tool_calls: NormalizedToolCall[];
  logprobs: TokenLogprobStep[];
  usage: TokenUsage;
  timing: StreamTiming;
  finish_reason?: string | null;
  error?: string | null;
}

export interface RedLineAlert {
  code: string;
  severity: "critical" | "warning" | string;
  title: string;
  evidence: string;
}

export interface TokenizerRegressionStats {
  sample_pairs: number;
  slope_beta: number;
  intercept_alpha: number;
  r_squared: number;
  estimated_hidden_prompt_tokens: number;
  tokenizer_consistent: boolean;
}

export interface DilutionAnalysis {
  is_diluted_bimodal: boolean;
  delta_bic: number;
  high_cluster_mean: number;
  low_cluster_mean: number;
  estimated_authentic_ratio: number;
  estimated_diluted_ratio: number;
  high_cluster_ttft_ms: number;
  low_cluster_ttft_ms: number;
  summary: string;
}

export interface DimensionScore {
  planned_count?: number;
  tasks?: Array<{
    name:string;
    planned:number;
    scored:number;
    similarity:number|null;
    official_correct:number|null;
    suspect_correct:number|null;
    evaluated?:number;
    capability_delta_pp?:number|null;
    format_passed?:[number,number]|null;
  }>;
  dimension: ProbeDimension;
  code: string;
  title: string;
  active: boolean;
  weight_normalized: number;
  raw_similarity: number;
  official_self_baseline: number;
  calibrated_similarity: number;
  probe_count: number;
  status_note: string;
}

export interface ProbeComparisonItem {
  task?:string;
  official_correct?:boolean|null;
  suspect_correct?:boolean|null;
  scoring_status?:ScoringStatus|null;
  scoring_note?:string|null;
  probe_id: string;
  title: string;
  stage: number;
  dimension: ProbeDimension;
  prompt_preview: string;
  full_prompt: string;
  raw_similarity: number;
  calibrated_similarity: number;
  js_divergence?: number | null;
  cluster_label: string;
  anomaly_tags: string[];
  forensic_note: string;
  official_trace: CanonicalTrace;
  suspect_trace: CanonicalTrace;
}

export interface AuditReport {
  observed_behavior?:{observed:number;minimum:number;maximum:number}|null;
  performance?:{
    evaluated:number;
    official_correct:number;
    suspect_correct:number;
    capability_delta_pp:number;
  }|null;
  repeat_checks?: Array<{probe_id:string;trace:CanonicalTrace;similarity:number|null;crossed:boolean}>;
  scoring_revision?:number;
  evidence_summary?:EvidenceSummary;
  id: string;
  report_title: string;
  created_at: string;
  tier: AuditTier;
  seed_hex: string;
  reference_mode: string;
  baseline_id: string;
  baseline_name: string;
  official_model_id: string;
  official_protocol: ProtocolType;
  suspect_label: string;
  suspect_protocol: ProtocolType;
  suspect_host_masked: string;
  suspect_model_id: string;
  calibrated_similarity: number;
  raw_similarity: number;
  ci_95_low: number;
  ci_95_high: number;
  verdict: VerdictLevel;
  verdict_summary: string;
  early_stopped: boolean;
  early_stop_reason?: string | null;
  red_line_alerts: RedLineAlert[];
  tokenizer_regression?: TokenizerRegressionStats | null;
  dilution: DilutionAnalysis;
  dimension_scores: DimensionScore[];
  probe_items: ProbeComparisonItem[];
}

export type ScoringStatus="scored"|"request_failed"|"parameter_mismatch"|"empty_response"|"missing_logprobs"|"invalid_logprobs"|"missing_calibration";
export type EvidenceSummary=Record<ScoringStatus|"total",number>&{not_run?:number};

export interface AuditReportListItem {
  comparison_key?: string|null;
  scoring_revision?:number;
  id: string;
  report_title: string;
  created_at: string;
  tier: AuditTier;
  baseline_name: string;
  official_model_id: string;
  suspect_label: string;
  suspect_model_id: string;
  calibrated_similarity: number;
  ci_95_low: number;
  ci_95_high: number;
  verdict: VerdictLevel;
  dilution_rate: number;
  red_line_count: number;
}

export interface AuditProgressEvent {
  phase: string;
  stage: number;
  completed_steps: number;
  total_steps: number;
  current_probe_title: string;
  message: string;
  est_tokens_used: number;
}
