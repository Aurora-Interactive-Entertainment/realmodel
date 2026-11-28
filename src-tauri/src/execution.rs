use serde::{Deserialize, Serialize};
use crate::models::{CanonicalProbeRequest, EphemeralEndpointConfig, ProtocolType};

pub const DEFAULT_OUTPUT_TOKENS: u32 = 8192;
pub const DEFAULT_MAX_OUTPUT_TOKENS: u32 = 32768;
pub const MAX_OUTPUT_TOKENS: u32 = 262144;
pub const MAX_BUDGET_RETRIES: u8 = 4;
pub const MIN_NATIVE_THINKING_TOKENS: u32 = 1024;
pub const MAX_NATIVE_THINKING_TOKENS: u32 = 16384;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApiDialect { #[default] Auto, OpenAi, DeepSeek, LegacyChat }

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningMode { #[default] ProviderDefault, Enabled, Disabled }

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningEffort { Low, Medium, #[default] High }

#[derive(Debug,Clone,Copy,Default,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="snake_case")]
pub enum BudgetRetryMode { #[default] Adaptive, FixedReference }

impl ReasoningEffort {
    pub fn as_str(self) -> &'static str { match self { Self::Low=>"low",Self::Medium=>"medium",Self::High=>"high" } }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SamplingPolicy {
    pub reasoning_mode: ReasoningMode,
    pub reasoning_effort: ReasoningEffort,
    pub initial_output_tokens: u32,
    pub max_output_tokens: u32,
    pub max_budget_retries: u8,
}

impl Default for SamplingPolicy {
    fn default() -> Self {
        Self { reasoning_mode:ReasoningMode::ProviderDefault,reasoning_effort:ReasoningEffort::High,
            initial_output_tokens:DEFAULT_OUTPUT_TOKENS,max_output_tokens:DEFAULT_MAX_OUTPUT_TOKENS,max_budget_retries:2 }
    }
}

impl SamplingPolicy {
    pub fn validate(&self) -> Result<(),String> {
        if self.initial_output_tokens < MIN_NATIVE_THINKING_TOKENS || self.initial_output_tokens > self.max_output_tokens
            || self.max_output_tokens > MAX_OUTPUT_TOKENS || self.max_budget_retries > MAX_BUDGET_RETRIES {
            return Err("总输出预算须满足 1024 ≤ 首次预算 ≤ 上限 ≤ 262144，扩容重试不得超过 4 次".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct EndpointOptions { pub dialect: ApiDialect, pub sampling: SamplingPolicy }

pub(crate) fn is_native_deepseek(endpoint:&EphemeralEndpointConfig)->bool {
    reqwest::Url::parse(&endpoint.base_url).ok().and_then(|u|u.host_str().map(str::to_owned)).as_deref()==Some("api.deepseek.com")
}

pub(crate) fn required_output(probe:&CanonicalProbeRequest,mode:ReasoningMode)->u32 {
    probe.max_tokens.saturating_add(if mode==ReasoningMode::Enabled {probe.thinking_budget.unwrap_or(MIN_NATIVE_THINKING_TOKENS).max(MIN_NATIVE_THINKING_TOKENS)} else {0})
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutionPlan {
    #[serde(default)]
    pub budget_retry_mode:BudgetRetryMode,
    pub dialect: ApiDialect,
    pub sampling: SamplingPolicy,
    pub reasoning_mode: ReasoningMode,
    pub output_tokens: u32,
    #[serde(default)]
    pub omit_optional: bool,
}

impl ExecutionPlan {
    pub fn for_probe(endpoint: &EphemeralEndpointConfig, probe: &CanonicalProbeRequest) -> Result<Self,String> {
        let policy=probe.execution.as_ref().map(|p| &p.sampling).unwrap_or(&endpoint.options.sampling);
        policy.validate()?;
        let inherited=probe.execution.as_ref().map(|p|p.dialect).unwrap_or_default();
        let dialect=if endpoint.options.dialect != ApiDialect::Auto {endpoint.options.dialect}
            else if inherited != ApiDialect::Auto {inherited}
            else if is_native_deepseek(endpoint) {ApiDialect::DeepSeek}
            else if matches!(endpoint.protocol,ProtocolType::OpenAiChat|ProtocolType::OpenAiResponses) {ApiDialect::OpenAi}
            else {ApiDialect::Auto};
        let mode=probe.execution.as_ref().map(|p|p.reasoning_mode).unwrap_or(policy.reasoning_mode);
        let reasoning_mode=match mode {
            _ if probe.dimension == crate::models::ProbeDimension::LogprobsDist => ReasoningMode::Disabled,
            ReasoningMode::ProviderDefault if dialect==ApiDialect::DeepSeek || probe.thinking_budget.is_some()=>ReasoningMode::Enabled,
            ReasoningMode::ProviderDefault if endpoint.protocol==ProtocolType::AnthropicMessages=>ReasoningMode::Disabled,
            other=>other,
        };
        let required=required_output(probe,reasoning_mode);
        let budget_retry_mode=probe.execution.as_ref().map(|p|p.budget_retry_mode).unwrap_or_default();
        let requested=probe.execution.as_ref().map(|p|p.output_tokens).unwrap_or(policy.initial_output_tokens);
        if budget_retry_mode==BudgetRetryMode::FixedReference&&requested<required {return Err(format!("基准预算 {requested} 低于该探针所需的 {required}，不能单边修改预算，请核查基准配置"));}
        let output_tokens=requested.max(required);
        if output_tokens>policy.max_output_tokens {return Err("配置的总输出上限不足以容纳该探针，请提高预算上限".into());}
        Ok(Self {dialect,sampling:policy.clone(),reasoning_mode,output_tokens,
            budget_retry_mode,
            omit_optional:probe.execution.as_ref().is_some_and(|p|p.omit_optional)})
    }
    pub fn grow(&mut self) -> bool {
        let next=self.output_tokens.saturating_mul(2).min(self.sampling.max_output_tokens);
        if next<=self.output_tokens {return false;}
        self.output_tokens=next;
        true
    }
    pub fn native_thinking_budget(&self, probe: &CanonicalProbeRequest) -> u32 {
        probe.thinking_budget.unwrap_or(self.output_tokens/2)
            .clamp(MIN_NATIVE_THINKING_TOKENS,MAX_NATIVE_THINKING_TOKENS)
            .min(self.output_tokens.saturating_sub(probe.max_tokens))
    }
}
