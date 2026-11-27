use serde::{Deserialize,Serialize};
use serde_json::Value;
use crate::execution::ExecutionPlan;
use crate::models::{CanonicalTrace,StreamTiming,TokenUsage};

#[derive(Debug,Clone,Copy,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="snake_case")]
pub enum FailureKind { BudgetExhausted, Http, RateLimited, Network, Upstream, Protocol, ContentFiltered, EmptyResponse, ParameterMismatch, CredentialsReflected }

impl FailureKind {
    pub fn title(self)-> &'static str {match self {
        Self::BudgetExhausted=>"总输出预算耗尽",Self::Http=>"HTTP 请求被拒绝",Self::RateLimited=>"上游限流或过载",
        Self::Network=>"网络连接或读取失败",Self::Upstream=>"上游执行失败",Self::Protocol=>"响应协议不完整",
        Self::ContentFiltered=>"输出被内容策略拦截",Self::EmptyResponse=>"响应没有有效答案",
        Self::ParameterMismatch=>"采样参数不一致或未生效",Self::CredentialsReflected=>"响应回显凭据，载荷已丢弃",
    }}
}

#[derive(Debug,Clone,Default,Serialize,Deserialize)]
pub struct RequestSnapshot {
    pub plan: Option<ExecutionPlan>,
    pub parameters: Value,
}

#[derive(Debug,Clone,Default,Serialize,Deserialize)]
pub struct AttemptDiagnostic {
    pub logprobs: Option<LogprobsDiagnostics>,
    pub request: RequestSnapshot,
    pub failure_kind: Option<FailureKind>,
    pub http_status: Option<u16>,
    pub terminal_event: Option<String>,
    pub termination_reason: Option<String>,
    pub usage: TokenUsage,
    pub timing: StreamTiming,
}

#[derive(Debug,Clone,Default,Serialize,Deserialize)]
#[serde(default)]
pub struct TraceDiagnostics {
    pub logprobs: Option<LogprobsDiagnostics>,
    pub request: RequestSnapshot,
    pub failure_kind: Option<FailureKind>,
    pub http_status: Option<u16>,
    pub terminal_event: Option<String>,
    pub termination_reason: Option<String>,
    pub attempts: Vec<AttemptDiagnostic>,
}

#[derive(Debug,Clone,Default,Serialize,Deserialize)]
#[serde(default)]
pub struct LogprobsDiagnostics {
    pub requested:bool,
    pub parsed_tokens:usize,
    pub malformed:bool,
    pub observed_tokens:std::collections::BTreeMap<String,usize>,
}

pub fn snapshot(body:&Value,plan:ExecutionPlan)->RequestSnapshot {
    // 只保存程序构造的采样控制参数，排除密钥、请求正文、图像、模型名及任意上游错误正文。
    let keys=["max_tokens","max_completion_tokens","max_output_tokens","temperature","logprobs","top_logprobs","include","stream_options","reasoning_effort","reasoning","thinking","output_config","generationConfig"];
    RequestSnapshot {plan:Some(plan),parameters:Value::Object(keys.iter().filter_map(|key|body.get(*key).map(|value|((*key).into(),value.clone()))).collect())}
}

pub fn set_failure(trace:&mut CanonicalTrace,kind:FailureKind,reason:Option<&str>) {
    trace.diagnostics.failure_kind=Some(kind);
    if let Some(reason)=reason { trace.diagnostics.termination_reason=Some(safe_reason(reason)); }
    trace.error=Some(match kind {
        FailureKind::BudgetExhausted=>{
            let plan=trace.diagnostics.request.plan.as_ref();
            let advice=if plan.is_some_and(|p|p.budget_retry_mode==crate::execution::BudgetRetryMode::FixedReference) {
                "本次锁定基准预算，重试不会单边扩容；如仍需更大预算，请提高首次总输出预算并重新采集基准"
            } else {"部分响应已保留；请提高预算或调整两端思考模式"};
            format!("总输出预算耗尽（当前上限 {} Tokens）；{advice}",plan.map_or(0,|p|p.output_tokens))
        },
        _=>kind.title().into(),
    });
}

pub fn safe_reason(value:&str)->String {
    match value {
        "max_output_tokens"|"max_tokens"|"length"|"MAX_TOKENS"|"content_filter"|"SAFETY"|"RECITATION"|
        "rate_limit_exceeded"|"overloaded_error"|"invalid_api_key"|"invalid_request_error"|"unsupported_parameter"|
        "invalid_parameter"|"server_error"|"authentication_error"|"permission_error"|"unknown_error"=>value.into(),
        _=>"other".into(),
    }
}

