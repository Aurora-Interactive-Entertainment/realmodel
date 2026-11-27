import { invoke } from "@tauri-apps/api/core";
import { listen, UnlistenFn } from "@tauri-apps/api/event";
import type {
  AuditProgressEvent,
  AuditReport,
  AuditReportListItem,
  AuditTier,
  ConnectionTestResult,
  EphemeralEndpointConfig,
  OfficialBaselineSummary,
  ProtocolType,
  RecordBaselineOnlyRequest,
  StartAuditRequest,
  VerdictLevel,
} from "../types";
import type { PdfPagePayload } from "./pdfExport";

export interface OfficialVendorPreset {
  id: string;
  name: string;
  protocol: ProtocolType;
  base_url: string;
  placeholder_model: string;
}

export const OFFICIAL_PRESETS: OfficialVendorPreset[] = [
  {
    id: "anthropic",
    name: "Anthropic 官方",
    protocol: "anthropic_messages",
    base_url: "https://api.anthropic.com",
    placeholder_model: "claude-sonnet-4-6",
  },
  {
    id: "openai_chat",
    name: "OpenAI 官方 (Chat)",
    protocol: "open_ai_chat",
    base_url: "https://api.openai.com/v1",
    placeholder_model: "gpt-5",
  },
  {
    id: "openai_resp",
    name: "OpenAI 官方 (Responses)",
    protocol: "open_ai_responses",
    base_url: "https://api.openai.com/v1",
    placeholder_model: "gpt-5",
  },
  {
    id: "gemini",
    name: "Google Gemini 官方",
    protocol: "gemini_native",
    base_url: "https://generativelanguage.googleapis.com/v1beta",
    placeholder_model: "gemini-2.5-pro",
  },
  {
    id: "deepseek",
    name: "DeepSeek 官方",
    protocol: "open_ai_chat",
    base_url: "https://api.deepseek.com/v1",
    placeholder_model: "deepseek-reasoner",
  },
  {
    id: "qwen",
    name: "阿里云百炼 Qwen 官方",
    protocol: "open_ai_chat",
    base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1",
    placeholder_model: "qwen-max",
  },
  {
    id: "kimi",
    name: "Kimi (Moonshot) 官方",
    protocol: "open_ai_chat",
    base_url: "https://api.moonshot.cn/v1",
    placeholder_model: "kimi-k3.1-pro",
  },
  {
    id: "minimax",
    name: "MiniMax 官方",
    protocol: "open_ai_chat",
    base_url: "https://api.minimaxi.com/v1",
    placeholder_model: "MiniMax-M3",
  },
  {
    id: "zhipu",
    name: "智谱 GLM 官方",
    protocol: "open_ai_chat",
    base_url: "https://open.bigmodel.cn/api/paas/v4",
    placeholder_model: "glm-5",
  },
];

export const PROTOCOL_LABELS: Record<ProtocolType, string> = {
  open_ai_chat: "OpenAI Chat (/v1/chat/completions)",
  open_ai_responses: "OpenAI Responses (/v1/responses)",
  anthropic_messages: "Anthropic Messages (/v1/messages)",
  gemini_native: "Google Gemini Native (v1beta)",
};

export const TIER_META: Record<
  AuditTier,
  { title: string; subtitle: string; badge: string }
> = {
  quick: {
    title: "Quick 快速摸底",
    subtitle: "约 18 条核心短探针 · 30~60 秒 · 快速识破模型替换与假协议",
    badge: "省流极速",
  },
  standard: {
    title: "Standard 标准验真",
    subtitle: "约 46 条全六维探针 · 含长上下文深水区与 ≥15% 掺水聚类",
    badge: "推荐默认",
  },
  deep: {
    title: "Deep 深度取证",
    subtitle: "约 96 条高密度采样 · 窄置信区间，抓拍低比特量化与隐蔽掺水",
    badge: "高精度取证",
  },
};

