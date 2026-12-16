import React, { useMemo, useRef, useState } from "react";
import {TraceDiagnosticsPanel} from "./TraceDiagnosticsPanel";
import {formatDelta,historyLabel,anomalyLabel,comparisonPresentation,isScoredProbe,HIGH_SIMILARITY_THRESHOLD,LOW_SIMILARITY_THRESHOLD,normalizeReportEvidence,probeDisplayNote,probeDisplayTitle,requestCompleted,SCORING_REVISION,visibleReportAlerts} from "../lib/reportPresentation";
import {EvidenceSummaryPanel} from "./EvidenceSummaryPanel";
import { toPng } from "html-to-image";
import {
  AlertOctagon,
  AlertTriangle,
  ArrowLeft,
  ChevronDown,
  ChevronRight,
  Code2,
  Download,
  FileCode2,
  FileDown,
  FileJson,
  FileText,
  Filter,
  Image as ImageIcon,
  Loader2,
  Zap,
} from "lucide-react";
import {
  api,
  formatReportScore,
  getVerdictStyle,
  PROTOCOL_LABELS,
  TIER_META,
} from "../lib/api";
import { captureElementToA4PdfPages } from "../lib/pdfExport";
import type { AuditReport, ProbeDimension } from "../types";
import {
  DilutionScatterChart,
  DimensionRadarChart,
} from "./charts/ForensicCharts";

interface ReportDetailViewProps {
  report: AuditReport;
  onBack: () => void;
}

