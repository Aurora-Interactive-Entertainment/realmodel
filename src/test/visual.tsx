import React, {useState} from "react";
import { createRoot } from "react-dom/client";
import { ReportDetailView } from "../components/ReportDetailView";
import { AuditWizardView } from "../components/AuditWizardView";
import { BaselinesManagerView } from "../components/BaselinesManagerView";
import { DEFAULT_SAMPLING_POLICY } from "../lib/sampling";
import { baseline,report, probe, trace,tieProbe,evidenceReport } from "./fixtures";
import "../index.css";

// 只替换原生保存对话框，实际页面、图表与图像捕获均使用生产实现。
Object.assign(window, {
  __realmodelQa: {} as Record<string, unknown>,
  __TAURI_INTERNALS__: { invoke: async (command: string, args: Record<string, unknown>) => {
    const state = (window as unknown as { __realmodelQa: Record<string, unknown> }).__realmodelQa;
    state[command] = args;
    return `验收文件/${command}`;
  } },
});
const request={plan:{dialect:"deep_seek" as const,sampling:DEFAULT_SAMPLING_POLICY,reasoning_mode:"enabled" as const,output_tokens:8192,omit_optional:false},parameters:{max_tokens:8192,thinking:{type:"enabled"},reasoning_effort:"high"}};
const diagnosticTrace=trace({text:"保留下来的部分答案",error:"总输出预算耗尽",finish_reason:"incomplete",diagnostics:{request,failure_kind:"budget_exhausted",http_status:200,terminal_event:"response.incomplete",termination_reason:"max_output_tokens",attempts:[{request,failure_kind:"budget_exhausted",http_status:200,usage:trace().usage,timing:trace().timing}]}});

function VisualQa() {
  const [view,setView]=useState("report");
  return <main className="max-w-7xl mx-auto p-6">
    <nav className="flex flex-wrap gap-4 mb-6 text-sm text-indigo-300"><button onClick={()=>setView("report")}>验收报告</button><button onClick={()=>setView("states")}>验收请求与比较状态</button><button onClick={()=>setView("evidence")}>验收评分资格</button><button onClick={()=>setView("legacy")}>验收历史统计</button><button onClick={()=>setView("wizard")}>验收采样配置</button><button onClick={()=>setView("baselines")}>验收基准资产</button></nav>
    {view==="wizard"?<AuditWizardView baselines={[]} onLaunchAudit={async()=>{}} onJumpToBaselines={()=>{}}/>:
      view==="states"?<ReportDetailView report={report({report_title:"真实报告复现 · 请求已完成与选择偏好不同",probe_items:[tieProbe()]})} onBack={()=>{}}/>:
      view==="evidence"||view==="legacy"?<ReportDetailView report={evidenceReport(view==="legacy")} onBack={()=>{}}/>:
      view==="baselines"?<BaselinesManagerView baselines={[baseline({id:"old",name:"旧版基准保留",probe_revision:2}),baseline()]} onRefresh={async()=>{}} onSelectForAudit={()=>{}} onRecordOfficialOnly={async()=>{}}/>:
    <ReportDetailView report={report({ report_title: "回归验收 · 中文报告与图表", verdict_summary: "有效探针范围内的行为对比。该观测不能单独证明模型身份或权重精度。",
      performance:{evaluated:4,official_correct:4,suspect_correct:3,capability_delta_pp:-25},
      dimension_scores:report().dimension_scores.map(d=>({...d,planned_count:4,tasks:d.code==="D5"?[
        {name:"状态追踪",scored:2,planned:2,evaluated:2,official_correct:2,suspect_correct:1,similarity:50,capability_delta_pp:-50},
        {name:"原生工具",scored:2,planned:2,evaluated:2,official_correct:2,suspect_correct:2,similarity:100,capability_delta_pp:0}]:[]})),
      repeat_checks:[{probe_id:"p2",trace:trace(),crossed:true,similarity:96}],
      probe_items: Array.from({length:12},(_,index) => probe({probe_id:`p${index+1}`,title:`中文响应与工具证据 ${index+1}`,calibrated_similarity:65+index*2,
        official_trace:trace({text:"这是用于检查中文换行、分页边界和字体显示的完整响应内容。".repeat(10)}),
        suspect_trace:index===0?diagnosticTrace:trace({text:"待测响应应当与官方参考逐项比较，并保留必要的上下文和参数。".repeat(10)})})) })} onBack={() => {}} />}
  </main>;
}
createRoot(document.getElementById("root")!).render(<VisualQa/>);
