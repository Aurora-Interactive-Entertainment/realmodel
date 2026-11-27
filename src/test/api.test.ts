import { beforeEach, describe, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { api, formatReportScore, getVerdictStyle, OFFICIAL_PRESETS } from "../lib/api";
import { escapeHtml } from "../lib/security";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));
beforeEach(() => vi.clearAllMocks());

describe("桌面命令契约", () => {
  it("映射 CRUD、导出和取消命令及参数", async () => {
    const cases: Array<[() => unknown, string, unknown?]> = [
      [() => api.listOfficialBaselines(), "list_official_baselines"],
      [() => api.listAuditReports(), "list_audit_reports"],
      [() => api.cancelRunningTask(), "cancel_running_task"],
      [() => api.renameOfficialBaseline("b", "新名称"), "rename_official_baseline", { baselineId: "b", newName: "新名称" }],
      [() => api.deleteOfficialBaseline("b"), "delete_official_baseline", { baselineId: "b" }],
      [() => api.exportOfficialBaselineDialog("b"), "export_official_baseline_dialog", { baselineId: "b" }],
      [() => api.importOfficialBaselineDialog(), "import_official_baseline_dialog"],
      [() => api.getAuditReport("r"), "get_audit_report", { reportId: "r" }],
      [() => api.deleteAuditReport("r"), "delete_audit_report", { reportId: "r" }],
      [() => api.exportReportDialog("r", "json"), "export_report_dialog", { reportId: "r", format: "json" }],
      [() => api.savePngCardDialog("报告", "data"), "save_png_card_dialog", { defaultName: "报告", dataUrlOrB64: "data" }],
      [() => api.savePdfReportDialog("报告", []), "save_pdf_report_dialog", { defaultName: "报告", pages: [] }],
    ];
    for (const [run, command, args] of cases) {
      await run();
      expect(vi.mocked(invoke).mock.calls.at(-1)).toEqual(args === undefined ? [command] : [command,args]);
    }
  });
  it("保留请求对象、传递进度并返回取消监听函数", async () => {
    const endpoint = { label: "测试", protocol: "open_ai_chat" as const, base_url: "https://example.com", model_id: "fixture", api_key: "secret" };
    await api.testConnection(endpoint);
    expect(invoke).toHaveBeenLastCalledWith("test_connection", { endpoint });
    const req = { suspect: endpoint, official: { mode: "saved_baseline" as const, baseline_id: "b", strategy: "snapshot_lock" as const }, tier: "quick" as const, enable_vision: false, force_full_run: false };
    await api.startAudit(req);
    expect(invoke).toHaveBeenLastCalledWith("start_audit", { req });
    const record = { baseline_name: "基准", official: endpoint, tier: "quick" as const, enable_vision: false };
    await api.recordOfficialBaseline(record);
    expect(invoke).toHaveBeenLastCalledWith("record_official_baseline", { req: record });
    const stop = vi.fn();
    vi.mocked(listen).mockResolvedValue(stop);
    const handler = vi.fn();
    expect(await api.onAuditProgress(handler)).toBe(stop);
    const listener = vi.mocked(listen).mock.calls[0][1];
    listener({ event: "audit-progress", id: 1, payload: { phase: "completed" } });
    expect(handler).toHaveBeenCalledWith({ phase: "completed" });
  });
});

it("每种裁决有明确样式，外部标题不能注入 HTML", () => {
  for (const verdict of ["inconclusive","authentic","quantized_or_modified","diluted_pool","spoofed_or_replaced"] as const) {
    expect(getVerdictStyle(verdict).label.length).toBeGreaterThan(0);
  }
  expect(escapeHtml('<img src="x" onerror=\'attack()\'>&')).toBe("&lt;img src=&quot;x&quot; onerror=&#39;attack()&#39;&gt;&amp;");
  expect(escapeHtml("正常中文")).toBe("正常中文");
  expect(formatReportScore({verdict:"inconclusive",calibrated_similarity:99})).toBe("无法判断");
  expect(OFFICIAL_PRESETS.every((preset) => new URL(preset.base_url).protocol === "https:")).toBe(true);
});
