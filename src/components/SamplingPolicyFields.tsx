import React, {useId} from "react";
import type {ApiDialect,SamplingPolicy} from "../types";
import {MIN_OUTPUT_TOKENS,MAX_OUTPUT_TOKENS,MAX_BUDGET_RETRIES,validateSamplingPolicy} from "../lib/sampling";

const inputClass="w-full min-w-0 rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-slate-100 focus:outline-none focus:ring-2 focus:ring-indigo-400 disabled:opacity-60";

export function DialectSelect({label,value,onChange}:{label:string;value:ApiDialect;onChange:(value:ApiDialect)=>void}) {
  const id=useId();
  return <div className="space-y-1.5"><label className="block text-xs text-slate-300" htmlFor={id}>{label}</label>
    <select id={id} className={inputClass} value={value} onChange={event=>onChange(event.target.value as ApiDialect)}>
      <option value="auto">自动（待测端优先沿用基准约定）</option><option value="open_ai">OpenAI 标准参数</option>
      <option value="deep_seek">DeepSeek 参数</option><option value="legacy_chat">兼容 Chat（max_tokens）</option>
    </select></div>;
}

export function SamplingPolicyFields({value,onChange,locked=false}:{value:SamplingPolicy;onChange:(value:SamplingPolicy)=>void;locked?:boolean}) {
  const id=useId();const error=validateSamplingPolicy(value);
  return <fieldset className="rounded-xl border border-slate-700 bg-slate-950/50 p-4 space-y-3" disabled={locked} aria-describedby={`${id}-help`}>
    <legend className="px-2 text-sm font-semibold text-slate-200">思考与输出预算</legend>
    <p id={`${id}-help`} className="text-xs leading-relaxed text-slate-400">{locked?"沿用所选基准的每条探针最终预算。待测端耗尽后按相同参数重试，不单边扩容；若仍不足，请提高首次总输出预算并重新采集基准。":"总预算包含思考和答案。官方主采样可在上限内扩容；基准确定后，自洽校准与待测端锁定其预算，耗尽时按相同参数重试。"}</p>
    <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-5 gap-3">
      <div className="space-y-1.5"><label htmlFor={`${id}-mode`} className="block text-xs text-slate-300">思考模式</label>
        <select id={`${id}-mode`} value={value.reasoning_mode} className={inputClass} onChange={event=>onChange({...value,reasoning_mode:event.target.value as SamplingPolicy["reasoning_mode"]})}>
          <option value="provider_default">按探针及提供商默认</option><option value="enabled">统一开启思考</option><option value="disabled">统一关闭思考</option>
        </select></div>
      <div className="space-y-1.5"><label htmlFor={`${id}-effort`} className="block text-xs text-slate-300">思考强度</label>
        <select id={`${id}-effort`} value={value.reasoning_effort} disabled={value.reasoning_mode==="disabled"} className={inputClass} onChange={event=>onChange({...value,reasoning_effort:event.target.value as SamplingPolicy["reasoning_effort"]})}>
          <option value="low">低</option><option value="medium">中</option><option value="high">高</option>
        </select></div>
      {([{key:"initial_output_tokens",label:"首次总输出预算",min:MIN_OUTPUT_TOKENS,max:MAX_OUTPUT_TOKENS},{key:"max_output_tokens",label:"总输出预算上限",min:MIN_OUTPUT_TOKENS,max:MAX_OUTPUT_TOKENS},{key:"max_budget_retries",label:"预算耗尽重试次数",min:0,max:MAX_BUDGET_RETRIES}] as const).map(field=><div key={field.key} className="space-y-1.5">
        <label htmlFor={`${id}-${field.key}`} className="block text-xs text-slate-300">{field.label}</label>
        <input id={`${id}-${field.key}`} className={inputClass} type="number" min={field.min} max={field.max} step={1} value={value[field.key]} aria-invalid={Boolean(error)}
          onChange={event=>onChange({...value,[field.key]:Number(event.target.value)})}/>
      </div>)}
    </div>
    <p className="text-xs leading-relaxed text-slate-400">已识别的 DeepSeek 官方接口会明确发送思考开关及 max_tokens；中转接口可手动指定参数约定。原生协议使用各自的思考预算，拒绝必要参数时会显示错误。</p>
    {error&&<p role="alert" className="text-xs text-rose-300">{error}</p>}
  </fieldset>;
}
