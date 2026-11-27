import React, { useCallback, useEffect, useState } from "react";
import {
  Database,
  FileBarChart2,
  Fingerprint,
  SlidersHorizontal,
  XCircle,
} from "lucide-react";
import { api } from "./lib/api";
import type {
  AuditProgressEvent,
  AuditReport,
  AuditReportListItem,
  OfficialBaselineSummary,
  RecordBaselineOnlyRequest,
  StartAuditRequest,
} from "./types";
import { AuditWizardView } from "./components/AuditWizardView";
import { LiveMonitorModal } from "./components/LiveMonitorModal";
import { ReportDetailView } from "./components/ReportDetailView";
import { BaselinesManagerView } from "./components/BaselinesManagerView";
import { ReportsHistoryView } from "./components/ReportsHistoryView";

type NavTab = "wizard" | "reports" | "baselines" | "report_detail";

export const App: React.FC = () => {
  const [activeTab, setActiveTab] = useState<NavTab>("wizard");
  const [baselines, setBaselines] = useState<OfficialBaselineSummary[]>([]);
  const [reports, setReports] = useState<AuditReportListItem[]>([]);
  const [currentReport, setCurrentReport] = useState<AuditReport | null>(null);
  const [preselectedBaselineId, setPreselectedBaselineId] = useState<
    string | null
  >(null);

  // Running audit / baseline recording monitor state
  const [isRunning, setIsRunning] = useState(false);
  const [runningTitle, setRunningTitle] = useState("");
  const [latestProgress, setLatestProgress] =
    useState<AuditProgressEvent | null>(null);
  const [progressLogs, setProgressLogs] = useState<AuditProgressEvent[]>([]);
  const [globalError, setGlobalError] = useState<string | null>(null);

  const refreshData = useCallback(async () => {
    try {
      const [bList, rList] = await Promise.all([
        api.listOfficialBaselines(),
        api.listAuditReports(),
      ]);
      setBaselines(bList);
      setReports(rList);
    } catch (e) {
      setGlobalError(`读取本地数据库失败：${String(e)}`);
    }
  }, []);

  useEffect(() => {
    void refreshData();
  }, [refreshData]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let disposed = false;
    api
      .onAuditProgress((ev) => {
        setLatestProgress(ev);
        setProgressLogs((prev) => [...prev.slice(-80), ev]);
      })
      .then((fn) => {
        if (disposed) fn();
        else unlisten = fn;
      })
      .catch(() => {});

    return () => {
      disposed = true;
      if (unlisten) unlisten();
    };
  }, []);

  const handleLaunchAudit = async (req: StartAuditRequest) => {
    setGlobalError(null);
    setProgressLogs([]);
    setLatestProgress(null);
    setRunningTitle(
      `正在验真：${req.suspect.label} (${req.suspect.model_id})`
    );
    setIsRunning(true);
    try {
      const report = await api.startAudit(req);
      await refreshData();
      setCurrentReport(report);
      setActiveTab("report_detail");
    } catch (e) {
      setGlobalError(String(e));
      throw e;
    } finally {
      setIsRunning(false);
    }
  };

  const handleRecordBaselineOnly = async (req: RecordBaselineOnlyRequest) => {
    setGlobalError(null);
    setProgressLogs([]);
    setLatestProgress(null);
    setRunningTitle(`正在采集官方基准：${req.baseline_name}`);
    setIsRunning(true);
    try {
      await api.recordOfficialBaseline(req);
      await refreshData();
    } catch (e) {
      setGlobalError(String(e));
      throw e;
    } finally {
      setIsRunning(false);
    }
  };

  const handleCancelRunning = async () => {
    try {
      await api.cancelRunningTask();
    } catch {
      // ignore
    }
  };

  const handleOpenReport = async (reportId: string) => {
    setGlobalError(null);
    try {
      const rep = await api.getAuditReport(reportId);
      setCurrentReport(rep);
      setActiveTab("report_detail");
    } catch (e) {
      setGlobalError(`加载报告详情失败：${String(e)}`);
    }
  };

  const handleDeleteReport = async (reportId: string) => {
    await api.deleteAuditReport(reportId);
    await refreshData();
  };

  return (
    <div className="min-h-screen flex flex-col bg-[#070b14] text-slate-100">
      {/* Top App Navigation Header */}
      <header className="sticky top-0 z-30 bg-slate-950/90 backdrop-blur-md border-b border-slate-800/90 px-6 py-3">
        <div className="max-w-7xl mx-auto flex flex-wrap items-center justify-between gap-4">
          <div className="flex items-center gap-3">
            <div className="w-9 h-9 rounded-xl bg-gradient-to-br from-indigo-500 to-emerald-500 flex items-center justify-center shadow-lg shadow-indigo-950/50">
              <Fingerprint className="w-5 h-5 text-white" />
            </div>
            <div>
              <div className="flex items-center gap-2">
                <span className="text-base font-black tracking-tight text-white">
                  RealModel
                </span>
                <span className="text-[10px] font-mono px-2 py-0.5 rounded-full bg-indigo-500/20 text-indigo-300 border border-indigo-500/30">
                  v0.1 · Tauri v2 Native
                </span>
              </div>
              <p className="text-[11px] text-slate-400">
                大模型同源验真与官方自洽校准相似度取证系统
              </p>
            </div>
          </div>

          <nav className="flex items-center gap-1.5 bg-slate-900 p-1 rounded-xl border border-slate-800 text-xs">
            <button
              onClick={() => setActiveTab("wizard")}
              className={`inline-flex items-center gap-1.5 px-3.5 py-2 rounded-lg font-semibold transition cursor-pointer ${
                activeTab === "wizard"
                  ? "bg-indigo-600 text-white shadow"
                  : "text-slate-400 hover:text-slate-200"
              }`}
            >
              <SlidersHorizontal className="w-3.5 h-3.5" />
              新建验真工作台
            </button>

            <button
              onClick={() => setActiveTab("reports")}
              className={`inline-flex items-center gap-1.5 px-3.5 py-2 rounded-lg font-semibold transition cursor-pointer ${
                activeTab === "reports" || activeTab === "report_detail"
                  ? "bg-indigo-600 text-white shadow"
                  : "text-slate-400 hover:text-slate-200"
              }`}
            >
              <FileBarChart2 className="w-3.5 h-3.5" />
              历史报告与横评 ({reports.length})
            </button>

            <button
              onClick={() => setActiveTab("baselines")}
              className={`inline-flex items-center gap-1.5 px-3.5 py-2 rounded-lg font-semibold transition cursor-pointer ${
                activeTab === "baselines"
                  ? "bg-indigo-600 text-white shadow"
                  : "text-slate-400 hover:text-slate-200"
              }`}
            >
              <Database className="w-3.5 h-3.5" />
              官方基准资产库 ({baselines.length})
            </button>
          </nav>
        </div>
      </header>

      {/* Main Content Container */}
      <main className="flex-1 max-w-7xl w-full mx-auto px-6 py-6">
        {globalError && (
          <div className="mb-5 bg-rose-500/15 border border-rose-500/40 text-rose-200 px-4 py-3 rounded-xl text-xs flex items-center justify-between gap-3">
            <div className="flex items-center gap-2">
              <XCircle className="w-4 h-4 text-rose-400 shrink-0" />
              <span>{globalError}</span>
            </div>
            <button
              onClick={() => setGlobalError(null)}
              className="text-rose-300 hover:text-white cursor-pointer"
            >
              关闭
            </button>
          </div>
        )}

        {activeTab === "wizard" && (
          <AuditWizardView
            baselines={baselines}
            preselectedBaselineId={preselectedBaselineId}
            onLaunchAudit={handleLaunchAudit}
            onJumpToBaselines={() => setActiveTab("baselines")}
          />
        )}

        {activeTab === "baselines" && (
          <BaselinesManagerView
            baselines={baselines}
            onRefresh={refreshData}
            onSelectForAudit={(bid) => {
              setPreselectedBaselineId(bid);
              setActiveTab("wizard");
            }}
            onRecordOfficialOnly={handleRecordBaselineOnly}
          />
        )}

        {activeTab === "reports" && (
          <ReportsHistoryView
            reports={reports}
            onOpenReport={handleOpenReport}
            onDeleteReport={handleDeleteReport}
          />
        )}

        {activeTab === "report_detail" && currentReport && (
          <ReportDetailView
            report={currentReport}
            onBack={() => setActiveTab("reports")}
          />
        )}
      </main>

      <LiveMonitorModal
        open={isRunning}
        title={runningTitle}
        latestEvent={latestProgress}
        eventLogs={progressLogs}
        onCancel={handleCancelRunning}
      />
    </div>
  );
};

export default App;