export function getVerdictStyle(verdict: VerdictLevel) {
  switch (verdict) {
    case "inconclusive":
      return {
        label: "证据不足 · 无法判断",
        textClass: "text-slate-300",
        bgClass: "bg-slate-500/15 border-slate-500/40 text-slate-300",
        borderTop: "border-t-slate-500",
        hex: "#94a3b8",
      };
    case "authentic":
      return {
        label: "行为高度一致",
        textClass: "text-emerald-400",
        bgClass: "bg-emerald-500/15 border-emerald-500/40 text-emerald-300",
        borderTop: "border-t-emerald-500",
        hex: "#10b981",
      };
    case "quantized_or_modified":
      return {
        label: "存在一致性差异",
        textClass: "text-amber-400",
        bgClass: "bg-amber-500/15 border-amber-500/40 text-amber-300",
        borderTop: "border-t-amber-500",
        hex: "#f59e0b",
      };
    case "diluted_pool":
      return {
        label: "疑似混合渠道",
        textClass: "text-orange-400",
        bgClass: "bg-orange-500/15 border-orange-500/40 text-orange-300",
        borderTop: "border-t-orange-500",
        hex: "#f97316",
      };
    case "spoofed_or_replaced":
      return {
        label: "行为显著不一致",
        textClass: "text-rose-400",
        bgClass: "bg-rose-500/15 border-rose-500/40 text-rose-300",
        borderTop: "border-t-rose-500",
        hex: "#ef4444",
      };
  }
}

export function formatReportScore(report: Pick<AuditReport, "verdict" | "calibrated_similarity">): string {
  return report.verdict === "inconclusive" ? "无法判断" : `${report.calibrated_similarity.toFixed(1)}%`;
}

export const BASELINE_PROBE_REVISION = 2;

export const api = {
  testConnection: (endpoint: EphemeralEndpointConfig) =>
    invoke<ConnectionTestResult>("test_connection", { endpoint }),

  startAudit: (req: StartAuditRequest) =>
    invoke<AuditReport>("start_audit", { req }),

  recordOfficialBaseline: (req: RecordBaselineOnlyRequest) =>
    invoke<OfficialBaselineSummary>("record_official_baseline", { req }),

  cancelRunningTask: () => invoke<void>("cancel_running_task"),

  listOfficialBaselines: () =>
    invoke<OfficialBaselineSummary[]>("list_official_baselines"),

  renameOfficialBaseline: (baselineId: string, newName: string) =>
    invoke<void>("rename_official_baseline", { baselineId, newName }),

  deleteOfficialBaseline: (baselineId: string) =>
    invoke<void>("delete_official_baseline", { baselineId }),

  exportOfficialBaselineDialog: (baselineId: string) =>
    invoke<string | null>("export_official_baseline_dialog", { baselineId }),

  importOfficialBaselineDialog: () =>
    invoke<OfficialBaselineSummary | null>("import_official_baseline_dialog"),

  listAuditReports: () => invoke<AuditReportListItem[]>("list_audit_reports"),

  getAuditReport: (reportId: string) =>
    invoke<AuditReport>("get_audit_report", { reportId }),

  deleteAuditReport: (reportId: string) =>
    invoke<void>("delete_audit_report", { reportId }),

  exportReportDialog: (reportId: string, format: "html" | "markdown" | "json") =>
    invoke<string | null>("export_report_dialog", { reportId, format }),

  savePngCardDialog: (defaultName: string, dataUrlOrB64: string) =>
    invoke<string | null>("save_png_card_dialog", { defaultName, dataUrlOrB64 }),

  savePdfReportDialog: (defaultName: string, pages: PdfPagePayload[]) =>
    invoke<string | null>("save_pdf_report_dialog", { defaultName, pages }),

  onAuditProgress: (
    handler: (ev: AuditProgressEvent) => void
  ): Promise<UnlistenFn> =>
    listen<AuditProgressEvent>("audit-progress", (event) =>
      handler(event.payload)
    ),
};
