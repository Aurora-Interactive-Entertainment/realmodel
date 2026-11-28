use std::collections::HashSet;
use rand::seq::SliceRandom;
use crate::models::*;
use crate::scoring::{compare_trace_pair, compute_self_baselines};

pub const BASELINE_FORMAT: &str = "realmodel.baseline.v4";
pub const PROBE_REVISION: u32 = 4;
pub const MAX_BASELINE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_PROBES: usize = 256;
const MAX_PROMPT_BYTES: usize = 512 * 1024;
const MAX_TRACE_BYTES: usize = 256 * 1024;

/// 保留可定位到 D2 控制参数的拒绝记录，其他维度仍可完成校准。
pub fn can_record(probe: &CanonicalProbeRequest, trace: &CanonicalTrace) -> bool {
    use crate::diagnostics::FailureKind;
    trace.is_usable() || (probe.dimension == ProbeDimension::LogprobsDist
        && trace.diagnostics.request.plan.is_some()
        && ((trace.diagnostics.failure_kind == Some(FailureKind::ParameterMismatch)
            && trace.diagnostics.request.plan.as_ref().is_some_and(|p|trace.usage.output_tokens.unwrap_or(0)<=p.output_tokens))
            || (trace.diagnostics.failure_kind == Some(FailureKind::Http) && matches!(trace.diagnostics.http_status, Some(400 | 422)))))
}

pub fn validate_endpoint(endpoint: &EphemeralEndpointConfig) -> Result<(), String> {
    endpoint.options.sampling.validate()?;
    let url = reqwest::Url::parse(endpoint.base_url.trim()).map_err(|_| "接口地址必须是完整的 HTTP(S) URL")?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none()
        || !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() || url.query().is_some() {
        return Err("接口地址必须使用 HTTP(S)，且不能包含凭据、查询参数或片段；密钥请填写到 API Key 字段".into());
    }
    if endpoint.model_id.trim().is_empty() || endpoint.model_id.len() > 256 {
        return Err("模型 ID 不能为空且不能超过 256 字节".into());
    }
    Ok(())
}

