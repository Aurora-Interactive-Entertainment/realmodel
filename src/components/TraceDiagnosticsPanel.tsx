import React from "react";
import type {CanonicalTrace} from "../types";
import {FAILURE_TITLES} from "../lib/sampling";
import {requestExecutionLabel} from "../lib/reportPresentation";

export function TraceDiagnosticsPanel({trace}:{trace:CanonicalTrace}) {
  const diagnostics=trace.diagnostics;
  if (!diagnostics?.request.plan) return <p className="text-xs text-slate-400">历史记录未记录采样参数，需重新采集才能核对预算与思考配置。</p>;
  const {request,failure_kind,http_status,terminal_event,termination_reason,attempts}=diagnostics;
  return <details className="rounded-lg border border-slate-700 bg-slate-950/60 p-2.5 text-xs">
    <summary className="cursor-pointer text-slate-200 focus-visible:outline-indigo-400">请求执行 · {requestExecutionLabel(trace)} · 重试 {trace.timing.retry_count} 次</summary>
    <div className="mt-3 space-y-2 text-slate-300">
      <p className="text-slate-400">此处记录接口请求是否完成；回答是否一致请查看上方“答案对比”。</p>
      {(failure_kind||trace.error)&&<p className="text-amber-300">采样诊断：{failure_kind?(FAILURE_TITLES[failure_kind]??failure_kind):trace.error}</p>}
      <div>总输出预算 {request.plan!.output_tokens} · 实际输出 {trace.usage.output_tokens??"未返回"} · 思考 Token {trace.usage.reasoning_tokens??"未返回"} · HTTP {http_status??"未收到状态"}</div>
      <div className="text-slate-400">预算策略：{request.plan!.budget_retry_mode==="fixed_reference"?"锁定基准预算，重试不扩容":request.plan!.budget_retry_mode==="adaptive"?"主采样阶段允许在上限内扩容":"历史记录未保存预算重试策略"}</div>
      <div>结束事件：{terminal_event??trace.finish_reason??"未收到结束事件"} · 终止说明：{termination_reason??(failure_kind||trace.error?"请查看采样诊断":"未报告请求错误")}</div>
      {diagnostics.logprobs&&<div className="space-y-1 border-t border-slate-800 pt-2">
        <div>原生概率：{diagnostics.logprobs.requested?"已在请求中要求":"本次请求未携带概率参数"} · 收集到 {diagnostics.logprobs.parsed_tokens} 个 token</div>
        {diagnostics.logprobs.malformed&&<p className="text-amber-300">概率字段结构不完整或类型不合法，不能作为有效评分证据。</p>}
        {Object.entries(diagnostics.logprobs.observed_tokens).map(([event,count])=><div key={event} className="break-all text-slate-400">{event}：{count} 个概率条目</div>)}
        <p className="text-slate-400">不同完成事件可携带同一份快照，已按输出内容块合并，不重复计数。</p>
      </div>}
      <pre className="max-h-48 overflow-auto whitespace-pre-wrap break-all text-slate-400">{JSON.stringify(request.parameters,null,2)}</pre>
      {attempts.map((attempt,index)=><div key={index} className="border-t border-slate-800 pt-2 space-y-1">
        <div>第 {index+1} 次请求 · 预算 {attempt.request.plan?.output_tokens??"未知"} · {attempt.failure_kind?(FAILURE_TITLES[attempt.failure_kind]??attempt.failure_kind):"本次请求未报告错误"}</div>
        <div className="text-slate-400">HTTP {attempt.http_status??"—"} · 输入 {attempt.usage.input_tokens??"—"} / 输出 {attempt.usage.output_tokens??"—"} / 思考 {attempt.usage.reasoning_tokens??"—"} · {attempt.timing.total_ms.toFixed(0)}ms</div>
        <pre className="overflow-auto whitespace-pre-wrap break-all text-slate-400">{JSON.stringify(attempt.request.parameters)}</pre>
      </div>)}
    </div>
  </details>;
}
