import React from "react";
import type {AuditReport,ScoringStatus} from "../types";
import {normalizeReportEvidence,SCORING_REVISION} from "../lib/reportPresentation";

const REASONS:Record<Exclude<ScoringStatus,"scored">,string>={parameter_mismatch:"采样条件不一致",request_failed:"请求未完成",empty_response:"回答为空",missing_logprobs:"缺少概率数据",invalid_logprobs:"概率证据不可比",missing_calibration:"缺少有效自洽校准"};

export function EvidenceSummaryPanel({report}:{report:AuditReport}) {
  const summary=report.evidence_summary??normalizeReportEvidence(report).evidence_summary!;
  const legacy=(report.scoring_revision??0)<SCORING_REVISION;
  return <section aria-label="评分证据范围" className="rounded-2xl border border-slate-700 bg-slate-900/90 p-5 space-y-3">
    <div className="flex flex-wrap items-center justify-between gap-3">
      <h2 className="text-sm font-semibold text-slate-100">实际评分范围</h2>
      <span className="text-xs text-slate-400">共执行 {summary.total} 条 · 未评分 {summary.total-summary.scored} 条</span>
    </div>
    <div className="text-xl font-semibold text-slate-100">可评分 {summary.scored} / {summary.total}</div>
    <div className="flex flex-wrap gap-2 text-xs text-amber-200">
      {(Object.keys(REASONS) as Array<keyof typeof REASONS>).filter(key=>summary[key]>0).map(key=><span key={key} className="rounded-lg border border-amber-500/20 bg-amber-500/5 px-3 py-1.5">{REASONS[key]}：{summary[key]} 条</span>)}
    </div>
    <p className="text-xs leading-relaxed text-slate-400">{legacy?"历史统计未按当前规则重算。旧版 D2 未验证答案概率对齐和官方重复性，其分数及受其影响的综合结论不可靠。请重新采集官方基准并测试待测端。":"仅可评分样本进入总分、置信区间和聚类；请求完成不代表满足评分条件。"}</p>
  </section>;
}
