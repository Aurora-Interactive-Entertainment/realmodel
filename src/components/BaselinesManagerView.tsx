import React, { useState } from "react";
import {
  Database,
  Download,
  Edit3,
  Eye,
  EyeOff,
  Play,
  Plus,
  Trash2,
  Upload,
} from "lucide-react";
import {
  api,
  OFFICIAL_PRESETS,
  PROTOCOL_LABELS,
  TIER_META,
} from "../lib/api";
import type {
  AuditTier,
  OfficialBaselineSummary,
  ProtocolType,
  RecordBaselineOnlyRequest,
} from "../types";

interface BaselinesManagerViewProps {
  baselines: OfficialBaselineSummary[];
  onRefresh: () => Promise<void>;
  onSelectForAudit: (baselineId: string) => void;
  onRecordOfficialOnly: (req: RecordBaselineOnlyRequest) => Promise<void>;
}

export const BaselinesManagerView: React.FC<BaselinesManagerViewProps> = ({
  baselines,
  onRefresh,
  onSelectForAudit,
  onRecordOfficialOnly,
}) => {
  const [showRecordDrawer, setShowRecordDrawer] = useState(false);
  const [baselineName, setBaselineName] = useState("");
  const [protocol, setProtocol] =
    useState<ProtocolType>("anthropic_messages");
  const [baseUrl, setBaseUrl] = useState("https://api.anthropic.com");
  const [modelId, setModelId] = useState("claude-sonnet-4-6");
  const [apiKey, setApiKey] = useState("");
  const [showKey, setShowKey] = useState(false);
  const [tier, setTier] = useState<AuditTier>("standard");
  const [enableVision, setEnableVision] = useState(false);
  const [customSeed, setCustomSeed] = useState("");
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameText, setRenameText] = useState("");
  const [statusMsg, setStatusMsg] = useState<string | null>(null);

  const handleImport = async () => {
    setStatusMsg(null);
    try {
      const imported = await api.importOfficialBaselineDialog();
      if (imported) {
        await onRefresh();
        setStatusMsg(`已成功导入官方基准「${imported.name}」（共 ${imported.probe_count} 条探针）`);
      }
    } catch (e) {
      setStatusMsg(`导入失败：${String(e)}`);
    }
  };

  const handleExport = async (b: OfficialBaselineSummary) => {
    setStatusMsg(null);
    try {
      const path = await api.exportOfficialBaselineDialog(b.id);
      if (path) {
        setStatusMsg(`已导出脱敏基准包至：${path}`);
      }
    } catch (e) {
      setStatusMsg(`导出失败：${String(e)}`);
    }
  };

  const handleDelete = async (b: OfficialBaselineSummary) => {
    if (!window.confirm(`确认删除基准「${b.name}」？已保存的报告仍会保留。`)) return;
    try { await api.deleteOfficialBaseline(b.id); await onRefresh(); }
    catch (error) { setStatusMsg(`删除失败：${String(error)}`); }
  };

  const handleSaveRename = async (id: string) => {
    if (!renameText.trim()) return;
    try {
      await api.renameOfficialBaseline(id, renameText.trim());
      setRenamingId(null);
      await onRefresh();
    } catch (error) { setStatusMsg(`重命名失败：${String(error)}`); }
  };

  const handleLaunchRecord = async () => {
    if (!baseUrl.trim() || !modelId.trim()) {
      setStatusMsg("请填写官方接口地址与模型 ID");
      return;
    }
    setStatusMsg(null);
    try {
    await onRecordOfficialOnly({
      baseline_name:
        baselineName.trim() || `${modelId.trim()} (${TIER_META[tier].title})`,
      official: {
        label: "官方基准录制",
        protocol,
        base_url: baseUrl.trim(),
        model_id: modelId.trim(),
        api_key: apiKey,
      },
      tier,
      enable_vision: enableVision,
      custom_seed: customSeed.trim() || null,
    });
    setShowRecordDrawer(false);
    } catch (error) { setStatusMsg(`采集失败：${String(error)}`); }
    finally { setApiKey(""); }
  };

  return (
    <div className="space-y-5">
      <div className="bg-slate-900/90 border border-slate-800 rounded-2xl p-5 flex flex-wrap items-center justify-between gap-4">
        <div>
          <h2 className="text-lg font-bold text-slate-100">
            官方原版模型基准资产库（免凭据永久复用）
          </h2>
          <p className="text-xs text-slate-400 mt-0.5">
            仅存储官方模型的探针题目、响应分布、Tokenizer 计量与双次自洽波动基线，不含任何 API Key，可安全跨设备分享。
          </p>
        </div>

        <div className="flex items-center gap-2.5">
          <button
            onClick={handleImport}
            className="inline-flex items-center gap-1.5 px-3.5 py-2 rounded-xl text-xs font-medium bg-slate-800 hover:bg-slate-700 text-slate-200 border border-slate-700 transition cursor-pointer"
          >
            <Upload className="w-3.5 h-3.5 text-sky-400" />
            导入 .realbase.json
          </button>

          <button
            onClick={() => setShowRecordDrawer(!showRecordDrawer)}
            className="inline-flex items-center gap-1.5 px-4 py-2 rounded-xl text-xs font-bold bg-indigo-600 hover:bg-indigo-500 text-white transition cursor-pointer"
          >
            <Plus className="w-4 h-4" />
            单独采集新官方基准
          </button>
        </div>
      </div>

      {statusMsg && (
        <div className="bg-indigo-500/15 border border-indigo-500/40 text-indigo-200 px-4 py-2.5 rounded-xl text-xs">
          {statusMsg}
        </div>
      )}

      {showRecordDrawer && (
        <div className="bg-slate-900 border border-indigo-500/40 rounded-2xl p-5 space-y-4">
          <div className="flex items-center justify-between">
            <h3 className="text-sm font-bold text-slate-100">
              连接官方接口录制新基准快照（API Key 用完即焚）
            </h3>
            <div className="flex flex-wrap gap-1.5">
              {OFFICIAL_PRESETS.map((p) => (
                <button
                  key={p.id}
                  type="button"
                  onClick={() => {
                    setProtocol(p.protocol);
                    setBaseUrl(p.base_url);
                    setModelId(p.placeholder_model);
                  }}
                  className="px-2.5 py-1 rounded-lg text-[11px] bg-slate-950 hover:bg-slate-800 border border-slate-800 text-slate-300 cursor-pointer"
                >
                  {p.name}
                </button>
              ))}
            </div>
          </div>

          <div className="grid grid-cols-1 md:grid-cols-3 gap-3 text-xs">
            <div>
              <label className="block text-slate-300 mb-1">基准显示名称</label>
              <input
                type="text"
                value={baselineName}
                onChange={(e) => setBaselineName(e.target.value)}
                placeholder="如 Claude Sonnet 4.6 官方标准基线"
                className="w-full bg-slate-950 border border-slate-800 rounded-xl px-3 py-2 text-slate-100"
              />
            </div>
            <div>
              <label className="block text-slate-300 mb-1">协议类型</label>
              <select
                value={protocol}
                onChange={(e) => setProtocol(e.target.value as ProtocolType)}
                className="w-full bg-slate-950 border border-slate-800 rounded-xl px-3 py-2 text-slate-100"
              >
                {Object.entries(PROTOCOL_LABELS).map(([k, v]) => (
                  <option key={k} value={k}>
                    {v}
                  </option>
                ))}
              </select>
            </div>
            <div>
              <label className="block text-slate-300 mb-1">采样档位</label>
              <select
                value={tier}
                onChange={(e) => setTier(e.target.value as AuditTier)}
                className="w-full bg-slate-950 border border-slate-800 rounded-xl px-3 py-2 text-slate-100"
              >
                <option value="quick">Quick 快速摸底 (~18探针)</option>
                <option value="standard">Standard 标准验真 (~46探针)</option>
                <option value="deep">Deep 深度取证 (~96探针)</option>
              </select>
            </div>
          </div>

          <div className="grid grid-cols-1 md:grid-cols-3 gap-3 text-xs">
            <div>
              <label className="block text-slate-300 mb-1">官方 Base URL</label>
              <input
                type="text"
                value={baseUrl}
                onChange={(e) => setBaseUrl(e.target.value)}
                className="w-full bg-slate-950 border border-slate-800 rounded-xl px-3 py-2 font-mono text-slate-100"
              />
            </div>
            <div>
              <label className="block text-slate-300 mb-1">官方模型 ID</label>
              <input
                type="text"
                value={modelId}
                onChange={(e) => setModelId(e.target.value)}
                className="w-full bg-slate-950 border border-slate-800 rounded-xl px-3 py-2 font-mono text-slate-100"
              />
            </div>
            <div>
              <label className="block text-slate-300 mb-1">
                单次内存态 API Key（不保存）
              </label>
              <div className="relative">
                <input
                  type={showKey ? "text" : "password"}
                  value={apiKey}
                  onChange={(e) => setApiKey(e.target.value)}
                  placeholder="sk-..."
                  className="w-full bg-slate-950 border border-slate-800 rounded-xl pl-3 pr-9 py-2 font-mono text-slate-100"
                />
                <button
                  type="button"
                  onClick={() => setShowKey(!showKey)}
                  aria-label={showKey ? "隐藏密钥" : "显示密钥"}
                  className="absolute right-2.5 top-1/2 -translate-y-1/2 text-slate-400 cursor-pointer"
                >
                  {showKey ? (
                    <EyeOff className="w-4 h-4" />
                  ) : (
                    <Eye className="w-4 h-4" />
                  )}
                </button>
              </div>
            </div>
          </div>

          <div className="flex flex-wrap items-center justify-between gap-3 pt-2 border-t border-slate-800 text-xs">
            <div className="flex items-center gap-4">
              <label className="inline-flex items-center gap-2 text-slate-300 cursor-pointer">
                <input
                  type="checkbox"
                  checked={enableVision}
                  onChange={(e) => setEnableVision(e.target.checked)}
                />
                包含多模态合成网格图像探针
              </label>
              <input
                type="text"
                value={customSeed}
                onChange={(e) => setCustomSeed(e.target.value)}
                placeholder="自定义私有种子(可选)"
                className="bg-slate-950 border border-slate-800 rounded-lg px-2.5 py-1 font-mono text-slate-200"
              />
            </div>
            <div className="flex gap-2">
              <button
                type="button"
                onClick={() => setShowRecordDrawer(false)}
                className="px-3.5 py-1.5 rounded-lg bg-slate-800 text-slate-300 cursor-pointer"
              >
                取消
              </button>
              <button
                type="button"
                onClick={handleLaunchRecord}
                className="px-4 py-1.5 rounded-lg font-bold bg-emerald-600 hover:bg-emerald-500 text-white cursor-pointer"
              >
                开始采集并入库
              </button>
            </div>
          </div>
        </div>
      )}

      {baselines.length === 0 ? (
        <div className="bg-slate-900/60 border border-dashed border-slate-800 rounded-2xl p-12 text-center space-y-2">
          <Database className="w-10 h-10 text-slate-600 mx-auto" />
          <div className="text-sm font-semibold text-slate-300">
            尚无本地官方模型基准数据
          </div>
          <p className="text-xs text-slate-500">
            在「新建验真工作台」跑过一次官方模型后会自动沉淀于此，也可点击右上角直接采集或导入基准包。
          </p>
        </div>
      ) : (
        <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
          {baselines.map((b) => (
            <div
              key={b.id}
              className="bg-slate-900/90 border border-slate-800 rounded-2xl p-5 flex flex-col justify-between space-y-4 hover:border-slate-700 transition"
            >
              <div className="space-y-2.5">
                <div className="flex items-start justify-between gap-2">
                  {renamingId === b.id ? (
                    <div className="flex items-center gap-2 flex-1">
                      <input
                        type="text"
                        value={renameText}
                        onChange={(e) => setRenameText(e.target.value)}
                        className="flex-1 bg-slate-950 border border-indigo-500 rounded-lg px-2.5 py-1 text-xs text-slate-100"
                      />
                      <button
                        onClick={() => handleSaveRename(b.id)}
                        className="px-2.5 py-1 rounded-lg text-xs bg-indigo-600 text-white cursor-pointer"
                      >
                        保存
                      </button>
                    </div>
                  ) : (
                    <h3 className="text-base font-bold text-slate-100">
                      {b.name}
                    </h3>
                  )}
                  <span className="px-2.5 py-0.5 rounded-full text-[11px] bg-indigo-500/15 text-indigo-300 border border-indigo-500/30 shrink-0">
                    {TIER_META[b.tier].title}
                  </span>
                </div>

                <div className="grid grid-cols-2 gap-2 text-xs text-slate-400 bg-slate-950/70 rounded-xl p-3 border border-slate-800/80">
                  <div>
                    模型: <code className="text-emerald-300">{b.model_id}</code>
                  </div>
                  <div>
                    探针数:{" "}
                    <strong className="text-slate-200">{b.probe_count} 条</strong>
                  </div>
                  <div className="col-span-2 truncate">
                    协议: <span className="text-slate-300">{PROTOCOL_LABELS[b.protocol]}</span>
                  </div>
                  <div>
                    种子: <code className="text-slate-300">#{b.seed_hex}</code>
                  </div>
                  <div>录制于: {b.created_at}</div>
                </div>

                <div className="flex flex-wrap gap-1.5 text-[11px]">
                  {b.supports_logprobs && (
                    <span className="px-2 py-0.5 rounded-md bg-sky-500/15 text-sky-300">
                      已含 Logprobs 基线
                    </span>
                  )}
                  {b.supports_native_thinking && (
                    <span className="px-2 py-0.5 rounded-md bg-violet-500/15 text-violet-300">
                      已含原生 Thinking 基线
                    </span>
                  )}
                  {b.enable_vision && (
                    <span className="px-2 py-0.5 rounded-md bg-amber-500/15 text-amber-300">
                      含多模态视觉网格
                    </span>
                  )}
                </div>
              </div>

              <div className="pt-3 border-t border-slate-800 flex flex-wrap items-center justify-between gap-2">
                <button
                  onClick={() => onSelectForAudit(b.id)}
                  className="inline-flex items-center gap-1.5 px-3.5 py-1.5 rounded-lg text-xs font-bold bg-emerald-600/20 text-emerald-300 border border-emerald-500/40 hover:bg-emerald-600/30 transition cursor-pointer"
                >
                  <Play className="w-3.5 h-3.5 fill-current" />
                  免配以此基准测新渠道
                </button>

                <div className="flex items-center gap-1.5">
                  <button
                    onClick={() => {
                      setRenamingId(b.id);
                      setRenameText(b.name);
                    }}
                    title="重命名"
                    className="p-1.5 rounded-lg bg-slate-800 hover:bg-slate-700 text-slate-300 cursor-pointer"
                  >
                    <Edit3 className="w-3.5 h-3.5" />
                  </button>
                  <button
                    onClick={() => handleExport(b)}
                    title="导出脱敏 .realbase.json"
                    className="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-lg text-xs bg-slate-800 hover:bg-slate-700 text-slate-200 cursor-pointer"
                  >
                    <Download className="w-3.5 h-3.5" />
                    导出
                  </button>
                  <button
                    onClick={() => handleDelete(b)}
                    title="删除基准"
                    className="p-1.5 rounded-lg bg-slate-800 hover:bg-rose-500/20 text-slate-400 hover:text-rose-300 cursor-pointer"
                  >
                    <Trash2 className="w-3.5 h-3.5" />
                  </button>
                </div>
              </div>
            </div>
          ))}
        </div>
      )}
    </div>
  );
};
