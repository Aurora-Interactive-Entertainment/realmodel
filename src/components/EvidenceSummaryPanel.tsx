import React from "react";
import type {AuditReport,ScoringStatus} from "../types";
import {formatDelta,normalizeReportEvidence,SCORING_REVISION,ALIGNED_PROBABILITY_REVISION} from "../lib/reportPresentation";

const REASONS:Record<Exclude<ScoringStatus,"scored">,string>={parameter_mismatch:"采样条件不一致",request_failed:"请求未完成",empty_response:"回答为空",missing_logprobs:"缺少概率数据",invalid_logprobs:"概率证据不可比",missing_calibration:"缺少有效自洽校准"};

export function EvidenceSummaryPanel({report}:{report:AuditReport}) {
  const summary=report.evidence_summary??normalizeReportEvidence(report).evidence_summary!;
  const performance=report.performance;
  const legacy=(report.scoring_revision??0)<SCORING_REVISION;
  return <section aria-label="评分证据范围" className="rounded-2xl border border-slate-700 bg-slate-900/90 p-5 space-y-3">
    <div className="flex flex-wrap items-center justify-between gap-3">
      <h2 className="text-sm font-semibold text-slate-100">实际评分范围</h2>
      <span className="text-xs text-slate-400">已执行 {report.probe_items.length} 条 · 未评分 {report.probe_items.length-summary.scored} 条</span>
    </div>
    <div className="text-xl font-semibold text-slate-100">可评分 {summary.scored} / {summary.total}</div>
    {!legacy && report.observed_behavior && <div className="text-sm text-slate-300 tabular-nums">
      有效样本行为分 {report.observed_behavior.observed.toFixed(2)}% · 缺失项按最低和最高分计算，完整计划的可能范围为 {report.observed_behavior.minimum.toFixed(2)}% 至 {report.observed_behavior.maximum.toFixed(2)}%
    </div>}
    <div className="flex flex-wrap gap-2 text-xs text-amber-200">
      {!!summary.not_run&&<span className="rounded-lg border border-amber-500/20 px-3 py-1.5">未执行：{summary.not_run} 条</span>}
      {(Object.keys(REASONS) as Array<keyof typeof REASONS>).filter(key=>summary[key]>0).map(key=><span key={key} className="rounded-lg border border-amber-500/20 bg-amber-500/5 px-3 py-1.5">{REASONS[key]}：{summary[key]} 条</span>)}
    </div>
    <p className="text-xs leading-relaxed text-slate-400">{(report.scoring_revision??0)<ALIGNED_PROBABILITY_REVISION?"历史统计未按当前规则重算。旧版 D2 未验证答案概率对齐和官方重复性，其分数及受其影响的综合结论不可靠。请重新采集官方基准并测试待测端。" :legacy?"历史统计未按当前规则重算。旧版行为分与正确率的计算口径不同，不能横评。":"总体、各维度及题型均需覆盖 80%。确定题的官方锚点须逐个复现相同结果，风格与偏好各自的重复均值须达到 50%，D2 三个锚点须分别达到 90%。缺失项可能改变裁决时保留有效样本分，暂停裁决。"}</p>
    {!legacy && performance && performance.evaluated>0 && (
      <div className="border-t border-slate-700 pt-4">
        <h3 className="text-sm font-semibold text-slate-100">确定题正确率与能力差异</h3>
        <div className="grid gap-4 sm:grid-cols-3 mt-3 text-xs text-slate-400 tabular-nums">
          {([["官方正确率",performance.official_correct],["待测正确率",performance.suspect_correct]] as const).map(([label,n])=>(
            <div key={label}>{label} · {n}/{performance.evaluated}
              <p className="mt-1 text-xl text-slate-100 font-semibold">{(n*100/performance.evaluated).toFixed(1)}%</p>
            </div>
          ))}
          <div>能力差异 · 待测减官方
            <p className="mt-1 text-xl text-slate-100 font-semibold">{formatDelta(performance.capability_delta_pp)}</p>
          </div>
        </div>
        <p className="mt-3 text-xs leading-relaxed text-slate-400">仅统计两端可比的 {performance.evaluated} 条确定题。行为相同也可能同时答错。风格、偏好、概率和格式题不计入正确率。</p>
      </div>
    )}
  </section>;
}
