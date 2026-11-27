use crate::{diagnostics::{temperature,FailureKind},models::{CanonicalTrace,ProbeComparisonItem,ProbeDimension}};

#[derive(PartialEq)]
enum RequestStatus {Completed,Incomparable,Failed,Unknown}

fn request_status(trace:&CanonicalTrace)->RequestStatus {
    let completed=matches!(trace.finish_reason.as_deref(),Some("stop"|"end_turn"|"tool_calls"|"function_call"|"stop_sequence"|"completed"|"STOP"));
    if trace.diagnostics.http_status.is_some_and(|s|!(200..300).contains(&s)) {return RequestStatus::Failed;}
    if trace.diagnostics.failure_kind==Some(FailureKind::ParameterMismatch)&&completed {return RequestStatus::Incomparable;}
    if trace.error.is_some() || trace.diagnostics.failure_kind.is_some() {return RequestStatus::Failed;}
    if completed {RequestStatus::Completed} else {RequestStatus::Unknown}
}

pub fn request_label(trace:&CanonicalTrace)->&'static str {
    match request_status(trace) {RequestStatus::Completed=>"请求已完成",RequestStatus::Incomparable=>"请求已完成，样本不可比",
        RequestStatus::Failed=>"请求未成功完成",RequestStatus::Unknown=>"请求完成状态未确认"}
}

pub fn score_available(item:&ProbeComparisonItem)->bool {
    item.official_trace.is_usable()&&item.suspect_trace.is_usable()
        && request_status(&item.official_trace)==RequestStatus::Completed && request_status(&item.suspect_trace)==RequestStatus::Completed
        && (item.dimension!=ProbeDimension::LogprobsDist||!item.official_trace.logprobs.is_empty()&&!item.suspect_trace.logprobs.is_empty())
}

pub fn score_label(item:&ProbeComparisonItem)->String {
    if score_available(item) {format!("{:.1}%",item.calibrated_similarity)} else {"未评分".into()}
}

pub fn comparison_label(item:&ProbeComparisonItem)->&'static str {
    if [&item.official_trace,&item.suspect_trace].iter().any(|trace|trace.diagnostics.failure_kind==Some(FailureKind::ParameterMismatch)) {return "采样条件不一致，未评分";}
    if request_status(&item.official_trace)!=RequestStatus::Completed || request_status(&item.suspect_trace)!=RequestStatus::Completed {return "采样未完成，无法比较";}
    if !item.official_trace.is_usable() || !item.suspect_trace.is_usable() {return "没有有效回答，未评分";}
    if !score_available(item) {return "概率证据不足，未评分";}
    if item.anomaly_tags.iter().any(|tag|tag=="TIE_BREAKER_DIVERGED") {"选择偏好不同"} else {"请结合回答内容与相似度判断"}
}

pub fn display_title(item:&ProbeComparisonItem)->String {
    if item.probe_id.contains("-TIE-") {item.title.replacen("T=0 平局决断与格式微指纹","等优先级选择与格式比较",1)} else {item.title.clone()}
}

pub fn display_note(item:&ProbeComparisonItem)->String {
    if !item.probe_id.contains("-TIE-") {return item.forensic_note.clone();}
    // 旧版报告的参数声明和调试格式只在展示时修正，原始报告与评分保持可追溯。
    let note=item.forensic_note.replacen("T=0 平局默认决策对比","选择偏好比较",1).replace("Some(\"","").replace("\")","");
    let sampling=if temperature(&item.official_trace)==Some(0.0)&&temperature(&item.suspect_trace)==Some(0.0) {"两端请求均发送 temperature=0"} else {"未确认两端以 temperature=0 采样"};
    format!("{note}。{sampling}；单次选择差异不能单独证明模型身份。")
}