export const ReportDetailView: React.FC<ReportDetailViewProps> = ({
  report:rawReport,
  onBack,
}) => {
  const report=useMemo(()=>normalizeReportEvidence(rawReport),[rawReport]);
  const legacy=(report.scoring_revision??0)<SCORING_REVISION;
  const alerts=visibleReportAlerts(report);
  const captureRef = useRef<HTMLDivElement | null>(null);
  const [exportingKind, setExportingKind] = useState<string | null>(null);
  const [isRenderingPdf, setIsRenderingPdf] = useState<boolean>(false);
  const [exportToast, setExportToast] = useState<string | null>(null);
  const [filterMode, setFilterMode] = useState<
    "all" | "anomaly" | "diluted_cluster"
  >("all");
  const [dimFilter, setDimFilter] = useState<ProbeDimension | "all">("all");
  const [expandedIds, setExpandedIds] = useState<Record<string, boolean>>({});

  const vStyle = getVerdictStyle(legacy?"inconclusive":report.verdict);

  const sortedProbes = useMemo(() => {
    const list = [...report.probe_items];
    list.sort((a, b) => a.calibrated_similarity - b.calibrated_similarity);
    return list.filter((item) => {
      if (dimFilter !== "all" && item.dimension !== dimFilter) return false;
      if (filterMode === "anomaly") {
        return !isScoredProbe(item)||item.calibrated_similarity < LOW_SIMILARITY_THRESHOLD || item.anomaly_tags.length > 0;
      }
      if (filterMode === "diluted_cluster") {
        return item.cluster_label === "degraded_cluster";
      }
      return true;
    });
  }, [report.probe_items, filterMode, dimFilter]);

  const toggleExpand = (id: string) => {
    setExpandedIds((prev) => ({ ...prev, [id]: !prev[id] }));
  };

  const handleExport = async (format: "html" | "markdown" | "json") => {
    setExportingKind(format);
    setExportToast(null);
    try {
      const savedPath = await api.exportReportDialog(report.id, format);
      if (savedPath) {
        setExportToast(`已成功导出至：${savedPath}`);
      }
    } catch (e) {
      setExportToast(`导出失败：${String(e)}`);
    } finally {
      setExportingKind(null);
    }
  };

  const handleExportPng = async () => {
    if (!captureRef.current) return;
    setExportingKind("png");
    setExportToast(null);
    try {
      const dataUrl = await toPng(captureRef.current, {
        pixelRatio: 2,
        backgroundColor: "#070b14",
        cacheBust: true,
      });
      const savedPath = await api.savePngCardDialog(
        report.report_title,
        dataUrl
      );
      if (savedPath) {
        setExportToast(`高清长图已保存至：${savedPath}`);
      }
    } catch (e) {
      setExportToast(`生成长图失败：${String(e)}`);
    } finally {
      setExportingKind(null);
    }
  };

  const handleExportPdf = async () => {
    if (!captureRef.current) return;
    setExportingKind("pdf");
    setIsRenderingPdf(true);
    setExportToast(null);
    try {
      // Wait two animation frames so the PDF Top-6 evidence section renders cleanly
      await new Promise<void>((resolve) =>
        requestAnimationFrame(() => requestAnimationFrame(() => resolve()))
      );
      const footerSummary = `${report.suspect_label} vs 参考 ${report.official_model_id} · ${legacy?historyLabel(report.scoring_revision):`${formatReportScore(report)} (${vStyle.label})`}`;
      const pages = await captureElementToA4PdfPages(
        captureRef.current,
        report.report_title,
        footerSummary
      );
      setIsRenderingPdf(false);
      const savedPath = await api.savePdfReportDialog(
        report.report_title,
        pages
      );
      if (savedPath) {
        setExportToast(
          `多页高清 PDF 报告（共 ${pages.length} 页）已保存至：${savedPath}`
        );
      }
    } catch (e) {
      setIsRenderingPdf(false);
      setExportToast(`导出 PDF 失败：${String(e)}`);
    } finally {
      setExportingKind(null);
    }
  };

  return (
    <div className="space-y-5 pb-12">
      {/* Top Action & Export Toolbar */}
      <div className="flex flex-wrap items-center justify-between gap-3 bg-slate-900/90 border border-slate-800 rounded-2xl px-4 py-3">
        <button
          onClick={onBack}
          className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-medium bg-slate-800 hover:bg-slate-700 text-slate-200 transition cursor-pointer"
        >
          <ArrowLeft className="w-3.5 h-3.5" />
          返回列表
        </button>

        <div className="flex flex-wrap items-center gap-2">
          <span className="text-xs text-slate-400 mr-1 inline-flex items-center gap-1">
            <Download className="w-3.5 h-3.5" />
            导出报告：
          </span>
          <button
            onClick={handleExportPdf}
            disabled={!!exportingKind}
            className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-semibold bg-rose-600/20 text-rose-200 border border-rose-500/40 hover:bg-rose-600/30 transition cursor-pointer disabled:opacity-50"
          >
            {exportingKind === "pdf" ? (
              <Loader2 className="w-3.5 h-3.5 animate-spin" />
            ) : (
              <FileDown className="w-3.5 h-3.5" />
            )}
            导出 PDF 报告
          </button>

          <button
            onClick={() => handleExport("html")}
            disabled={!!exportingKind}
            className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-medium bg-indigo-600/20 text-indigo-300 border border-indigo-500/40 hover:bg-indigo-600/30 transition cursor-pointer disabled:opacity-50"
          >
            {exportingKind === "html" ? (
              <Loader2 className="w-3.5 h-3.5 animate-spin" />
            ) : (
              <FileCode2 className="w-3.5 h-3.5" />
            )}
            单文件交互 HTML
          </button>

          <button
            onClick={handleExportPng}
            disabled={!!exportingKind}
            className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-medium bg-emerald-600/20 text-emerald-300 border border-emerald-500/40 hover:bg-emerald-600/30 transition cursor-pointer disabled:opacity-50"
          >
            {exportingKind === "png" ? (
              <Loader2 className="w-3.5 h-3.5 animate-spin" />
            ) : (
              <ImageIcon className="w-3.5 h-3.5" />
            )}
            一图流分享长图 (PNG)
          </button>

          <button
            onClick={() => handleExport("markdown")}
            disabled={!!exportingKind}
            className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-medium bg-slate-800 hover:bg-slate-700 text-slate-200 transition cursor-pointer disabled:opacity-50"
          >
            <FileText className="w-3.5 h-3.5" />
            Markdown
          </button>

          <button
            onClick={() => handleExport("json")}
            disabled={!!exportingKind}
            className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-medium bg-slate-800 hover:bg-slate-700 text-slate-200 transition cursor-pointer disabled:opacity-50"
          >
            <FileJson className="w-3.5 h-3.5" />
            JSON 取证包
          </button>
        </div>
      </div>

      {exportToast && (
        <div className="bg-indigo-500/15 border border-indigo-500/40 text-indigo-200 px-4 py-2.5 rounded-xl text-xs">
          {exportToast}
        </div>
      )}

      {/* Capturable Forensic Summary Region for PNG Long-Image Export */}
      <div ref={captureRef} className="space-y-5 p-1">
        {/* Executive Verdict Hero Card */}
        <div
          className={`bg-gradient-to-br from-slate-900 via-slate-900 to-slate-950 border border-slate-800 border-t-4 ${vStyle.borderTop} rounded-2xl p-6 shadow-xl`}
        >
          <div className="flex flex-col lg:flex-row justify-between gap-6">
            <div className="space-y-3 flex-1">
              <div className="flex flex-wrap items-center gap-2.5">
                <span
                  className={`px-3 py-1 rounded-full text-xs font-bold border ${vStyle.bgClass}`}
                >
                  {legacy?historyLabel(report.scoring_revision):vStyle.label}
                </span>
                <span className="text-xs text-slate-400 font-mono">
                  {TIER_META[report.tier].title} · 种子 #{report.seed_hex} ·{" "}
                  {report.created_at}
                </span>
                {report.early_stopped && (
                  <span className="px-2.5 py-0.5 rounded-full text-[11px] bg-amber-500/15 text-amber-300 border border-amber-500/30">
                    已触发省流早停熔断
                  </span>
                )}
              </div>

              <h1 className="text-2xl font-extrabold text-slate-100">
                {report.report_title}
              </h1>

              <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5 text-xs bg-slate-950/70 border border-slate-800/80 rounded-xl p-3.5">
                <div>
                  <span className="text-slate-400">官方原版参照：</span>
                  <strong className="text-emerald-300 font-mono ml-1">
                    {report.official_model_id}
                  </strong>
                  <span className="text-slate-500 ml-1.5">
                    ({PROTOCOL_LABELS[report.official_protocol]})
                  </span>
                </div>
                <div>
                  <span className="text-slate-400">待测提供商：</span>
                  <strong className="text-amber-300 ml-1">
                    {report.suspect_label}
                  </strong>
                  <code className="text-slate-400 ml-1.5">
                    {report.suspect_host_masked}
                  </code>
                  <span className="text-slate-300 font-mono ml-1.5">
                    [{report.suspect_model_id}]
                  </span>
                </div>
              </div>

              <p className="text-sm text-slate-200 leading-relaxed">
                {legacy?"原报告结论：":""}{report.verdict_summary}
              </p>

              {report.early_stop_reason && (
                <div className="text-xs text-amber-300 bg-amber-500/10 border border-amber-500/30 rounded-lg px-3 py-2 flex items-center gap-2">
                  <Zap className="w-3.5 h-3.5 shrink-0" />
                  <span>{report.early_stop_reason}</span>
                </div>
              )}
            </div>

            {/* Big Similarity Score Box */}
            <div className="lg:w-72 shrink-0 bg-slate-950 border border-slate-800 rounded-2xl p-5 flex flex-col justify-center items-center text-center">
              <div className="text-xs font-medium text-slate-400 mb-1">
                {legacy?"历史分数":"综合行为分"}
              </div>
              <div
                className={`text-5xl font-black tracking-tight ${vStyle.textClass}`}
              >
                {formatReportScore(report)}
              </div>
              <div className="text-xs text-slate-400 font-mono mt-2">
                {report.verdict === "inconclusive" ? "有效证据不足，不提供统计区间" : `Bootstrap 95% CI [${report.ci_95_low.toFixed(1)}%, ${report.ci_95_high.toFixed(1)}%]`}
              </div>
              <div className="text-[11px] text-slate-500 mt-1">
                已执行{" "}
                {report.probe_items.length} 条探针
              </div>

              {!legacy&&report.dilution.is_diluted_bimodal && (
                <div className="mt-3 w-full pt-3 border-t border-slate-800 text-xs text-orange-300 font-semibold">
                  聚类样本中的低分簇占比{" "}
                  {(report.dilution.estimated_diluted_ratio * 100).toFixed(0)}%
                </div>
              )}
            </div>
          </div>
        </div>

        <EvidenceSummaryPanel report={report}/>

        {/* 证据范围与诊断使用相同的评分资格 */}
        {alerts.length > 0 && (
          <div className="space-y-2.5">
            {alerts.map((al, idx) => {
              const crit = al.severity === "critical";
              return (
                <div
                  key={idx}
                  className={`rounded-xl p-4 border flex items-start gap-3 ${
                    crit
                      ? "bg-rose-500/10 border-rose-500/40 text-rose-200"
                      : "bg-amber-500/10 border-amber-500/40 text-amber-200"
                  }`}
                >
                  {crit ? (
                    <AlertOctagon className="w-5 h-5 text-rose-400 shrink-0 mt-0.5" />
                  ) : (
                    <AlertTriangle className="w-5 h-5 text-amber-400 shrink-0 mt-0.5" />
                  )}
                  <div className="space-y-1 text-xs">
                    <div className="font-bold text-sm">{al.title}</div>
                    <div className="opacity-90 leading-relaxed">
                      {al.evidence}
                    </div>
                  </div>
                </div>
              );
            })}
          </div>
        )}

        {/* Dual Visual Forensics Charts */}
        <div className="grid grid-cols-1 lg:grid-cols-2 gap-5">
          <div className="bg-slate-900/90 border border-slate-800 rounded-2xl p-5">
            <div className="flex items-center justify-between mb-2">
              <h3 className="text-sm font-bold text-slate-100">
                行为分与官方重复性
              </h3>
              <span className="text-[11px] text-slate-400">
                仅显示覆盖达标的维度
              </span>
            </div>
            <DimensionRadarChart dimensions={report.dimension_scores} />
          </div>

          <div className="bg-slate-900/90 border border-slate-800 rounded-2xl p-5">
            <div className="flex items-center justify-between mb-2">
              <h3 className="text-sm font-bold text-slate-100">
                首包延迟 (TTFT) × 行为分
              </h3>
              <span className="text-[11px] font-mono text-slate-400">
                {legacy?"历史聚类未重算":`ΔBIC = ${report.dilution.delta_bic.toFixed(1)}`}
              </span>
            </div>
            {legacy?<p className="py-12 text-sm text-slate-400">历史聚类可能包含当前未评分的样本，暂不作为当前规则下的结论展示。</p>:<DilutionScatterChart probes={report.probe_items} />}
          </div>
        </div>

        {/* Dilution & Tokenizer Regression Cards + 6D Breakdown Table */}
        <div className="bg-slate-900/90 border border-slate-800 rounded-2xl p-5 space-y-4">
          <div className="grid grid-cols-1 md:grid-cols-2 gap-3 text-xs">
            <div className="bg-slate-950/80 border border-slate-800 rounded-xl p-3.5">
              <div className="font-semibold text-slate-200 mb-1">
                样本分布与同题复测 · 仅确定题和概率题
              </div>
              <p className="text-slate-400 leading-relaxed">
                {legacy?"历史聚类未按当前规则重算。":report.dilution.summary}
              </p>
              {report.repeat_checks?.map(check=><details key={check.probe_id} className="mt-2 text-slate-300">
                <summary className="cursor-pointer">{check.probe_id} · {check.similarity==null?"不可比":check.similarity.toFixed(1)+"%"} · {check.crossed?"跨簇":"未确认跨簇"}</summary>
                <pre className="mt-1 max-h-48 overflow-auto whitespace-pre-wrap break-all">{check.trace.error || check.trace.text || JSON.stringify(check.trace.tool_calls)}</pre>
              </details>)}
            </div>
            <div className="bg-slate-950/80 border border-slate-800 rounded-xl p-3.5">
              <div className="font-semibold text-slate-200 mb-1">
                输入 Token 计量回归 · 仅供诊断
              </div>
              {report.tokenizer_regression ? (
                <p className="text-slate-400 leading-relaxed font-mono">
                  样本对 n={report.tokenizer_regression.sample_pairs} · 斜率 β=
                  {report.tokenizer_regression.slope_beta.toFixed(4)} · 截距 α=
                  {report.tokenizer_regression.intercept_alpha >= 0 ? "+" : ""}
                  {report.tokenizer_regression.intercept_alpha.toFixed(1)}{" "}
                  Tokens · R²={report.tokenizer_regression.r_squared.toFixed(4)}
                </p>
              ) : (
                <p className="text-slate-500">
                  有效计量样本或输入长度变化不足，未生成可靠的线性回归结果。
                </p>
              )}
            </div>
          </div>

          <div className="overflow-x-auto">
            <table className="w-full text-xs text-left">
              <thead>
                <tr className="border-b border-slate-800 text-slate-400">
                  <th className="py-2.5 pr-3">探测维度</th>
                  <th className="py-2.5 px-3">参与权重</th>
                   <th className="py-2.5 px-3">官方锚点均值</th>
                  <th className="py-2.5 px-3 w-48">行为分</th>
                  <th className="py-2.5 px-3">{legacy?"原采样数":"可评分数"}</th>
                  <th className="py-2.5 pl-3">取证诊断</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-slate-800/70">
                {report.dimension_scores.map((d) => (
                  <tr key={d.code} className="hover:bg-slate-800/30">
                    <td className="py-3 pr-3 font-semibold text-slate-200">
                      <span className="text-indigo-400 font-mono mr-1.5">
                        {d.code}
                      </span>
                      {d.title}
                    </td>
                    <td className="py-3 px-3 font-mono text-slate-400">
                      {d.active && d.weight_normalized>0
                        ? `${(d.weight_normalized * 100).toFixed(0)}%`
                        : "未计权"}
                    </td>
                    <td className="py-3 px-3 font-mono text-emerald-400/90">
                      {d.planned_count===0?"—":d.official_self_baseline.toFixed(1)+"%"}
                    </td>
                    <td className="py-3 px-3">
                      {d.probe_count > 0 ? (
                        <div className="flex items-center gap-2">
                          <div className="flex-1 h-2 bg-slate-950 rounded-full overflow-hidden border border-slate-800">
                            <div
                              className={`h-full rounded-full ${
                                d.calibrated_similarity >= HIGH_SIMILARITY_THRESHOLD
                                  ? "bg-emerald-500"
                                  : d.calibrated_similarity >= LOW_SIMILARITY_THRESHOLD
                                  ? "bg-amber-500"
                                  : "bg-rose-500"
                              }`}
                              style={{
                                width: `${Math.min(
                                  100,
                                  d.calibrated_similarity
                                )}%`,
                              }}
                            />
                          </div>
                          <span className="font-mono font-bold text-slate-100 w-12 text-right">
                            {d.calibrated_similarity.toFixed(1)}%
                          </span>
                        </div>
                      ) : (
                        <span className="text-slate-500">-</span>
                      )}
                    </td>
                    <td className="py-3 px-3 font-mono text-slate-400">
                      {d.probe_count}
                    </td>
                    <td className="py-3 pl-3 text-slate-400 min-w-60">
                      {d.status_note}
                      {d.tasks?.map(t=><div key={t.name} className="mt-2 border-t border-slate-800 pt-2">
                        <span className="text-slate-200">{t.name} · {t.scored}/{t.planned} · {t.similarity==null?"未评分":t.similarity.toFixed(1)+"%"}</span>
                        {t.official_correct!=null && t.suspect_correct!=null &&
                          <div className="mt-1 text-slate-300">官方正确 {t.official_correct}/{t.evaluated||t.scored} · 待测正确 {t.suspect_correct}/{t.evaluated||t.scored}</div>}
                        {t.capability_delta_pp!=null && <div className="text-slate-300">能力差异 {formatDelta(t.capability_delta_pp)}</div>}
                        {t.format_passed && <div>格式达标 {t.format_passed[0]}/{t.scored} · {t.format_passed[1]}/{t.scored}（官方 · 待测）</div>}
                      </div>)}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </div>

        {/* Dedicated Print-Friendly Top-6 Anomaly Evidence Block included in PDF Export */}
        {isRenderingPdf && (
          <div className="bg-slate-900/90 border border-slate-800 rounded-2xl p-5 space-y-3">
            <h3 className="text-sm font-bold text-slate-100">
                探针摘要（含未评分记录，最多 6 条）
            </h3>
            <div className="space-y-3">
              {[...report.probe_items]
                .sort((a, b) => a.calibrated_similarity - b.calibrated_similarity)
                .slice(0, 6)
                .map((p) => (
                  <div
                    key={p.probe_id}
                    className="bg-slate-950 border border-slate-800 rounded-xl p-3.5 space-y-2 text-xs"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <div className="font-bold text-slate-100">
                        [{p.probe_id}] {probeDisplayTitle(p)}
                      </div>
                      <div className="font-mono font-bold text-amber-300">
                        {isScoredProbe(p)?`行为分 ${p.calibrated_similarity.toFixed(1)}%`:"证据不足，未评分"} · TTFT{" "}
                        {p.suspect_trace.timing.ttft_ms.toFixed(0)}ms
                      </div>
                    </div>
                    <div className="text-slate-400">答案对比：{comparisonPresentation(p).label}。{probeDisplayNote(p)}</div>
                    <div className="grid grid-cols-2 gap-3 pt-1">
                      <div className="bg-slate-900/80 border border-emerald-500/20 rounded-lg p-2.5">
                        <div className="text-[11px] font-semibold text-emerald-300 mb-1">
                          官方基准输出摘要
                        </div>
                        <div className="font-mono text-[11px] text-slate-300 whitespace-pre-wrap break-all">
                          {(p.official_trace.text || "(工具调用/无正文)").slice(
                            0,
                            240
                          )}
                        </div>
                      </div>
                      <div className="bg-slate-900/80 border border-amber-500/20 rounded-lg p-2.5">
                        <div className="text-[11px] font-semibold text-amber-300 mb-1">
                          待测渠道输出摘要
                        </div>
                        <div className="font-mono text-[11px] text-slate-300 whitespace-pre-wrap break-all">
                          {(
                            p.suspect_trace.error ||
                            p.suspect_trace.text ||
                            "(工具调用/无正文)"
                          ).slice(0, 240)}
                        </div>
                      </div>
                    </div>
                  </div>
                ))}
            </div>
          </div>
        )}
      </div>

      {/* Interactive Side-by-Side Smoking-Gun Diff Explorer */}
      <div className="bg-slate-900/90 border border-slate-800 rounded-2xl p-5 space-y-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h3 className="text-sm font-bold text-slate-100 flex items-center gap-2">
              <Code2 className="w-4 h-4 text-indigo-400" />
              探针样本双栏对照（默认按差异程度排序）
            </h3>
            <p className="text-xs text-slate-400 mt-0.5">
              请求状态显示接口是否完成。确定题分别展示作答是否一致、两端是否正确。
            </p>
          </div>

          <div className="flex flex-wrap items-center gap-2 text-xs">
            <Filter className="w-3.5 h-3.5 text-slate-400" />
            <select
              value={dimFilter}
              onChange={(e) =>
                setDimFilter(e.target.value as ProbeDimension | "all")
              }
              className="bg-slate-950 border border-slate-800 rounded-lg px-2.5 py-1.5 text-slate-200"
            >
              <option value="all">全部六维探针</option>
              <option value="lexical_style">D1 词法微习惯</option>
              <option value="logprobs_dist">D2 概率散度</option>
              <option value="tokenizer_wrapper">D3 字符与指令</option>
              <option value="thinking_chain">D4 多步推理</option>
              <option value="capability_tool">D5 能力与工具</option>
              <option value="long_context_vision">D6 长上下文与视觉</option>
            </select>

            {(
              [
                { k: "all", lbl: "全部样本" },
                { k: "anomaly", lbl: "仅差异/待核查项" },
                { k: "diluted_cluster", lbl: "仅低分簇" },
              ] as const
            ).map((btn) => (
              <button
                key={btn.k}
                onClick={() => setFilterMode(btn.k)}
                className={`px-3 py-1.5 rounded-lg font-medium border transition cursor-pointer ${
                  filterMode === btn.k
                    ? "bg-indigo-600/25 border-indigo-500/50 text-indigo-200"
                    : "bg-slate-950 border-slate-800 text-slate-400 hover:text-slate-200"
                }`}
              >
                {btn.lbl}
              </button>
            ))}
          </div>
        </div>

        <div className="space-y-2.5">
          {sortedProbes.length === 0 ? (
            <div className="text-center py-8 text-xs text-slate-500">
              当前筛选条件下无匹配探针记录
            </div>
          ) : (
            sortedProbes.map((item) => {
              const expanded = !!expandedIds[item.probe_id];
              const comparison=comparisonPresentation(item);
              const scored=isScoredProbe(item);
              const scoreBadgeColor =
                !scored ? "text-slate-300 bg-slate-500/10 border-slate-500/30" : item.calibrated_similarity >= HIGH_SIMILARITY_THRESHOLD
                  ? "text-emerald-400 bg-emerald-500/10 border-emerald-500/30"
                  : item.calibrated_similarity >= LOW_SIMILARITY_THRESHOLD
                  ? "text-amber-400 bg-amber-500/10 border-amber-500/30"
                  : "text-rose-400 bg-rose-500/10 border-rose-500/30";

              return (
                <div
                  key={item.probe_id}
                  className="bg-slate-950/80 border border-slate-800 rounded-xl overflow-hidden"
                >
                  <button
                    type="button"
                    onClick={() => toggleExpand(item.probe_id)}
                    aria-expanded={expanded}
                    className="w-full px-4 py-3 flex items-center justify-between gap-3 hover:bg-slate-900/60 transition text-left cursor-pointer"
                  >
                    <div className="flex items-center gap-2.5 min-w-0">
                      {expanded ? (
                        <ChevronDown className="w-4 h-4 text-slate-400 shrink-0" />
                      ) : (
                        <ChevronRight className="w-4 h-4 text-slate-400 shrink-0" />
                      )}
                      <span className="font-mono text-xs text-slate-400 shrink-0">
                        [{item.probe_id}]
                      </span>
                      <span className="text-xs font-semibold text-slate-100 truncate">
                        {probeDisplayTitle(item)}
                      </span>
                      {item.anomaly_tags.map((tag) => (
                        <span
                          key={tag}
                          title={tag}
                          className={`px-2 py-0.5 rounded-full text-[10px] border shrink-0 ${comparison.tone==="error"?"bg-rose-500/15 text-rose-300 border-rose-500/30":"bg-amber-500/10 text-amber-200 border-amber-500/30"}`}
                        >
                          {anomalyLabel(tag)}
                        </span>
                      ))}
                      {item.suspect_trace.timing.is_pseudo_stream && (
                        <span className="px-2 py-0.5 rounded-full text-[10px] bg-amber-500/15 text-amber-300 border border-amber-500/30 shrink-0">
                          疑似整包假流式
                        </span>
                      )}
                    </div>

                    <div className="flex items-center gap-3 shrink-0 text-xs">
                      <span className="font-mono text-slate-400">
                        TTFT {item.suspect_trace.timing.ttft_ms.toFixed(0)}ms
                      </span>
                      <span
                        className={`px-2.5 py-0.5 rounded-lg font-mono font-bold border ${scoreBadgeColor}`}
                      >
                        {scored?`行为分 ${item.calibrated_similarity.toFixed(1)}%`:"未评分"}
                      </span>
                    </div>
                  </button>

                  {expanded && (
                    <div className="px-4 pb-4 pt-3 border-t border-slate-800/80 space-y-3 text-xs">
                      <div className="flex flex-wrap gap-x-5 gap-y-2 rounded-lg border border-slate-700 bg-slate-900 px-3 py-2.5">
                        <span className="text-slate-200">采样请求：{[item.official_trace,item.suspect_trace].every(requestCompleted)?"两端均已完成":"请查看两端请求诊断"}</span>
                        <span className={comparison.tone==="error"?"text-rose-300":comparison.tone==="difference"?"text-amber-200":"text-slate-300"}>答案对比：{comparison.label}</span>
                      </div>
                      <div className="text-slate-300 bg-slate-900/90 px-3 py-2 rounded-lg border border-slate-800">
                        <strong className="text-indigo-300">比较依据：</strong>{" "}
                        {probeDisplayNote(item)}
                      </div>

                      <div className="bg-slate-900/60 px-3 py-2 rounded-lg border border-slate-800/70">
                        <div className="text-[11px] text-slate-400 mb-1 font-semibold">
                          动态合成探针 Prompt（展示前 600 字符）：
                        </div>
                        <pre className="whitespace-pre-wrap font-mono text-[11px] text-slate-300 max-h-32 overflow-y-auto">
                          {item.full_prompt.slice(0, 600)}
                          {item.full_prompt.length > 600 ? "\n...[长文本已折叠]..." : ""}
                        </pre>
                      </div>

                      <div className="grid grid-cols-1 lg:grid-cols-2 gap-3">
                        {/* Official Trace Box */}
                        <div className="bg-slate-900/80 border border-emerald-500/25 rounded-xl p-3 space-y-2">
                          <div className="flex flex-wrap justify-between items-center text-[11px] text-emerald-300 font-semibold border-b border-slate-800 pb-1.5">
                            <span>官方原版基准响应</span>
                            <span className="font-mono text-slate-400">
                              TTFT {item.official_trace.timing.ttft_ms.toFixed(0)}ms ·
                              Chunks {item.official_trace.timing.chunk_count} · In{" "}
                              {item.official_trace.usage.input_tokens ?? "-"} / Out{" "}
                              {item.official_trace.usage.output_tokens ?? "-"}
                            </span>
                          </div>

                          <TraceDiagnosticsPanel trace={item.official_trace}/>
                          {item.official_trace.thinking_text && (
                            <div className="bg-slate-950 border border-dashed border-violet-500/30 rounded-lg p-2.5">
                              <div className="text-[10px] font-semibold text-violet-300 mb-1">
                                [协议返回的思考内容或摘要 ·{" "}
                                {item.official_trace.thinking_text.length} 字符]
                              </div>
                              <pre className="whitespace-pre-wrap font-mono text-[11px] text-slate-400 max-h-36 overflow-y-auto">
                                {item.official_trace.thinking_text}
                              </pre>
                            </div>
                          )}

                          {item.official_trace.tool_calls.length > 0 && (
                            <div className="bg-slate-950 border border-sky-500/30 rounded-lg p-2.5 font-mono text-[11px] text-sky-300 overflow-x-auto">
                              {JSON.stringify(
                                item.official_trace.tool_calls,
                                null,
                                2
                              )}
                            </div>
                          )}

                          <pre className="whitespace-pre-wrap font-mono text-xs text-slate-200 max-h-60 overflow-y-auto">
                            {item.official_trace.text || "(空正文)"}
                          </pre>
                        </div>

                        {/* Suspect Trace Box */}
                        <div className="bg-slate-900/80 border border-amber-500/25 rounded-xl p-3 space-y-2">
                          <div className="flex flex-wrap justify-between items-center text-[11px] text-amber-300 font-semibold border-b border-slate-800 pb-1.5">
                            <span>待测提供商响应</span>
                            <span className="font-mono text-slate-400">
                              TTFT {item.suspect_trace.timing.ttft_ms.toFixed(0)}ms ·
                              Chunks {item.suspect_trace.timing.chunk_count} · In{" "}
                              {item.suspect_trace.usage.input_tokens ?? "-"} / Out{" "}
                              {item.suspect_trace.usage.output_tokens ?? "-"}
                            </span>
                          </div>

                          <TraceDiagnosticsPanel trace={item.suspect_trace}/>
                          {item.suspect_trace.thinking_text && (
                            <div className="bg-slate-950 border border-dashed border-violet-500/30 rounded-lg p-2.5">
                              <div className="text-[10px] font-semibold text-violet-300 mb-1">
                                [
                                {item.suspect_trace.has_faked_think_tag
                                  ? "正文内嵌 <think> 标签"
                                  : "协议返回的思考内容或摘要"}{" "}
                                · {item.suspect_trace.thinking_text.length} 字符]
                              </div>
                              <pre className="whitespace-pre-wrap font-mono text-[11px] text-slate-400 max-h-36 overflow-y-auto">
                                {item.suspect_trace.thinking_text}
                              </pre>
                            </div>
                          )}

                          {item.suspect_trace.tool_calls.length > 0 && (
                            <div className="bg-slate-950 border border-sky-500/30 rounded-lg p-2.5 font-mono text-[11px] text-sky-300 overflow-x-auto">
                              {JSON.stringify(
                                item.suspect_trace.tool_calls,
                                null,
                                2
                              )}
                            </div>
                          )}

                          {item.suspect_trace.error && (
                            <div className="text-rose-400 font-mono text-xs">
                              样本未参与评分: {item.suspect_trace.error}
                            </div>
                          )}
                            <pre className="whitespace-pre-wrap font-mono text-xs text-slate-200 max-h-60 overflow-y-auto">
                              {item.suspect_trace.text || "(空正文)"}
                            </pre>
                        </div>
                      </div>
                    </div>
                  )}
                </div>
              );
            })
          )}
        </div>
      </div>
    </div>
  );
};
