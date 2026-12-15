import React from "react";
import type {AuditReport,ScoringStatus} from "../types";
import {normalizeReportEvidence,SCORING_REVISION,ALIGNED_PROBABILITY_REVISION} from "../lib/reportPresentation";

const REASONS:Record<Exclude<ScoringStatus,"scored">,string>={parameter_mismatch:"采样条件不一致",request_failed:"请求未完成",empty_response:"回答为空",missing_logprobs:"缺少概率数据",invalid_logprobs:"概率证据不可比",missing_calibration:"缺少有效自洽校准"};

export function EvidenceSummaryPanel({report}:{report:AuditReport}) {
  const summary=report.evidence_summary??normalizeReportEvidence(report).evidence_summary!;
  const legacy=(report.scoring_revision??0)<SCORING_REVISION;
  return <section aria-label="评分证据范围" className="rounded-2xl border border-slate-700 bg-slate-900/90 p-5 space-y-3">
    <div className="flex flex-wrap items-center justify-between gap-3">
      <h2 className="text-sm font-semibold text-slate-100">实际评分范围</h2>
      <span className="text-xs text-slate-400">已执行 {report.probe_items.length} 条 · 未评分 {report.probe_items.length-summary.scored} 条</span>
    </div>
    <div className="text-xl font-semibold text-slate-100">可评分 {summary.scored} / {summary.total}</div>
    <div className="flex flex-wrap gap-2 text-xs text-amber-200">
      {!!summary.not_run&&<span className="rounded-lg border border-amber-500/20 px-3 py-1.5">未执行：{summary.not_run} 条</span>}
      {(Object.keys(REASONS) as Array<keyof typeof REASONS>).filter(key=>summary[key]>0).map(key=><span key={key} className="rounded-lg border border-amber-500/20 bg-amber-500/5 px-3 py-1.5">{REASONS[key]}：{summary[key]} 条</span>)}
    </div>
    <p className="text-xs leading-relaxed text-slate-400">{(report.scoring_revision??0)<ALIGNED_PROBABILITY_REVISION?"历史统计未按当前规则重算。旧版 D2 未验证答案概率对齐和官方重复性，其分数及受其影响的综合结论不可靠。请重新采集官方基准并测试待测端。" :legacy?"历史统计未按当前规则重算。旧版的权重和自洽计算方式与当前版本不同，不能横评。":"总体和每个计划维度均须达到 80%，每类任务都需有可评分样本。未达标时保留明细，暂停综合裁决。"}</p>
  </section>;
}