pub fn validate_bundle(bundle: &mut PortableBaselineBundle) -> Result<(), String> {
    if bundle.format_version != BASELINE_FORMAT || bundle.summary.probe_revision != PROBE_REVISION {
        return Err("基准版本不兼容，请使用当前版本重新采集，避免复用旧版探针缺陷".into());
    }
    if bundle.probes.is_empty() || bundle.probes.len() > MAX_PROBES { return Err("基准探针数量不合法".into()); }
    bundle.summary.sampling.validate()?;
    let mut ids = HashSet::new();
    for record in &mut bundle.probes {
        let p = &record.probe;
        let expected = match p.rubric {
            ProbeRubric::StylometricProfile | ProbeRubric::TieBreakerChoice {..} => (1,ProbeDimension::LexicalStyle),
            ProbeRubric::LogprobsBranching => (2,ProbeDimension::LogprobsDist),
            ProbeRubric::TokenizerCalibration {..} | ProbeRubric::BpeBoundaryExact {..} | ProbeRubric::SystemPromptSniffer {..} => (1,ProbeDimension::TokenizerWrapper),
            ProbeRubric::ThinkingVerification {..} => (2,ProbeDimension::ThinkingChain),
            ProbeRubric::CapabilityExact {..} | ProbeRubric::NativeToolCall {..} => (2,ProbeDimension::CapabilityTool),
            ProbeRubric::LongContextNeedles {..} | ProbeRubric::SyntheticVisionCount {..} => (3,ProbeDimension::LongContextVision),
        };
        if p.probe_id.is_empty() || p.probe_id.len() > 128 || !ids.insert(p.probe_id.clone())
            || (p.stage,p.dimension) != expected || p.user_prompt.is_empty() || p.user_prompt.len() > MAX_PROMPT_BYTES
            || !p.temperature.is_finite() || !(0.0..=2.0).contains(&p.temperature)
            || !(1..=32768).contains(&p.max_tokens) || p.title.len() > 512 {
            return Err("基准包含重复 ID、异常探针参数或不匹配的阶段与维度".into());
        }
        if !can_record(p,&record.official_primary) || record.official_primary.text.len() > MAX_TRACE_BYTES {
            return Err("基准包含失败或空白的官方响应，请重新采集".into());
        }
        let plan=p.execution.as_ref().ok_or("基准缺少实际采样参数，请重新采集")?;
        if p.dimension==ProbeDimension::LogprobsDist && (!p.request_logprobs || !p.tools.is_empty()
            || p.thinking_budget.is_some() || p.temperature!=crate::scoring::probability::TEMPERATURE
            || plan.reasoning_mode!=crate::execution::ReasoningMode::Disabled) {
            return Err("D2 基准缺少受控的非思考概率采样条件，请重新采集".into());
        }
        if plan.sampling!=bundle.summary.sampling || plan.output_tokens<plan.sampling.initial_output_tokens
            || plan.output_tokens<crate::execution::required_output(p,plan.reasoning_mode)
            || plan.output_tokens>plan.sampling.max_output_tokens || record.official_primary.diagnostics.request.plan.as_ref()!=Some(plan)
            || crate::diagnostics::temperature(&record.official_primary).is_some_and(|t|t!=p.temperature)
            || record.official_primary.usage.output_tokens.is_some_and(|n|n>plan.output_tokens) {
            return Err("基准的采样策略、实际预算或参数记录不一致，请重新采集".into());
        }
        if p.is_self_cal_anchor {
            let secondary = record.official_secondary.as_ref().filter(|t| can_record(p,t)).ok_or("基准缺少有效的第二次自洽采样")?;
            if (record.official_primary.is_usable() && secondary.is_usable() && !crate::diagnostics::comparable(&record.official_primary,secondary))
                || secondary.diagnostics.request.plan.as_ref().is_some_and(|p|p.sampling!=plan.sampling)
                || secondary.usage.output_tokens.is_some_and(|n|n>plan.output_tokens) {return Err("基准自洽校准的两次采样条件不一致".into());}
            record.self_similarity = Some(compare_trace_pair(p, &record.official_primary, secondary).raw_similarity);
        } else { record.self_similarity = None; }
    }
    for (index,dimension) in ProbeDimension::all().iter().enumerate() {
        let required = bundle.summary.tier.probe_counts()[index];
        let count = bundle.probes.iter().filter(|r| r.probe.dimension == *dimension && r.probe.image_png_base64.is_none()).count();
        if count < required { return Err(format!("基准缺少 {} 档所需的 {} 探针",bundle.summary.tier.display_name(),dimension.code())); }
    }
    let vision_count = bundle.probes.iter().filter(|r| r.probe.image_png_base64.is_some()).count();
    if bundle.probes.iter().filter(|r|r.probe.dimension==ProbeDimension::LogprobsDist && r.probe.is_self_cal_anchor).count()!=crate::scoring::probability::ANCHORS {
        return Err("D2 基准必须包含三个独立的官方重复采样锚点".into());
    }
    if bundle.summary.enable_vision && vision_count < bundle.summary.tier.vision_count() {
        return Err("基准的视觉标记与实际探针不一致".into());
    }
    bundle.summary.probe_count = bundle.probes.len();
    bundle.summary.self_baselines = compute_self_baselines(&bundle.probes);
    bundle.summary.supports_logprobs = bundle.probes.iter().any(|r| !r.official_primary.logprobs.is_empty());
    bundle.summary.supports_native_thinking = bundle.probes.iter().any(|r| r.official_primary.has_native_thinking_block);
    Ok(())
}

pub fn select_records(mut bundle: PortableBaselineBundle, tier: AuditTier, vision: bool, strategy: BaselineReuseStrategy) -> Result<Vec<BaselineProbeRecord>,String> {
    validate_bundle(&mut bundle)?;
    if tier.probe_counts().iter().sum::<usize>() > bundle.summary.tier.probe_counts().iter().sum::<usize>() {
        return Err("所选基准采样档位不足，请先录制相同或更高档位的基准".into());
    }
    if vision && !bundle.summary.enable_vision { return Err("所选基准不含视觉探针，请重新采集含视觉的基准".into()); }
    let mut selected = Vec::new();
    for (index,dimension) in ProbeDimension::all().iter().enumerate() {
        for is_vision in [false,true] {
            let quota = if is_vision { if vision && *dimension == ProbeDimension::LongContextVision { tier.vision_count() } else { 0 } }
                else { tier.probe_counts()[index] };
            let mut group: Vec<_> = bundle.probes.iter().filter(|r| r.probe.dimension == *dimension && r.probe.image_png_base64.is_some() == is_vision).cloned().collect();
            if strategy == BaselineReuseStrategy::PoolSample { group.shuffle(&mut rand::thread_rng()); }
            // 保留实测自洽锚点，再在该维度内抽样，确保降档仍具有完整维度。
            group.sort_by_key(|r| !r.probe.is_self_cal_anchor);
            if group.len() < quota { return Err("基准样本不足，无法满足指定测试范围".into()); }
            selected.extend(group.into_iter().take(quota));
        }
    }
    Ok(selected)
}
