import type {AuditReport,CanonicalTrace,EvidenceSummary,ProbeComparisonItem,ScoringStatus} from "../types";

export const SCORING_REVISION=4;
export const formatDelta=(value:number)=>`${value>0?"+":""}${value.toFixed(1)} 个百分点`;
export const ALIGNED_PROBABILITY_REVISION=2;
export const historyLabel=(revision=0)=>revision<ALIGNED_PROBABILITY_REVISION?"旧版报告 · D2 不可靠":"旧版报告 · 未重算";

export const LOW_SIMILARITY_THRESHOLD=75;
export const HIGH_SIMILARITY_THRESHOLD=92.5;
const COMPLETED_REASONS=new Set(["stop","end_turn","tool_calls","function_call","stop_sequence","completed","STOP"]);
const LABELS:Record<string,string>={REFERENCE_FORMAT_MISMATCH:"官方格式未达标",CHOICE_UNCLEAR:"未提取到唯一选择",REFERENCE_INCORRECT:"官方未通过",COUNT_MISMATCH:"计数或标记错误",REASONING_MISMATCH:"推理结果未通过",TOOL_ARGUMENT_MISMATCH:"工具调用不符合要求",TIE_BREAKER_DIVERGED:"选择偏好不同",REQUEST_ERROR:"采样未完成",FAKE_LOGPROBS:"概率数据不合法",HIGH_LOGPROBS_DRIFT:"概率分布差异",INPUT_TOKEN_MISMATCH:"输入计量差异",BPE_BOUNDARY_MISMATCH:"分词边界差异",VERBOSITY_SUPPRESSED:"待测格式或篇幅未达标",FAKED_THINK_TAG:"文本内嵌思考标签",CAPABILITY_CLIFF_DROP:"任务结果差异",NATIVE_TOOL_MISSING:"缺少原生工具调用",LONG_CONTEXT_TRUNCATED:"凭证或求和未通过",VISION_MISMATCH:"视觉任务结果差异",PSEUDO_STREAM:"响应批次较少"};
export const anomalyLabel=(code:string)=>LABELS[code]??code;

function requestStatus(trace:CanonicalTrace):"completed"|"incomparable"|"failed"|"unknown" {
  const completed=COMPLETED_REASONS.has(trace.finish_reason??"");
  const status=trace.diagnostics?.http_status;
  if(status!=null&&(status<200||status>=300))return "failed";
  if(trace.diagnostics?.failure_kind==="parameter_mismatch"&&completed)return "incomparable";
  if(trace.error||trace.diagnostics?.failure_kind)return "failed";
  return completed?"completed":"unknown";
}

export const requestCompleted=(trace:CanonicalTrace)=>requestStatus(trace)==="completed";
export function requestExecutionLabel(trace:CanonicalTrace):string {
  return {completed:"请求已完成",incomparable:"请求已完成，样本不可比",failed:"请求未成功完成",unknown:"请求完成状态未确认"}[requestStatus(trace)];
}

function hasAnswer(trace:CanonicalTrace):boolean {
  return Boolean(trace.text.trim())||trace.tool_calls.some(call=>call.name.trim()&&call.arguments_json&&typeof call.arguments_json==="object"&&!Array.isArray(call.arguments_json));
}

export function isScoredProbe(item:ProbeComparisonItem):boolean {
  return scoringStatus(item)==="scored";
}

export function scoringStatus(item:ProbeComparisonItem):ScoringStatus {
  const traces=[item.official_trace,item.suspect_trace];
  if(traces.some(t=>t.diagnostics?.failure_kind==="parameter_mismatch"))return "parameter_mismatch";
  if(traces.some(t=>!requestCompleted(t)))return "request_failed";
  if(traces.some(t=>!hasAnswer(t)))return "empty_response";
  if(item.dimension==="logprobs_dist"){
    if(traces.some(t=>t.diagnostics?.logprobs?.malformed))return "invalid_logprobs";
    if(traces.some(t=>!t.logprobs.length))return "missing_logprobs";
  }
  return item.scoring_status??"scored";
}

