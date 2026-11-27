import React from "react";
import { createRoot } from "react-dom/client";
import { ReportDetailView } from "../components/ReportDetailView";
import { report, probe, trace } from "./fixtures";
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
createRoot(document.getElementById("root")!).render(
  <main className="max-w-7xl mx-auto p-6">
    <ReportDetailView report={report({ report_title: "回归验收 · 中文报告与图表", verdict_summary: "有效探针范围内的行为对比。该观测不能单独证明模型身份或权重精度。",
      probe_items: Array.from({length:12},(_,index) => probe({probe_id:`p${index+1}`,title:`中文响应与工具证据 ${index+1}`,calibrated_similarity:65+index*2,
        official_trace:trace({text:"这是用于检查中文换行、分页边界和字体显示的完整响应内容。".repeat(10)}),
        suspect_trace:trace({text:"待测响应应当与官方参考逐项比较，并保留必要的上下文和参数。".repeat(10)})})) })} onBack={() => {}} />
  </main>
);
