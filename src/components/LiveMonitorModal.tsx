import React from "react";
import { Activity, AlertTriangle, Loader2, ShieldAlert, Square } from "lucide-react";
import type { AuditProgressEvent } from "../types";

interface LiveMonitorModalProps {
  open: boolean;
  title: string;
  latestEvent: AuditProgressEvent | null;
  eventLogs: AuditProgressEvent[];
  onCancel: () => void;
}

export const LiveMonitorModal: React.FC<LiveMonitorModalProps> = ({
  open,
  title,
  latestEvent,
  eventLogs,
  onCancel,
}) => {
  if (!open) return null;

  const pct =
    latestEvent && latestEvent.total_steps > 0
      ? Math.min(
          100,
          Math.round((latestEvent.completed_steps / latestEvent.total_steps) * 100)
        )
      : 4;

  const phaseLabel = (() => {
    switch (latestEvent?.phase) {
      case "official_baseline":
        return "阶段 A · 采集官方原版模型基准指纹";
      case "self_calibration":
        return "阶段 B · 官方模型双次采样自洽波动校准";
      case "suspect_probing":
        return `阶段 C · 待测渠道渐进漏斗探测 (Stage ${latestEvent.stage}/3)`;
      case "early_stopped":
        return "智能熔断 · 已识破非原版模型并跳过昂贵长文本探针";
      case "scoring":
        return "阶段 D · OLS 分词回归、Bootstrap 置信区间与 GMM 掺水聚类";
      default:
        return "正在初始化探测任务...";
    }
  })();

  return (
    <div className="fixed inset-0 z-50 bg-slate-950/80 backdrop-blur-sm flex items-center justify-center p-6">
      <div className="w-full max-w-2xl bg-slate-900 border border-slate-800 rounded-2xl shadow-2xl overflow-hidden">
        <div className="px-6 py-4 bg-slate-950/60 border-b border-slate-800 flex items-center justify-between">
          <div className="flex items-center gap-3">
            <Loader2 className="w-5 h-5 text-indigo-400 animate-spin" />
            <div>
              <h3 className="text-base font-semibold text-slate-100">{title}</h3>
              <p className="text-xs text-slate-400">{phaseLabel}</p>
            </div>
          </div>
          <button
            onClick={onCancel}
            className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-medium bg-rose-500/15 text-rose-300 border border-rose-500/30 hover:bg-rose-500/25 transition cursor-pointer"
          >
            <Square className="w-3.5 h-3.5 fill-current" />
            中止探测
          </button>
        </div>

        <div className="p-6 space-y-5">
          {/* Funnel Stage Pills */}
          <div className="grid grid-cols-3 gap-2.5 text-xs">
            {[
              { s: 1, name: "Stage 1 快筛", desc: "词法微习惯 + 分词/套壳嗅探" },
              { s: 2, name: "Stage 2 核验", desc: "Logprobs + 思考链 + 能力断崖" },
              { s: 3, name: "Stage 3 深水区", desc: "长上下文截断 + 多模态网格" },
            ].map((st) => {
              const active = (latestEvent?.stage ?? 1) === st.s;
              const passed = (latestEvent?.stage ?? 1) > st.s;
              return (
                <div
                  key={st.s}
                  className={`p-3 rounded-xl border transition ${
                    active
                      ? "bg-indigo-500/15 border-indigo-500/50 text-indigo-200"
                      : passed
                      ? "bg-emerald-500/10 border-emerald-500/30 text-emerald-300"
                      : "bg-slate-950/50 border-slate-800 text-slate-500"
                  }`}
                >
                  <div className="font-semibold">{st.name}</div>
                  <div className="text-[11px] opacity-80 mt-0.5">{st.desc}</div>
                </div>
              );
            })}
          </div>

          {/* Progress Bar */}
          <div>
            <div className="flex justify-between text-xs text-slate-300 mb-1.5">
              <span className="truncate max-w-[70%]">
                {latestEvent?.current_probe_title || "准备发送动态探针..."}
              </span>
              <span className="font-mono text-indigo-300">
                {latestEvent?.completed_steps ?? 0} / {latestEvent?.total_steps ?? "-"} ({pct}%)
              </span>
            </div>
            <div className="w-full h-2.5 bg-slate-950 rounded-full overflow-hidden border border-slate-800">
              <div
                className="h-full bg-gradient-to-r from-indigo-500 via-sky-400 to-emerald-400 transition-all duration-300"
                style={{ width: `${pct}%` }}
              />
            </div>
            <div className="flex justify-between items-center text-[11px] text-slate-400 mt-2">
              <span className="inline-flex items-center gap-1">
                <Activity className="w-3.5 h-3.5 text-sky-400" />
                并发限流保护已启用 (4 路流式微秒级计时)
              </span>
              <span className="font-mono">
                累计估算消耗: {(latestEvent?.est_tokens_used ?? 0).toLocaleString()} Tokens
              </span>
            </div>
          </div>

          {/* Event Feed */}
          <div className="bg-slate-950 border border-slate-800/90 rounded-xl p-3.5 h-48 overflow-y-auto space-y-1.5 font-mono text-xs">
            {eventLogs.length === 0 ? (
              <div className="text-slate-500">等待首包流式响应返回...</div>
            ) : (
              eventLogs
                .slice()
                .reverse()
                .map((ev, idx) => (
                  <div
                    key={idx}
                    className={`flex items-start gap-2 ${
                      ev.phase === "early_stopped"
                        ? "text-amber-300"
                        : "text-slate-300"
                    }`}
                  >
                    {ev.phase === "early_stopped" ? (
                      <AlertTriangle className="w-3.5 h-3.5 shrink-0 mt-0.5 text-amber-400" />
                    ) : (
                      <span className="text-slate-600 shrink-0">
                        [{String(ev.completed_steps).padStart(2, "0")}]
                      </span>
                    )}
                    <span className="break-all">{ev.message}</span>
                  </div>
                ))
            )}
          </div>

          <div className="flex items-center gap-2 text-[11px] text-slate-500 bg-slate-950/50 px-3 py-2 rounded-lg border border-slate-800/60">
            <ShieldAlert className="w-4 h-4 text-emerald-400 shrink-0" />
            <span>
              零凭据落盘保护：您输入的 API Key 仅驻留于本次进程内存态，评测结束后自动擦除，绝不写入本地数据库或报告文件。
            </span>
          </div>
        </div>
      </div>
    </div>
  );
};
