use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProtocolType {
    OpenAiChat,
    OpenAiResponses,
    AnthropicMessages,
    GeminiNative,
}

impl ProtocolType {
    pub fn display_name(&self) -> &'static str {
        match self {
            ProtocolType::OpenAiChat => "OpenAI Chat (/v1/chat/completions)",
            ProtocolType::OpenAiResponses => "OpenAI Responses (/v1/responses)",
            ProtocolType::AnthropicMessages => "Anthropic Messages (/v1/messages)",
            ProtocolType::GeminiNative => "Google Gemini Native (v1beta)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditTier {
    Quick,
    Standard,
    Deep,
}

impl AuditTier {
    pub fn probe_counts(self) -> [usize; 6] {
        match self { Self::Quick => [4,4,4,2,4,0], Self::Standard => [10,8,8,6,10,4], Self::Deep => [20,18,16,14,20,8] }
    }
    pub fn vision_count(self) -> usize { match self { Self::Quick => 1, Self::Standard => 2, Self::Deep => 4 } }
    pub fn display_name(&self) -> &'static str {
        match self {
            AuditTier::Quick => "Quick 快速摸底",
            AuditTier::Standard => "Standard 标准验真",
            AuditTier::Deep => "Deep 深度取证",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeDimension {
    LexicalStyle,
    LogprobsDist,
    TokenizerWrapper,
    ThinkingChain,
    CapabilityTool,
    LongContextVision,
}

impl ProbeDimension {
    pub fn all() -> [ProbeDimension; 6] {
        [
            ProbeDimension::LexicalStyle,
            ProbeDimension::LogprobsDist,
            ProbeDimension::TokenizerWrapper,
            ProbeDimension::ThinkingChain,
            ProbeDimension::CapabilityTool,
            ProbeDimension::LongContextVision,
        ]
    }

    pub fn code(&self) -> &'static str {
        match self {
            ProbeDimension::LexicalStyle => "D1",
            ProbeDimension::LogprobsDist => "D2",
            ProbeDimension::TokenizerWrapper => "D3",
            ProbeDimension::ThinkingChain => "D4",
            ProbeDimension::CapabilityTool => "D5",
            ProbeDimension::LongContextVision => "D6",
        }
    }

    pub fn title(&self) -> &'static str {
        match self {
            ProbeDimension::LexicalStyle => "词法与微习惯指纹",
            ProbeDimension::LogprobsDist => "概率分布散度 (Logprobs)",
            ProbeDimension::TokenizerWrapper => "字符、计数与指令遵循",
            ProbeDimension::ThinkingChain => "多步推理正确性",
            ProbeDimension::CapabilityTool => "状态追踪与原生工具",
            ProbeDimension::LongContextVision => "长文本检索与视觉",
        }
    }

}

/// Ephemeral secret wrapper: never serialized to disk or logs, wiped from RAM on Drop.
#[derive(Clone, Default, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(transparent)]
pub struct EphemeralSecret(pub String);

impl std::fmt::Debug for EphemeralSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[REDACTED_API_KEY]")
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct EphemeralEndpointConfig {
    #[serde(default)]
    pub options: crate::execution::EndpointOptions,
    pub label: String,
    pub protocol: ProtocolType,
    pub base_url: String,
    pub model_id: String,
    pub api_key: EphemeralSecret,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BaselineReuseStrategy {
    SnapshotLock,
    PoolSample,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum OfficialReferenceInput {
    LiveEndpoint {
        endpoint: EphemeralEndpointConfig,
        baseline_save_name: Option<String>,
    },
    SavedBaseline {
        baseline_id: String,
        strategy: BaselineReuseStrategy,
    },
}

#[derive(Debug, Clone, Deserialize)]
pub struct StartAuditRequest {
    pub report_title: Option<String>,
    pub official: OfficialReferenceInput,
    pub suspect: EphemeralEndpointConfig,
    pub tier: AuditTier,
    pub enable_vision: bool,
    pub force_full_run: bool,
    pub custom_seed: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RecordBaselineOnlyRequest {
    pub baseline_name: String,
    pub official: EphemeralEndpointConfig,
    pub tier: AuditTier,
    pub enable_vision: bool,
    pub custom_seed: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDefinitionSpec {
    pub name: String,
    pub description: String,
    pub parameters_schema: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProbeRubric {
    StylometricProfile,
    TieBreakerChoice {
        valid_tokens: Vec<String>,
    },
    LogprobsBranching,
    TokenizerCalibration {
        script_kind: String,
    },
    BpeBoundaryExact {
        expected_answer: String,
    },
    SystemPromptSniffer {
        canary_token: String,
        min_expected_words: usize,
    },
    ThinkingVerification {
        expected_final_token: String,
        intermediate_milestones: Vec<String>,
    },
    CapabilityExact {
        expected_answers: Vec<String>,
    },
    NativeToolCall {
        expected_tool_name: String,
        required_keys: Vec<String>,
        expected_key_values: Vec<(String, String)>,
    },
    LongContextNeedles {
        depth_facts: Vec<(u8, String)>, // (depth_percent, expected_token)
        combined_checksum: String,
    },
    SyntheticVisionCount {
        expected_red_squares: usize,
        expected_blue_circles: usize,
        expected_code: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanonicalProbeRequest {
    #[serde(default)]
    pub execution: Option<crate::execution::ExecutionPlan>,
    pub probe_id: String,
    pub title: String,
    pub stage: u8, // 1, 2, or 3
    pub dimension: ProbeDimension,
    pub is_self_cal_anchor: bool,
    pub system_prompt: Option<String>,
    pub user_prompt: String,
    pub image_png_base64: Option<String>,
    pub temperature: f64,
    pub max_tokens: u32,
    pub request_logprobs: bool,
    pub thinking_budget: Option<u32>,
    pub tools: Vec<ToolDefinitionSpec>,
    pub rubric: ProbeRubric,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct NormalizedToolCall {
    pub name: String,
    pub arguments_raw: String,
    pub arguments_json: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenCandidateProb {
    pub token: String,
    pub logprob: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenLogprobStep {
    pub token: String,
    pub logprob: f64,
    pub top_candidates: Vec<TokenCandidateProb>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TokenUsage {
    pub input_tokens: Option<u32>,
    pub output_tokens: Option<u32>,
    pub reasoning_tokens: Option<u32>,
    pub reference_bpe_input: u32,
    pub reference_bpe_output: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StreamTiming {
    pub ttft_ms: f64,
    pub total_ms: f64,
    pub tpot_p50_ms: f64,
    pub tpot_cv: f64,
    pub chunk_count: u32,
    pub avg_chars_per_chunk: f64,
    pub is_pseudo_stream: bool,
    pub retry_count: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CanonicalTrace {
    #[serde(default)]
    pub diagnostics: crate::diagnostics::TraceDiagnostics,
    #[serde(default)]
    pub streamed: bool,
    pub text: String,
    pub thinking_text: Option<String>,
    pub has_native_thinking_block: bool,
    pub has_faked_think_tag: bool,
    pub tool_calls: Vec<NormalizedToolCall>,
    pub logprobs: Vec<TokenLogprobStep>,
    pub usage: TokenUsage,
    pub timing: StreamTiming,
    pub finish_reason: Option<String>,
    pub error: Option<String>,
}

impl CanonicalTrace {
    /// 思考片段、空正文和错误响应都不能单独作为完成任务的证据。
    pub fn is_usable(&self) -> bool {
        self.error.is_none() && self.diagnostics.failure_kind.is_none() && (!self.text.trim().is_empty() || self.tool_calls.iter().any(|call|
            !call.name.trim().is_empty() && call.arguments_json.as_ref().is_some_and(|v| v.is_object())))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DimensionSelfBaseline {
    pub dimension: ProbeDimension,
    pub mean_self_sim: f64,
    pub std_self_sim: f64,
    pub sample_count: usize,
    #[serde(default)]
    pub min_self_sim: Option<f64>,
}

impl DimensionSelfBaseline {
    pub fn calibration_ready(&self) -> bool {
        use crate::scoring::probability::{ANCHORS, MIN_REPEATABILITY};
        if self.sample_count==0 {return false;}
        match self.dimension {
            ProbeDimension::LogprobsDist => self.sample_count==ANCHORS
                && self.min_self_sim.is_some_and(|v|v>=MIN_REPEATABILITY),
            ProbeDimension::LexicalStyle => self.mean_self_sim>=crate::scoring::MIN_STYLE_REPEATABILITY,
            // 确定题要求同一题的两次官方观测结果相同，正确性另计。
            _ => self.min_self_sim==Some(1.0),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OfficialBaselineSummary {
    #[serde(default)]
    pub sampling: crate::execution::SamplingPolicy,
    #[serde(default)]
    pub probe_revision: u32,
    pub id: String,
    pub name: String,
    pub model_id: String,
    pub protocol: ProtocolType,
    pub tier: AuditTier,
    pub enable_vision: bool,
    pub seed_hex: String,
    pub created_at: String,
    pub probe_count: usize,
    pub supports_logprobs: bool,
    pub supports_native_thinking: bool,
    pub self_baselines: Vec<DimensionSelfBaseline>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BaselineProbeRecord {
    pub probe: CanonicalProbeRequest,
    pub official_primary: CanonicalTrace,
    pub official_secondary: Option<CanonicalTrace>,
    pub self_similarity: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortableBaselineBundle {
    pub format_version: String,
    pub exported_at: String,
    pub summary: OfficialBaselineSummary,
    pub probes: Vec<BaselineProbeRecord>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerdictLevel {
    Inconclusive,
    Authentic,
    QuantizedOrModified,
    DilutedPool,
    SpoofedOrReplaced,
}

impl VerdictLevel {
    pub fn badge_text(&self) -> &'static str {
        match self {
            VerdictLevel::Inconclusive => "证据不足 · 无法判断",
            VerdictLevel::Authentic => "行为高度一致",
            VerdictLevel::QuantizedOrModified => "存在一致性差异",
            VerdictLevel::DilutedPool => "疑似混合渠道",
            VerdictLevel::SpoofedOrReplaced => "行为显著不一致",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RedLineAlert {
    pub code: String,
    pub severity: String, // "critical" | "warning"
    pub title: String,
    pub evidence: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenizerRegressionStats {
    pub sample_pairs: usize,
    pub slope_beta: f64,
    pub intercept_alpha: f64,
    pub r_squared: f64,
    pub estimated_hidden_prompt_tokens: f64,
    pub tokenizer_consistent: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DilutionAnalysis {
    pub is_diluted_bimodal: bool,
    pub delta_bic: f64,
    pub high_cluster_mean: f64,
    pub low_cluster_mean: f64,
    pub estimated_authentic_ratio: f64, // 0.0..=1.0
    pub estimated_diluted_ratio: f64,   // 0.0..=1.0
    pub high_cluster_ttft_ms: f64,
    pub low_cluster_ttft_ms: f64,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DimensionScore {
    #[serde(default)]
    pub planned_count: usize,
    #[serde(default)]
    pub tasks: Vec<TaskScore>,
    pub dimension: ProbeDimension,
    pub code: String,
    pub title: String,
    pub active: bool,
    pub weight_normalized: f64,
    pub raw_similarity: f64,        // 0..100
    pub official_self_baseline: f64, // 0..100
    pub calibrated_similarity: f64, // 0..100
    pub probe_count: usize,
    pub status_note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskScore {
    pub name: String,
    pub planned: usize,
    pub scored: usize,
    pub similarity: Option<f64>,
    pub official_correct: Option<usize>,
    pub suspect_correct: Option<usize>,
    #[serde(default)]
    pub evaluated: usize,
    #[serde(default)]
    pub capability_delta_pp: Option<f64>,
    #[serde(default)]
    pub format_passed: Option<[usize;2]>,
}

/// 仅统计同题、同条件且两端都有可核验答案的确定题。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskPerformance {
    pub evaluated: usize,
    pub official_correct: usize,
    pub suspect_correct: usize,
    pub capability_delta_pp: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepeatCheck {
    pub probe_id: String,
    pub trace: CanonicalTrace,
    pub similarity: Option<f64>,
    pub crossed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeComparisonItem {
    #[serde(default)]
    pub task: String,
    #[serde(default)]
    pub official_correct: Option<bool>,
    #[serde(default)]
    pub suspect_correct: Option<bool>,
    #[serde(default)]
    pub scoring_status:Option<crate::evidence::ScoringStatus>,
    #[serde(default)]
    pub scoring_note:Option<String>,
    pub probe_id: String,
    pub title: String,
    pub stage: u8,
    pub dimension: ProbeDimension,
    pub prompt_preview: String,
    pub full_prompt: String,
    pub raw_similarity: f64,        // 0..100
    pub calibrated_similarity: f64, // 0..100
    pub js_divergence: Option<f64>,
    pub cluster_label: String,      // 未分类、已观测或双峰中的高低分簇
    pub anomaly_tags: Vec<String>,
    pub forensic_note: String,
    pub official_trace: CanonicalTrace,
    pub suspect_trace: CanonicalTrace,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditReport {
    #[serde(default)]
    pub observed_behavior: Option<BehaviorRange>,
    #[serde(default)]
    pub performance: Option<TaskPerformance>,
    #[serde(default)]
    pub repeat_checks: Vec<RepeatCheck>,
    #[serde(default)]
    pub scoring_revision:u32,
    #[serde(default)]
    pub evidence_summary:crate::evidence::EvidenceSummary,
    pub id: String,
    pub report_title: String,
    pub created_at: String,
    pub tier: AuditTier,
    pub seed_hex: String,
    pub reference_mode: String, // "live_dual" | "saved_baseline"
    pub baseline_id: String,
    pub baseline_name: String,
    pub official_model_id: String,
    pub official_protocol: ProtocolType,
    pub suspect_label: String,
    pub suspect_protocol: ProtocolType,
    pub suspect_host_masked: String,
    pub suspect_model_id: String,
    pub calibrated_similarity: f64,
    pub raw_similarity: f64,
    pub ci_95_low: f64,
    pub ci_95_high: f64,
    pub verdict: VerdictLevel,
    pub verdict_summary: String,
    pub early_stopped: bool,
    pub early_stop_reason: Option<String>,
    pub red_line_alerts: Vec<RedLineAlert>,
    pub tokenizer_regression: Option<TokenizerRegressionStats>,
    pub dilution: DilutionAnalysis,
    pub dimension_scores: Vec<DimensionScore>,
    pub probe_items: Vec<ProbeComparisonItem>,
}

#[derive(Debug,Clone,Serialize,Deserialize)]
pub struct BehaviorRange {
    pub observed: f64,
    pub minimum: f64,
    pub maximum: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditReportListItem {
    #[serde(default)]
    pub comparison_key: Option<String>,
    #[serde(default)]
    pub scoring_revision:u32,
    pub id: String,
    pub report_title: String,
    pub created_at: String,
    pub tier: AuditTier,
    pub baseline_name: String,
    pub official_model_id: String,
    pub suspect_label: String,
    pub suspect_model_id: String,
    pub calibrated_similarity: f64,
    pub ci_95_low: f64,
    pub ci_95_high: f64,
    pub verdict: VerdictLevel,
    pub dilution_rate: f64,
    pub red_line_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectionTestResult {
    pub ok: bool,
    pub latency_ms: f64,
    pub model_echo: String,
    pub supports_streaming: bool,
    pub supports_logprobs: bool,
    pub supports_native_thinking: bool,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditProgressEvent {
    pub phase: String, // "official_baseline" | "self_calibration" | "suspect_probing" | "scoring" | "completed" | "early_stopped"
    pub stage: u8,
    pub completed_steps: usize,
    pub total_steps: usize,
    pub current_probe_title: String,
    pub message: String,
    pub est_tokens_used: u64,
}
