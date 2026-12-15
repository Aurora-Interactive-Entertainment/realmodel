use crate::{diagnostics::{temperature,FailureKind},models::{CanonicalTrace,ProbeComparisonItem}};

pub fn legacy_statistics(report:&crate::models::AuditReport)->bool {report.scoring_revision<crate::evidence::SCORING_REVISION}

pub fn visible_alerts(report:&crate::models::AuditReport)->impl Iterator<Item=&crate::models::RedLineAlert> {
    report.red_line_alerts.iter().filter(move |a|!legacy_statistics(report)||a.code!="PARTIAL_EVIDENCE")
}

pub fn clustering_note(report:&crate::models::AuditReport)->&str {
    if legacy_statistics(report) {"历史聚类未按当前证据资格重算，不作为当前规则下的结论展示。"} else {&report.dilution.summary}
}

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
    crate::evidence::is_scorable(item)
}

pub fn score_label(item:&ProbeComparisonItem)->String {
    if score_available(item) {format!("{:.1}%",item.calibrated_similarity)} else {"未评分".into()}
}

pub fn comparison_label(item:&ProbeComparisonItem)->&'static str {
    use crate::evidence::ScoringStatus;
    match crate::evidence::status(item) {
        ScoringStatus::ParameterMismatch=>return "采样条件不一致，未评分",
        ScoringStatus::RequestFailed=>return "采样未完成，无法比较",
        ScoringStatus::EmptyResponse=>return "没有有效回答，未评分",
        ScoringStatus::MissingLogprobs=>return "概率证据不足，未评分",
        ScoringStatus::InvalidLogprobs=>return "概率证据不可比，未评分",
        ScoringStatus::MissingCalibration=>return "缺少有效自洽校准，未评分",
        ScoringStatus::Scored=>{}
    }
    match (item.official_correct,item.suspect_correct) {
        (Some(true),Some(true))=>"两端均通过",
        (Some(true),Some(false))=>"官方通过，待测未通过",
        (Some(false),Some(true))=>"官方未通过，待测通过",
        (Some(false),Some(false))=>"两端均未通过",
        _ if item.anomaly_tags.iter().any(|tag|tag=="CHOICE_UNCLEAR")=>"选择不明确",
        _ if item.anomaly_tags.iter().any(|tag|tag=="TIE_BREAKER_DIVERGED")=>"选择偏好不同",
        _=>"请结合回答内容与相似度判断",
    }
}

pub fn display_title(item:&ProbeComparisonItem)->String {
    if item.probe_id.contains("-TIE-") {item.title.replacen("T=0 平局决断与格式微指纹","等优先级选择与格式比较",1)} else {item.title.clone()}
}

pub fn display_note(item:&ProbeComparisonItem)->String {
    if let Some(note)=&item.scoring_note {return note.clone();}
    if !item.probe_id.contains("-TIE-") {return item.forensic_note.clone();}
    // 旧版报告的参数声明和调试格式只在展示时修正，原始报告与评分保持可追溯。
    let note=item.forensic_note.replacen("T=0 平局默认决策对比","选择偏好比较",1).replace("Some(\"","").replace("\")","");
    let sampling=if temperature(&item.official_trace)==Some(0.0)&&temperature(&item.suspect_trace)==Some(0.0) {"两端请求均发送 temperature=0"} else {"未确认两端以 temperature=0 采样"};
    format!("{note}。{sampling}；单次选择差异不能单独证明模型身份。")
}