export function normalizeReportEvidence(report:AuditReport):AuditReport {
  const notRun=report.evidence_summary?.not_run??0;
  const summary:EvidenceSummary={not_run:notRun,total:report.probe_items.length+notRun,scored:0,request_failed:0,parameter_mismatch:0,empty_response:0,missing_logprobs:0,invalid_logprobs:0,missing_calibration:0};
  const items=report.probe_items.map(item=>{
    let status=scoringStatus(item);
    if ((report.scoring_revision??0)<ALIGNED_PROBABILITY_REVISION && item.dimension==="logprobs_dist" && status==="scored") status="invalid_logprobs";
    if(status==="scored"&&!item.scoring_status&&!(report.dimension_scores.find(d=>d.dimension===item.dimension)?.official_self_baseline))status="missing_calibration";
    summary[status]++;
    return {...item,scoring_status:status};
  });
  return {...report,probe_items:items,evidence_summary:summary};
}

export function visibleReportAlerts(report:AuditReport) {
  return report.red_line_alerts.filter(alert=>(report.scoring_revision??0)>=SCORING_REVISION||alert.code!=="PARTIAL_EVIDENCE");
}

export function comparisonPresentation(item:ProbeComparisonItem):{label:string;tone:"error"|"difference"|"neutral"} {
  const status=scoringStatus(item);
  if(status!=="scored")return {label:{parameter_mismatch:"采样条件不一致，未评分",request_failed:"采样未完成，无法比较",empty_response:"没有有效回答，未评分",missing_logprobs:"概率证据不足，未评分",invalid_logprobs:"概率证据不可比，未评分",missing_calibration:"缺少有效自洽校准，未评分"}[status],tone:status==="request_failed"?"error":"neutral"};
  if(item.anomaly_tags.includes("CHOICE_UNCLEAR"))return {label:"选择不明确",tone:"neutral"};
  if(item.anomaly_tags.includes("TIE_BREAKER_DIVERGED"))return {label:"选择偏好不同",tone:"difference"};
  if(item.official_correct!=null && item.suspect_correct!=null){
    if(item.official_correct&&item.suspect_correct)return {label:"两端均通过",tone:"neutral"};
    if(!item.official_correct&&!item.suspect_correct)return {label:"两端均未通过",tone:"difference"};
    return {label:item.official_correct?"官方通过，待测未通过":"官方未通过，待测通过",tone:"difference"};
  }
  return item.calibrated_similarity<LOW_SIMILARITY_THRESHOLD
    ?{label:"回答存在差异",tone:"difference"}:{label:"未标记明显差异",tone:"neutral"};
}

export function probeDisplayTitle(item:ProbeComparisonItem):string {
  return item.probe_id.includes("-TIE-")?item.title.replace(/^T=0 平局决断与格式微指纹/,"等优先级选择与格式比较"):item.title;
}

export function probeDisplayNote(item:ProbeComparisonItem):string {
  if(item.scoring_note)return item.scoring_note;
  if(!item.probe_id.includes("-TIE-"))return item.forensic_note;
  const fixed=[item.official_trace,item.suspect_trace].every(trace=>{
    const parameters=trace.diagnostics?.request.parameters as {temperature?:number;generationConfig?:{temperature?:number}}|undefined;
    return (parameters?.temperature??parameters?.generationConfig?.temperature)===0;
  });
  // 兼容历史报告的描述，不改写原始响应或原有分数。
  const note=item.forensic_note.replace(/^T=0 平局默认决策对比/,"选择偏好比较").replace(/Some\("([^"]+)"\)/g,"$1");
  return `${note}。${fixed?"两端请求均发送 temperature=0":"未确认两端以 temperature=0 采样"}；单次选择差异不能单独证明模型身份。`;
}