pub fn terminal_failure(value:&Value)->Option<(FailureKind,String,String)> {
    let event=value.get("type").and_then(Value::as_str).unwrap_or_default();
    let reason=value.pointer("/response/incomplete_details/reason").or_else(||value.pointer("/error/code"))
        .or_else(||value.pointer("/error/type")).or_else(||value.pointer("/response/error/code")).and_then(Value::as_str).unwrap_or("unknown_error");
    let failed=value.get("error").is_some_and(|e|!e.is_null())||matches!(event,"error"|"response.failed"|"response.incomplete");
    if !failed {return None;}
    let kind=match reason {"max_output_tokens"|"max_tokens"|"length"=>FailureKind::BudgetExhausted,
        "content_filter"=>FailureKind::ContentFiltered,"rate_limit_exceeded"|"overloaded_error"=>FailureKind::RateLimited,_=>FailureKind::Upstream};
    Some((kind,if matches!(event,"error"|"response.failed"|"response.incomplete") {event.into()} else {"error".into()},safe_reason(reason)))
}

pub fn temperature(trace:&CanonicalTrace)->Option<f64> {
    trace.diagnostics.request.parameters.get("temperature")
        .or_else(||trace.diagnostics.request.parameters.pointer("/generationConfig/temperature")).and_then(Value::as_f64)
}

pub fn comparable(a:&CanonicalTrace,b:&CanonicalTrace)->bool {
    match (&a.diagnostics.request.plan,&b.diagnostics.request.plan) {
        (Some(x),Some(y))=>x.output_tokens==y.output_tokens && x.reasoning_mode==y.reasoning_mode
            && x.sampling.reasoning_effort==y.sampling.reasoning_effort && temperature(a)==temperature(b),
        (None,None)=>true,
        _=>false,
    }
}

pub fn enforce_comparable(reference:&CanonicalTrace,trace:&mut CanonicalTrace) {
    if trace.is_usable() && !comparable(reference,trace) {
        let explanation=comparison_mismatch(reference,trace);
        set_failure(trace,FailureKind::ParameterMismatch,None);trace.error=Some(explanation);
    }
}

pub fn comparison_mismatch(reference:&CanonicalTrace,trace:&CanonicalTrace)->String {
    let (Some(a),Some(b))=(&reference.diagnostics.request.plan,&trace.diagnostics.request.plan) else {return "缺少一端的实际采样参数记录，无法确认对照条件。".into();};
    let mut differences=Vec::new();
    if a.output_tokens!=b.output_tokens {differences.push(format!("总输出预算：官方 {}，待测 {}",a.output_tokens,b.output_tokens));}
    if a.reasoning_mode!=b.reasoning_mode {differences.push(format!("思考模式：官方 {:?}，待测 {:?}",a.reasoning_mode,b.reasoning_mode));}
    if a.sampling.reasoning_effort!=b.sampling.reasoning_effort {differences.push(format!("思考强度：官方 {}，待测 {}",a.sampling.reasoning_effort.as_str(),b.sampling.reasoning_effort.as_str()));}
    if temperature(reference)!=temperature(trace) {
        let value=|trace:&CanonicalTrace|temperature(trace).map_or_else(||"未发送".into(),|v|v.to_string());
        differences.push(format!("温度：官方 {}，待测 {}",value(reference),value(trace)));
    }
    for (side,response,plan) in [("官方",reference,a),("待测",trace,b)] {
        if let Some(output)=response.usage.output_tokens.filter(|n|*n>plan.output_tokens) {
            differences.push(format!("{side}上游返回 output_tokens={output}，超过请求上限 {}，需核对参数生效情况或计量",plan.output_tokens));
        }
        if plan.reasoning_mode==crate::execution::ReasoningMode::Disabled
            && (response.usage.reasoning_tokens.unwrap_or(0)>0||response.thinking_text.as_ref().is_some_and(|text|!text.is_empty())) {
            differences.push(format!("{side}请求已关闭思考，但响应仍含思考文本或思考 Token 计量"));
        }
    }
    if differences.is_empty() {trace.error.as_ref().or(reference.error.as_ref()).cloned().unwrap_or_else(||"采样参数不一致或上游未遵守请求设置。".into())}
    else {format!("采样条件不一致：{}。已排除本条评分。",differences.join("；"))}
}

pub fn failure_alerts(items:&[crate::models::ProbeComparisonItem])->Vec<crate::models::RedLineAlert> {
    use crate::models::RedLineAlert;
    let mut groups=std::collections::BTreeMap::<String,(String,usize)>::new();
    for item in items.iter().filter(|item|item.suspect_trace.error.is_some()) {
        let kind=item.suspect_trace.diagnostics.failure_kind;
        let code=kind.and_then(|k|serde_json::to_value(k).ok()).and_then(|v|v.as_str().map(str::to_owned)).unwrap_or_else(||"unclassified".into());
        let group=groups.entry(code).or_insert_with(||(kind.map_or("未分类采样错误",FailureKind::title).into(),0));
        group.1+=1;
    }
    groups.into_iter().map(|(code,(title,count))|RedLineAlert {
        code:format!("SAMPLING_{}",code.to_uppercase()),severity:"warning".into(),title,
        evidence:format!("{count}/{} 条探针因此未参与评分。展开探针可查看终止原因、总输出预算、用量及重试记录；该问题不能作为模型身份或能力缺失的证据。",items.len()),
    }).collect()
}
