use serde::{Deserialize,Serialize};
use crate::{diagnostics::{self,FailureKind},models::{AuditReport,CanonicalTrace,ProbeComparisonItem,ProbeDimension}};

pub const SCORING_REVISION:u32=1;

#[derive(Debug,Clone,Copy,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="snake_case")]
pub enum ScoringStatus {Scored,RequestFailed,ParameterMismatch,EmptyResponse,MissingLogprobs,InvalidLogprobs,MissingCalibration}

pub fn pair_status(dimension:ProbeDimension,reference:&CanonicalTrace,suspect:&CanonicalTrace)->ScoringStatus {
    let traces=[reference,suspect];
    if traces.iter().any(|t|t.diagnostics.failure_kind==Some(FailureKind::ParameterMismatch)) {return ScoringStatus::ParameterMismatch;}
    if traces.iter().any(|t|t.error.is_some()||t.diagnostics.failure_kind.is_some()
        ||t.diagnostics.http_status.is_some_and(|s|!(200..300).contains(&s))
        ||!matches!(t.finish_reason.as_deref(),Some("stop"|"end_turn"|"tool_calls"|"function_call"|"stop_sequence"|"completed"|"STOP"))) {return ScoringStatus::RequestFailed;}
    if traces.iter().any(|t|!t.is_usable()) {return ScoringStatus::EmptyResponse;}
    if !diagnostics::comparable(reference,suspect) {return ScoringStatus::ParameterMismatch;}
    if dimension==ProbeDimension::LogprobsDist {
        if traces.iter().any(|t|t.diagnostics.logprobs.as_ref().is_some_and(|p|p.malformed)) {return ScoringStatus::InvalidLogprobs;}
        if traces.iter().any(|t|t.logprobs.is_empty()) {return ScoringStatus::MissingLogprobs;}
        if traces.iter().any(|t|!crate::scoring::verify_logprobs_authenticity(&t.logprobs)) {return ScoringStatus::InvalidLogprobs;}
    }
    ScoringStatus::Scored
}

pub fn status(item:&ProbeComparisonItem)->ScoringStatus {
    let actual=pair_status(item.dimension,&item.official_trace,&item.suspect_trace);
    if actual!=ScoringStatus::Scored {actual} else {item.scoring_status.unwrap_or(ScoringStatus::Scored)}
}

pub fn is_scorable(item:&ProbeComparisonItem)->bool {status(item)==ScoringStatus::Scored}

pub fn assign_status(item:&mut ProbeComparisonItem,self_baseline:f64) {
    let actual=pair_status(item.dimension,&item.official_trace,&item.suspect_trace);
    item.scoring_status=Some(if actual==ScoringStatus::Scored&&(!self_baseline.is_finite()||self_baseline<=0.0) {ScoringStatus::MissingCalibration} else {actual});
    item.scoring_note=match item.scoring_status.unwrap() {
        ScoringStatus::Scored=>None,
        ScoringStatus::ParameterMismatch=>Some(diagnostics::comparison_mismatch(&item.official_trace,&item.suspect_trace)),
        ScoringStatus::MissingLogprobs=>Some(format!("原生概率记录：官方 {} 个 token，待测 {} 个 token。缺少至少一端的 Logprobs，不能计算概率分布相似度；不据此认定上游不支持该能力。",item.official_trace.logprobs.len(),item.suspect_trace.logprobs.len())),
        ScoringStatus::InvalidLogprobs=>Some("概率记录未通过合法性校验，已排除其评分与聚类，需核查上游返回或协议转换。".into()),
        ScoringStatus::MissingCalibration=>Some("该维度缺少有效的官方重复采样校准，不能计算校准分。".into()),
        ScoringStatus::EmptyResponse=>Some("至少一端没有有效正文或完整工具调用。".into()),
        ScoringStatus::RequestFailed=>Some(item.suspect_trace.error.as_ref().or(item.official_trace.error.as_ref()).cloned().unwrap_or_else(||"至少一端未确认正常完成，不能作为有效对照。".into())),
    };
}

#[derive(Debug,Clone,Default,Serialize,Deserialize)]
pub struct EvidenceSummary {
    pub total:usize,pub scored:usize,pub request_failed:usize,pub parameter_mismatch:usize,
    pub empty_response:usize,pub missing_logprobs:usize,pub invalid_logprobs:usize,pub missing_calibration:usize,
}

impl EvidenceSummary {
    pub fn from_items(items:&[ProbeComparisonItem])->Self {
        let mut result=Self {total:items.len(),..Default::default()};
        for item in items {
            let count=match status(item) {
                ScoringStatus::Scored=>&mut result.scored,ScoringStatus::RequestFailed=>&mut result.request_failed,
                ScoringStatus::ParameterMismatch=>&mut result.parameter_mismatch,ScoringStatus::EmptyResponse=>&mut result.empty_response,
                ScoringStatus::MissingLogprobs=>&mut result.missing_logprobs,ScoringStatus::InvalidLogprobs=>&mut result.invalid_logprobs,
                ScoringStatus::MissingCalibration=>&mut result.missing_calibration,
            };*count+=1;
        }
        result
    }
    pub fn description(&self)->String {
        let reasons=[("请求未完成",self.request_failed),("参数不一致",self.parameter_mismatch),("回答为空",self.empty_response),
            ("缺少概率数据",self.missing_logprobs),("概率数据不合法",self.invalid_logprobs),("缺少有效自洽校准",self.missing_calibration)];
        let details=reasons.into_iter().filter(|(_,n)|*n>0).map(|(name,n)|format!("{name} {n} 条")).collect::<Vec<_>>().join("；");
        format!("实际可评分 {}/{} 条{}{}。",self.scored,self.total,if details.is_empty() {""} else {"；"},details)
    }
}

/// 读取历史报告时只核验证据资格；不篡改原始统计版本、响应或分数。
pub fn annotate_report(report:&mut AuditReport) {
    for item in &mut report.probe_items {
        let baseline=report.dimension_scores.iter().find(|d|d.dimension==item.dimension).map_or(0.0,|d|d.official_self_baseline);
        assign_status(item,baseline);
    }
    report.evidence_summary=EvidenceSummary::from_items(&report.probe_items);
}
