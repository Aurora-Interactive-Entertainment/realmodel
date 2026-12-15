import React, { useMemo, useState } from "react";
import {SCORING_REVISION,historyLabel} from "../lib/reportPresentation";
import {
  BarChart3,
  ExternalLink,
  FileSpreadsheet,
  Search,
  Trash2,
} from "lucide-react";
import { formatReportScore, getVerdictStyle, TIER_META } from "../lib/api";
import type { AuditReportListItem } from "../types";

interface ReportsHistoryViewProps {
  reports: AuditReportListItem[];
  onOpenReport: (reportId: string) => Promise<void>;
  onDeleteReport: (reportId: string) => Promise<void>;
}

export const ReportsHistoryView: React.FC<ReportsHistoryViewProps> = ({
  reports,
  onOpenReport,
  onDeleteReport,
}) => {
  const [query, setQuery] = useState("");
  const [selectedIds, setSelectedIds] = useState<string[]>([]);
  const [error, setError] = useState<string | null>(null);
  const handleDelete = async (item: AuditReportListItem) => {
    if (!window.confirm(`确认删除报告「${item.report_title}」？此操作无法撤销。`)) return;
    try { await onDeleteReport(item.id); setSelectedIds((ids) => ids.filter((id) => id !== item.id)); setError(null); }
    catch (failure) { setError(`删除失败：${String(failure)}`); }
  };

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return reports;
    return reports.filter(
      (r) =>
        r.report_title.toLowerCase().includes(q) ||
        r.suspect_label.toLowerCase().includes(q) ||
        r.official_model_id.toLowerCase().includes(q) ||
        r.suspect_model_id.toLowerCase().includes(q)
    );
  }, [reports, query]);

  const comparedItems = useMemo(
    () => reports.filter((r) => selectedIds.includes(r.id)),
    [reports, selectedIds]
  );

  const toggleSelect = (id: string) => {
    setSelectedIds((prev) =>
      prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id]
    );
  };
  const legacySelection=comparedItems.some(item=>item.scoring_revision!==SCORING_REVISION);
  const comparableSelection=!legacySelection&&comparedItems.every(item=>
    item.verdict!=="inconclusive" && !!item.comparison_key &&
    item.comparison_key===comparedItems[0].comparison_key && item.tier===comparedItems[0].tier);

  return (
    <div className="space-y-5">
      {error && <div role="alert" className="text-sm text-rose-300">{error}</div>}
      <div className="bg-slate-900/90 border border-slate-800 rounded-2xl p-5 flex flex-wrap items-center justify-between gap-4">
        <div>
          <h2 className="text-lg font-bold text-slate-100">
            历史模型验真报告与多渠道横评榜
          </h2>
          <p className="text-xs text-slate-400 mt-0.5">
            勾选当前评分版本的报告可对比行为一致性；结果仅覆盖已取得有效证据的探针范围。
          </p>
        </div>

        <div className="relative w-72">
          <Search className="w-4 h-4 text-slate-500 absolute left-3 top-1/2 -translate-y-1/2" />
          <input
            type="text"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="搜索渠道名、官方模型或报告标题..."
            className="w-full bg-slate-950 border border-slate-800 rounded-xl pl-9 pr-3 py-2 text-xs text-slate-100 focus:outline-none focus:border-indigo-500"
          />
        </div>
      </div>

      {/* Multi-Provider Side-by-Side Comparison Leaderboard */}
      {comparedItems.length>=2&&!comparableSelection&&<div role="status" className="rounded-xl border border-amber-500/30 bg-amber-500/10 p-4 text-sm text-amber-200">
        {legacySelection?"所选报告包含旧评分版本，不能与当前规则直接排榜。":"仅可对比同一基准、同一档位、探针与有效证据范围相同且已完成裁决的报告。"}
        <button onClick={()=>setSelectedIds([])} className="ml-3 underline cursor-pointer">清空勾选</button>
      </div>}
      {comparedItems.length >= 2 && comparableSelection && (
        <div className="bg-slate-900 border border-indigo-500/40 rounded-2xl p-5 space-y-3">
          <div className="flex items-center justify-between">
            <h3 className="text-sm font-bold text-indigo-300 flex items-center gap-2">
              <BarChart3 className="w-4 h-4" />
              同基准行为分对比（已选 {comparedItems.length} 家）
            </h3>
            <button
              onClick={() => setSelectedIds([])}
              className="text-xs text-slate-400 hover:text-slate-200 cursor-pointer"
            >
              清空勾选
            </button>
          </div>
          <div className="overflow-x-auto">
            <table className="w-full text-xs text-left">
              <thead>
                <tr className="border-b border-slate-800 text-slate-400">
                  <th className="py-2 pr-3">待测渠道</th>
                  <th className="py-2 px-3">对照官方模型</th>
                  <th className="py-2 px-3">综合行为分</th>
                  <th className="py-2 px-3">95% 置信区间</th>
                  <th className="py-2 px-3">低分簇占比</th>
                  <th className="py-2 px-3">红线告警</th>
                  <th className="py-2 pl-3">定性裁决</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-slate-800/70">
                {comparedItems
                  .slice()
                  .sort(
                    (a, b) => Number(a.verdict === "inconclusive") - Number(b.verdict === "inconclusive") || b.calibrated_similarity - a.calibrated_similarity
                  )
                  .map((item) => {
                    const vs = getVerdictStyle(item.verdict);
                    return (
                      <tr key={item.id}>
                        <td className="py-2.5 pr-3 font-bold text-slate-100">
                          {item.suspect_label}
                        </td>
                        <td className="py-2.5 px-3 font-mono text-emerald-300">
                          {item.official_model_id}
                        </td>
                        <td
                          className={`py-2.5 px-3 font-mono font-black text-sm ${vs.textClass}`}
                        >
                          {formatReportScore(item)}
                        </td>
                        <td className="py-2.5 px-3 font-mono text-slate-400">
                          {item.verdict === "inconclusive" ? "—" : `[${item.ci_95_low.toFixed(1)}%, ${item.ci_95_high.toFixed(1)}%]`}
                        </td>
                        <td className="py-2.5 px-3 font-mono text-orange-300">
                          {item.dilution_rate > 0
                            ? `${(item.dilution_rate * 100).toFixed(0)}%`
                            : "0%"}
                        </td>
                        <td className="py-2.5 px-3 font-mono text-rose-300">
                          {item.red_line_count} 项
                        </td>
                        <td className="py-2.5 pl-3">
                          <span
                            className={`px-2 py-0.5 rounded-full text-[11px] border ${vs.bgClass}`}
                          >
                            {vs.label}
                          </span>
                        </td>
                      </tr>
                    );
                  })}
              </tbody>
            </table>
          </div>
        </div>
      )}

      {filtered.length === 0 ? (
        <div className="bg-slate-900/60 border border-dashed border-slate-800 rounded-2xl p-12 text-center space-y-2">
          <FileSpreadsheet className="w-10 h-10 text-slate-600 mx-auto" />
          <div className="text-sm font-semibold text-slate-300">
            暂无匹配的模型验真报告
          </div>
          <p className="text-xs text-slate-500">
            前往「新建验真工作台」发起测试，完成后报告将自动保存至此。
          </p>
        </div>
      ) : (
        <div className="space-y-3">
          {filtered.map((item) => {
            const legacy = item.scoring_revision !== SCORING_REVISION;
            const vs = getVerdictStyle(legacy ? "inconclusive" : item.verdict);
            const checked = selectedIds.includes(item.id);
            return (
              <div
                key={item.id}
                className="bg-slate-900/90 border border-slate-800 hover:border-slate-700 rounded-2xl p-4 flex flex-wrap items-center justify-between gap-4 transition"
              >
                <div className="flex items-center gap-3.5 min-w-0 flex-1">
                  <input
                    type="checkbox"
                    checked={checked}
                    onChange={() => toggleSelect(item.id)}
                    title="勾选加入横向对比榜"
                    className="w-4 h-4 rounded border-slate-700 bg-slate-950 cursor-pointer"
                  />
                  <div className="min-w-0 space-y-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <span
                        className={`px-2.5 py-0.5 rounded-full text-[11px] font-bold border ${vs.bgClass}`}
                      >
                        {legacy?historyLabel(item.scoring_revision):vs.label}
                      </span>
                      <h3 className="text-sm font-bold text-slate-100 truncate">
                        {item.report_title}
                      </h3>
                    </div>
                    <div className="text-xs text-slate-400 flex flex-wrap items-center gap-3">
                      <span>
                        待测: <strong className="text-slate-200">{item.suspect_label}</strong> (
                        <code>{item.suspect_model_id}</code>)
                      </span>
                      <span>
                        官方参照: <code className="text-emerald-300">{item.official_model_id}</code>
                      </span>
                      <span>{TIER_META[item.tier].title}</span>
                      <span>{item.created_at}</span>
                    </div>
                  </div>
                </div>

                <div className="flex items-center gap-4 shrink-0">
                  {!legacy && item.dilution_rate > 0 && (
                    <div className="text-right">
                      <div className="text-[11px] text-orange-400 font-semibold">
                        低分簇 {(item.dilution_rate * 100).toFixed(0)}%
                      </div>
                    </div>
                  )}

                  <div className="text-right w-28">
                    <div className={`text-xl font-black font-mono ${vs.textClass}`}>
                      {formatReportScore(item)}
                    </div>
                    <div className="text-[10px] text-slate-500 font-mono">
                      {item.scoring_revision!==SCORING_REVISION?"历史统计 · 未重算":item.verdict === "inconclusive" ? "有效样本不足" : `CI [${item.ci_95_low.toFixed(0)}~${item.ci_95_high.toFixed(0)}%]`}
                    </div>
                  </div>

                  <button
                    onClick={() => onOpenReport(item.id)}
                    className="inline-flex items-center gap-1.5 px-3.5 py-2 rounded-xl text-xs font-semibold bg-indigo-600/20 text-indigo-300 border border-indigo-500/40 hover:bg-indigo-600/35 transition cursor-pointer"
                  >
                    <ExternalLink className="w-3.5 h-3.5" />
                    查看报告
                  </button>

                  <button
                    onClick={() => handleDelete(item)}
                    title="删除报告"
                    className="p-2 rounded-xl bg-slate-800 hover:bg-rose-500/20 text-slate-400 hover:text-rose-300 transition cursor-pointer"
                  >
                    <Trash2 className="w-4 h-4" />
                  </button>
                </div>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
};
