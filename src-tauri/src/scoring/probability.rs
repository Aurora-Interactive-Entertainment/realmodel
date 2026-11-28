use crate::{diagnostics::temperature, execution::ReasoningMode, models::CanonicalTrace};

pub const ANCHORS: usize = 3;
pub const MIN_REPEATABILITY: f64 = 0.90;
pub const TEMPERATURE: f64 = 1.0;

/// 同一题的第一个答案位置使用相同的三个事件：A、B、其余所有 token。
/// 未进入 Top-K 的标签概率未知，不能以零补齐，也不能从思考串中截取答案。
pub fn distribution(trace: &CanonicalTrace) -> Result<[f64; 3], &'static str> {
    let request = &trace.diagnostics.request;
    let params = &request.parameters;
    let top_k = params.get("top_logprobs").or_else(||params.pointer("/generationConfig/logprobs"));
    if !top_k.and_then(|v| v.as_u64()).is_some_and(|k| k >= 2) {
        return Err("实际请求未确认要求两个标签的候选概率");
    }
    let disabled = params.pointer("/thinking/type").is_some_and(|v| v == "disabled")
        || params["reasoning_effort"] == "none"
        || params.pointer("/reasoning/effort").is_some_and(|v| v == "none")
        || params.pointer("/generationConfig/thinkingConfig/thinkingBudget").and_then(|v| v.as_i64()) == Some(0);
    if !disabled || !request.plan.as_ref().is_some_and(|p| p.reasoning_mode == ReasoningMode::Disabled && !p.omit_optional)
        || temperature(trace) != Some(TEMPERATURE) {
        return Err("实际请求未确认关闭思考并使用 D2 固定温度");
    }
    if trace.has_native_thinking_block || trace.has_faked_think_tag || trace.usage.reasoning_tokens.unwrap_or(0) > 0
        || trace.thinking_text.as_deref().is_some_and(|s| !s.is_empty()) {
        return Err("响应含思考证据，答案首 token 的生成条件不可比");
    }
    let [step] = trace.logprobs.as_slice() else { return Err("概率序列无法与单 token 答案逐项对齐"); };
    if !matches!(trace.text.as_str(), "A" | "B") || step.token != trace.text || !trace.tool_calls.is_empty() {
        return Err("概率 token 与要求的单字母答案不一致");
    }
    if trace.diagnostics.logprobs.as_ref().is_some_and(|p| p.malformed)
        || !super::verify_logprobs_authenticity(&trace.logprobs) {
        return Err("概率记录未通过合法性校验");
    }
    let label = |name| step.top_candidates.iter().find(|c| c.token == name)
        .map(|c| c.logprob.exp()).ok_or("Top-K 未同时报告 A 和 B 的概率");
    let (a, b) = (label("A")?, label("B")?);
    // 仅校正经合法性检查允许的浮点舍入误差。
    let scale = (a + b).max(1.0);
    Ok([a / scale, b / scale, (1.0 - a - b).max(0.0)])
}

pub fn js_divergence(p: [f64; 3], q: [f64; 3]) -> f64 {
    let term = |p: f64, m: f64| if p > 0.0 { p * (p / m).log2() } else { 0.0 };
    p.into_iter().zip(q).map(|(a,b)| {
        let m = (a+b)/2.0;
        (term(a,m)+term(b,m))/2.0
    }).sum::<f64>().clamp(0.0, 1.0)
}
