import React, { useEffect, useState } from "react";
import {DialectSelect,SamplingPolicyFields} from "./SamplingPolicyFields";
import {DEFAULT_SAMPLING_POLICY,validateSamplingPolicy} from "../lib/sampling";
import {
  CheckCircle2,
  Database,
  Eye,
  EyeOff,
  Loader2,
  Play,
  Radio,
  ShieldCheck,
  Sparkles,
  Wifi,
  XCircle,
} from "lucide-react";
import {
  api,
  BASELINE_PROBE_REVISION,
  OFFICIAL_PRESETS,
  PROTOCOL_LABELS,
  TIER_META,
} from "../lib/api";
import type {
  AuditTier,
  ApiDialect,
  BaselineReuseStrategy,
  ConnectionTestResult,
  EphemeralEndpointConfig,
  OfficialBaselineSummary,
  ProtocolType,
  StartAuditRequest,
} from "../types";

interface AuditWizardViewProps {
  baselines: OfficialBaselineSummary[];
  preselectedBaselineId?: string | null;
  onLaunchAudit: (req: StartAuditRequest) => Promise<void>;
  onJumpToBaselines: () => void;
}

export const AuditWizardView: React.FC<AuditWizardViewProps> = ({
  baselines,
  preselectedBaselineId,
  onLaunchAudit,
  onJumpToBaselines,
}) => {
  const [refMode, setRefMode] = useState<"saved_baseline" | "live_endpoint">(
    baselines.length > 0 ? "saved_baseline" : "live_endpoint"
  );
  const [selectedBaselineId, setSelectedBaselineId] = useState<string>(
    preselectedBaselineId || baselines[0]?.id || ""
  );
  const [reuseStrategy, setReuseStrategy] =
    useState<BaselineReuseStrategy>("snapshot_lock");

  // Official live endpoint state (ephemeral key in React memory only)
  const [offProtocol, setOffProtocol] =
    useState<ProtocolType>("anthropic_messages");
  const [offBaseUrl, setOffBaseUrl] = useState<string>(
    "https://api.anthropic.com"
  );
  const [offModelId, setOffModelId] = useState<string>("claude-sonnet-4-6");
  const [offApiKey, setOffApiKey] = useState<string>("");
  const [showOffKey, setShowOffKey] = useState<boolean>(false);
  const [baselineSaveName, setBaselineSaveName] = useState<string>("");
  const [offConnTesting, setOffConnTesting] = useState<boolean>(false);
  const [offConnResult, setOffConnResult] =
    useState<ConnectionTestResult | null>(null);

  // Suspect provider state (ephemeral key in React memory only)
  const [suspectLabel, setSuspectLabel] = useState<string>("待测提供商渠道 A");
  const [susProtocol, setSusProtocol] = useState<ProtocolType>("open_ai_chat");
  const [susBaseUrl, setSusBaseUrl] = useState<string>("");
  const [susModelId, setSusModelId] = useState<string>("claude-sonnet-4-6");
  const [susApiKey, setSusApiKey] = useState<string>("");
  const [showSusKey, setShowSusKey] = useState<boolean>(false);
  const [susConnTesting, setSusConnTesting] = useState<boolean>(false);
  const [susConnResult, setSusConnResult] =
    useState<ConnectionTestResult | null>(null);

  // Global audit options
  const [tier, setTier] = useState<AuditTier>("standard");
  const [enableVision, setEnableVision] = useState<boolean>(false);
  const [forceFullRun, setForceFullRun] = useState<boolean>(false);
  const [customSeed, setCustomSeed] = useState<string>("");
  const [reportTitle, setReportTitle] = useState<string>("");
  const [validationError, setValidationError] = useState<string | null>(null);
  const [sampling,setSampling]=useState(DEFAULT_SAMPLING_POLICY);
  const [offDialect,setOffDialect]=useState<ApiDialect>("auto");
  const [susDialect,setSusDialect]=useState<ApiDialect>("auto");

  useEffect(() => {
    if (preselectedBaselineId) {
      setRefMode("saved_baseline");
      setSelectedBaselineId(preselectedBaselineId);
      const found = baselines.find((b) => b.id === preselectedBaselineId);
      if (found) {
        setSusModelId(found.model_id);
        setTier(found.tier);
        setEnableVision(found.enable_vision);
      }
    } else if (baselines.length > 0 && !selectedBaselineId) {
      setSelectedBaselineId(baselines[0].id);
    }
  }, [preselectedBaselineId, baselines]);

  const selectedBaseline = baselines.find((b) => b.id === selectedBaselineId);
  const effectiveSampling=refMode==="saved_baseline"?(selectedBaseline?.sampling??DEFAULT_SAMPLING_POLICY):sampling;

  const handleTestOfficial = async () => {
    if (!offBaseUrl.trim() || !offModelId.trim()) {
      setValidationError("请先填写官方接口地址与模型 ID");
      return;
    }
    setValidationError(null);
    setOffConnTesting(true);
    setOffConnResult(null);
    try {
      const cfg: EphemeralEndpointConfig = {
        label: "官方参考端",
        protocol: offProtocol,
        base_url: offBaseUrl.trim(),
        model_id: offModelId.trim(),
        api_key: offApiKey,
        options:{dialect:offDialect,sampling},
      };
      const res = await api.testConnection(cfg);
      setOffConnResult(res);
    } catch (e) {
      setOffConnResult({
        ok: false,
        latency_ms: 0,
        model_echo: offModelId,
        supports_streaming: false,
        supports_logprobs: false,
        supports_native_thinking: false,
        message: String(e),
      });
    } finally {
      setOffConnTesting(false);
    }
  };

  const handleTestSuspect = async () => {
    if (!susBaseUrl.trim() || !susModelId.trim()) {
      setValidationError("请先填写待测提供商接口地址与模型 ID");
      return;
    }
    setValidationError(null);
    setSusConnTesting(true);
    setSusConnResult(null);
    try {
      const cfg: EphemeralEndpointConfig = {
        label: suspectLabel.trim() || "待测渠道",
        protocol: susProtocol,
        base_url: susBaseUrl.trim(),
        model_id: susModelId.trim(),
        api_key: susApiKey,
        options:{dialect:susDialect,sampling:effectiveSampling},
      };
      const res = await api.testConnection(cfg);
      setSusConnResult(res);
    } catch (e) {
      setSusConnResult({
        ok: false,
        latency_ms: 0,
        model_echo: susModelId,
        supports_streaming: false,
        supports_logprobs: false,
        supports_native_thinking: false,
        message: String(e),
      });
    } finally {
      setSusConnTesting(false);
    }
  };

  const handleSubmit = async () => {
    setValidationError(null);
    const policyError=validateSamplingPolicy(effectiveSampling);
    if(policyError){setValidationError(policyError);return;}
    if (!susBaseUrl.trim() || !susModelId.trim()) {
      setValidationError("请完整填写右侧待测提供商的 Base URL 与模型 ID");
      return;
    }

    if (refMode === "saved_baseline") {
      if (!selectedBaselineId) {
        setValidationError("请先选择一个已保存的官方基准，或切换为实时请求官方 API");
        return;
      }
      const rank = { quick: 0, standard: 1, deep: 2 };
      if (!selectedBaseline || selectedBaseline.probe_revision !== BASELINE_PROBE_REVISION) {
        setValidationError("基准版本不兼容，请使用当前版本重新采集");
        return;
      }
      if (rank[tier] > rank[selectedBaseline.tier] || (enableVision && !selectedBaseline.enable_vision)) {
        setValidationError("所选基准无法覆盖当前档位或视觉探针，请降低档位或重新采集基准");
        return;
      }
      try {
      await onLaunchAudit({
        report_title: reportTitle.trim() || null,
        official: {
          mode: "saved_baseline",
          baseline_id: selectedBaselineId,
          strategy: reuseStrategy,
        },
        suspect: {
          label: suspectLabel.trim() || "待测渠道",
          protocol: susProtocol,
          base_url: susBaseUrl.trim(),
          model_id: susModelId.trim(),
          api_key: susApiKey,
          options:{dialect:susDialect,sampling:effectiveSampling},
        },
        tier,
        enable_vision: enableVision,
        force_full_run: forceFullRun,
        custom_seed: customSeed.trim() || null,
      });
      } catch (error) { setValidationError(String(error)); }
      finally { setOffApiKey(""); setSusApiKey(""); }
    } else {
      if (!offBaseUrl.trim() || !offModelId.trim()) {
        setValidationError("请完整填写左侧官方模型的 Base URL 与模型 ID");
        return;
      }
      try {
      await onLaunchAudit({
        report_title: reportTitle.trim() || null,
        official: {
          mode: "live_endpoint",
          endpoint: {
            label: "官方原版基准",
            protocol: offProtocol,
            base_url: offBaseUrl.trim(),
            model_id: offModelId.trim(),
            api_key: offApiKey,
            options:{dialect:offDialect,sampling},
          },
          baseline_save_name: baselineSaveName.trim() || null,
        },
        suspect: {
          label: suspectLabel.trim() || "待测渠道",
          protocol: susProtocol,
          base_url: susBaseUrl.trim(),
          model_id: susModelId.trim(),
          api_key: susApiKey,
          options:{dialect:susDialect,sampling},
        },
        tier,
        enable_vision: enableVision,
        force_full_run: forceFullRun,
        custom_seed: customSeed.trim() || null,
      });
      } catch (error) { setValidationError(String(error)); }
      finally { setOffApiKey(""); setSusApiKey(""); }
    }
  };

  return (
    <div className="space-y-6">
      {/* Top Security Notice Banner */}
      <div className="bg-slate-900/90 border border-slate-800 rounded-2xl px-5 py-3.5 flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-3">
          <div className="w-9 h-9 rounded-xl bg-emerald-500/15 border border-emerald-500/30 flex items-center justify-center text-emerald-400">
            <ShieldCheck className="w-5 h-5" />
          </div>
          <div>
            <div className="text-sm font-semibold text-slate-100">
              跨协议同源指纹对测台 · 零凭据持久化架构
            </div>
            <div className="text-xs text-slate-400">
              API Key 不保存为接口配置，任务结束后清空输入。参考基准保存探针与响应，后续对比可免填参考端配置直接复用。
            </div>
          </div>
        </div>
      </div>

      {validationError && (
        <div className="bg-rose-500/15 border border-rose-500/40 text-rose-200 px-4 py-3 rounded-xl text-sm flex items-center gap-2">
          <XCircle className="w-4 h-4 text-rose-400 shrink-0" />
          <span>{validationError}</span>
        </div>
      )}

      {/* Dual Column Configuration */}
      <div className="grid grid-cols-1 lg:grid-cols-2 gap-6">
        {/* LEFT COLUMN: Official Model Reference */}
        <div className="bg-slate-900/90 border border-slate-800 rounded-2xl p-5 flex flex-col justify-between space-y-4">
          <div className="space-y-4">
            <div className="flex items-center justify-between gap-2">
              <div>
                <span className="text-[11px] font-semibold uppercase tracking-wider text-emerald-400">
                  Reference Ground Truth
                </span>
                <h2 className="text-base font-bold text-slate-100">
                  1. 官方原版参照模型
                </h2>
              </div>

              {/* Mode Switcher */}
              <div className="bg-slate-950 p-1 rounded-xl border border-slate-800 flex text-xs">
                <button
                  type="button"
                  onClick={() => setRefMode("saved_baseline")}
                  className={`px-3 py-1.5 rounded-lg font-medium transition flex items-center gap-1.5 cursor-pointer ${
                    refMode === "saved_baseline"
                      ? "bg-emerald-500/20 text-emerald-300 border border-emerald-500/40"
                      : "text-slate-400 hover:text-slate-200"
                  }`}
                >
                  <Database className="w-3.5 h-3.5" />
                  免配复用基准 ({baselines.length})
                </button>
                <button
                  type="button"
                  onClick={() => setRefMode("live_endpoint")}
                  className={`px-3 py-1.5 rounded-lg font-medium transition flex items-center gap-1.5 cursor-pointer ${
                    refMode === "live_endpoint"
                      ? "bg-indigo-500/20 text-indigo-300 border border-indigo-500/40"
                      : "text-slate-400 hover:text-slate-200"
                  }`}
                >
                  <Radio className="w-3.5 h-3.5" />
                  实时请求官方
                </button>
              </div>
            </div>

            {refMode === "saved_baseline" ? (
              baselines.length === 0 ? (
                <div className="bg-slate-950/70 border border-dashed border-slate-800 rounded-xl p-6 text-center space-y-3">
                  <Database className="w-8 h-8 text-slate-500 mx-auto" />
                  <div className="text-sm font-medium text-slate-300">
                    本地暂无已保存的官方模型基准数据
                  </div>
                  <p className="text-xs text-slate-400 leading-relaxed">
                    请先切换到「实时请求官方」跑一次官方接口（跑完自动归档免配复用），或前往「官方基准库」导入外部{" "}
                    <code className="text-indigo-300">.realbase.json</code> 基准包。
                  </p>
                  <div className="flex justify-center gap-2 pt-1">
                    <button
                      type="button"
                      onClick={() => setRefMode("live_endpoint")}
                      className="px-3.5 py-1.5 rounded-lg text-xs font-medium bg-indigo-600 hover:bg-indigo-500 text-white transition cursor-pointer"
                    >
                      去连接官方模型
                    </button>
                    <button
                      type="button"
                      onClick={onJumpToBaselines}
                      className="px-3.5 py-1.5 rounded-lg text-xs font-medium bg-slate-800 hover:bg-slate-700 text-slate-200 transition cursor-pointer"
                    >
                      导入基准包
                    </button>
                  </div>
                </div>
              ) : (
                <div className="space-y-4">
                  <div>
                    <label className="block text-xs font-medium text-slate-300 mb-1.5">
                      选择本地已缓存的官方基准（零官方 Token 消耗 · 免填 API Key）
                    </label>
                    <select
                      value={selectedBaselineId}
                      onChange={(e) => {
                        setSelectedBaselineId(e.target.value);
                        const found = baselines.find(
                          (b) => b.id === e.target.value
                        );
                        if (found) {
                          setSusModelId(found.model_id);
                           setTier(found.tier);
                           setEnableVision(found.enable_vision);
                        }
                      }}
                      className="w-full bg-slate-950 border border-slate-800 rounded-xl px-3.5 py-2.5 text-sm text-slate-100 focus:outline-none focus:border-emerald-500"
                    >
                      {baselines.map((b) => (
                        <option key={b.id} value={b.id}>
                          {b.name} — [{b.model_id} · {b.probe_count}探针 ·{" "}
                          {b.created_at}]
                        </option>
                      ))}
                    </select>
                  </div>

                  {selectedBaseline && (
                    <div className="bg-slate-950/80 border border-slate-800 rounded-xl p-4 space-y-2.5 text-xs">
                      <div className="flex items-center justify-between">
                        <span className="font-semibold text-emerald-300">
                          {selectedBaseline.name}
                        </span>
                        <span className="font-mono text-slate-400">
                          种子 #{selectedBaseline.seed_hex}
                        </span>
                      </div>
                      <div className="grid grid-cols-2 gap-2 text-slate-300">
                        <div>
                          官方模型:{" "}
                          <code className="text-slate-100">
                            {selectedBaseline.model_id}
                          </code>
                        </div>
                        <div>
                          录制档位:{" "}
                          <span className="text-slate-100">
                            {TIER_META[selectedBaseline.tier].title}
                          </span>
                        </div>
                        <div>
                          协议源:{" "}
                          <span className="text-slate-400">
                            {PROTOCOL_LABELS[selectedBaseline.protocol]}
                          </span>
                        </div>
                        <div>
                          探针样本量:{" "}
                          <span className="text-slate-100">
                            {selectedBaseline.probe_count} 条
                          </span>
                        </div>
                      </div>
                      <div className="flex flex-wrap gap-1.5 pt-1">
                        <span className="px-2 py-0.5 rounded-full bg-emerald-500/15 text-emerald-300 border border-emerald-500/30">
                          含双次自洽波动基线
                        </span>
                        {selectedBaseline.supports_logprobs && (
                          <span className="px-2 py-0.5 rounded-full bg-sky-500/15 text-sky-300 border border-sky-500/30">
                            含官方 Logprobs 分布
                          </span>
                        )}
                        {selectedBaseline.supports_native_thinking && (
                          <span className="px-2 py-0.5 rounded-full bg-violet-500/15 text-violet-300 border border-violet-500/30">
                            含原生 Thinking 轨迹
                          </span>
                        )}
                      </div>
                    </div>
                  )}

                  <div>
                    <label className="block text-xs font-medium text-slate-300 mb-1.5">
                      基准探针重放策略
                    </label>
                    <div className="grid grid-cols-2 gap-2.5 text-xs">
                      <button
                        type="button"
                        onClick={() => setReuseStrategy("snapshot_lock")}
                        className={`p-3 rounded-xl border text-left transition cursor-pointer ${
                          reuseStrategy === "snapshot_lock"
                            ? "bg-emerald-500/10 border-emerald-500/50 text-slate-100"
                            : "bg-slate-950 border-slate-800 text-slate-400"
                        }`}
                      >
                        <div className="font-semibold">快照锁定重放（推荐）</div>
                        <div className="text-[11px] opacity-80 mt-0.5">
                          固定完全一致的私有题目集，适合横向公平对比多家供应商
                        </div>
                      </button>
                      <button
                        type="button"
                        onClick={() => setReuseStrategy("pool_sample")}
                        className={`p-3 rounded-xl border text-left transition cursor-pointer ${
                          reuseStrategy === "pool_sample"
                            ? "bg-emerald-500/10 border-emerald-500/50 text-slate-100"
                            : "bg-slate-950 border-slate-800 text-slate-400"
                        }`}
                      >
                        <div className="font-semibold">题池乱序抽样</div>
                        <div className="text-[11px] opacity-80 mt-0.5">
                          各维度内随机抽样并保留自洽锚点；重放题目仍可能被缓存
                        </div>
                      </button>
                    </div>
                  </div>
                </div>
              )
            ) : (
              <div className="space-y-3.5">
                {/* Quick Official Vendor Templates */}
                <div>
                  <label className="block text-[11px] text-slate-400 mb-1.5">
                    一键填入官方公开接口模板（不含密钥）：
                  </label>
                  <div className="flex flex-wrap gap-1.5">
                    {OFFICIAL_PRESETS.map((p) => (
                      <button
                        key={p.id}
                        type="button"
                        onClick={() => {
                          setOffProtocol(p.protocol);
                      setOffDialect("auto");
                          setOffBaseUrl(p.base_url);
                          setOffModelId(p.placeholder_model);
                          setSusModelId(p.placeholder_model);
                        }}
                        className="px-2.5 py-1 rounded-lg text-xs bg-slate-950 hover:bg-slate-800 border border-slate-800 text-slate-300 transition cursor-pointer"
                      >
                        {p.name}
                      </button>
                    ))}
                  </div>
                </div>

                <div className="grid grid-cols-2 gap-3">
                  <div>
                    <label className="block text-xs font-medium text-slate-300 mb-1">
                      官方接口协议
                    </label>
                    <select
                      value={offProtocol}
                      onChange={(e) =>
                        setOffProtocol(e.target.value as ProtocolType)
                      }
                      className="w-full bg-slate-950 border border-slate-800 rounded-xl px-3 py-2 text-xs text-slate-100 focus:outline-none focus:border-indigo-500"
                    >
                      {Object.entries(PROTOCOL_LABELS).map(([k, lbl]) => (
                        <option key={k} value={k}>
                          {lbl}
                        </option>
                      ))}
                    </select>
                  </div>
                  <div>
                    <label className="block text-xs font-medium text-slate-300 mb-1">
                      官方模型 ID
                    </label>
                    <input
                      type="text"
                      value={offModelId}
                      onChange={(e) => setOffModelId(e.target.value)}
                      placeholder="如 claude-sonnet-4-6"
                      className="w-full bg-slate-950 border border-slate-800 rounded-xl px-3 py-2 text-xs text-slate-100 font-mono focus:outline-none focus:border-indigo-500"
                    />
                  </div>
                </div>

                <div>
                  <label className="block text-xs font-medium text-slate-300 mb-1">
                    官方 Base URL
                  </label>
                  <input
                    type="text"
                    value={offBaseUrl}
                    onChange={(e) => setOffBaseUrl(e.target.value)}
                    placeholder="https://api.anthropic.com"
                    className="w-full bg-slate-950 border border-slate-800 rounded-xl px-3 py-2 text-xs text-slate-100 font-mono focus:outline-none focus:border-indigo-500"
                  />
                </div>

                <div>
                  <div className="flex justify-between items-center mb-1">
                    <label className="text-xs font-medium text-slate-300">
                      官方临时 API Key
                    </label>
                    <span className="text-[11px] text-emerald-400">
                      仅驻留内存 · 绝不保存
                    </span>
                  </div>
                  <div className="relative">
                    <input
                      type={showOffKey ? "text" : "password"}
                      value={offApiKey}
                      onChange={(e) => setOffApiKey(e.target.value)}
                      placeholder="sk-ant-... / sk-..."
                      autoComplete="off"
                      className="w-full bg-slate-950 border border-slate-800 rounded-xl pl-3 pr-9 py-2 text-xs text-slate-100 font-mono focus:outline-none focus:border-indigo-500"
                    />
                    <button
                      type="button"
                      onClick={() => setShowOffKey(!showOffKey)}
                      aria-label={showOffKey ? "隐藏官方密钥" : "显示官方密钥"}
                      className="absolute right-2.5 top-1/2 -translate-y-1/2 text-slate-400 hover:text-slate-200 cursor-pointer"
                    >
                      {showOffKey ? (
                        <EyeOff className="w-4 h-4" />
                      ) : (
                        <Eye className="w-4 h-4" />
                      )}
                    </button>
                  </div>
                </div>

                <div>
                  <label className="block text-xs font-medium text-slate-300 mb-1">
                    自动归档基准名称（可选，方便下次免 Key 直接选用）
                  </label>
                  <input
                    type="text"
                    value={baselineSaveName}
                    onChange={(e) => setBaselineSaveName(e.target.value)}
                    placeholder="留空将自动按 模型名 + 档位 + 时间 命名保存"
                    className="w-full bg-slate-950 border border-slate-800 rounded-xl px-3 py-2 text-xs text-slate-100 focus:outline-none focus:border-indigo-500"
                  />
                </div>
              </div>
            )}
          </div>

          {refMode === "live_endpoint" && (
            <div className="pt-2 border-t border-slate-800/80 flex items-center justify-between gap-3">
              <button
                type="button"
                onClick={handleTestOfficial}
                disabled={offConnTesting}
                className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-medium bg-slate-800 hover:bg-slate-700 text-slate-200 transition cursor-pointer disabled:opacity-50"
              >
                {offConnTesting ? (
                  <Loader2 className="w-3.5 h-3.5 animate-spin" />
                ) : (
                  <Wifi className="w-3.5 h-3.5 text-emerald-400" />
                )}
                测试官方连通性
              </button>
              {offConnResult && (
                <div
                  className={`text-xs truncate flex items-center gap-1 ${
                    offConnResult.ok ? "text-emerald-400" : "text-rose-400"
                  }`}
                >
                  {offConnResult.ok ? (
                    <CheckCircle2 className="w-3.5 h-3.5 shrink-0" />
                  ) : (
                    <XCircle className="w-3.5 h-3.5 shrink-0" />
                  )}
                  <span className="truncate">{offConnResult.message}</span>
                </div>
              )}
            </div>
          )}
        </div>

        {/* RIGHT COLUMN: Suspect Provider Endpoint */}
        <div className="bg-slate-900/90 border border-slate-800 rounded-2xl p-5 flex flex-col justify-between space-y-4">
          <div className="space-y-3.5">
            <div>
              <span className="text-[11px] font-semibold uppercase tracking-wider text-amber-400">
                Suspect Provider Endpoint
              </span>
              <h2 className="text-base font-bold text-slate-100">
                2. 待测第三方提供商配置
              </h2>
              <p className="text-xs text-slate-400 mt-0.5">
                支持与官方端使用不同协议（如官方走 Anthropic 原生，待测中转走 OpenAI 兼容层）。
              </p>
            </div>

            <div className="grid grid-cols-2 gap-3">
              <div>
                <label className="block text-xs font-medium text-slate-300 mb-1">
                  提供商/渠道备注名
                </label>
                <input
                  type="text"
                  value={suspectLabel}
                  onChange={(e) => setSuspectLabel(e.target.value)}
                  placeholder="例如：XX聚合中转特惠组"
                  className="w-full bg-slate-950 border border-slate-800 rounded-xl px-3 py-2 text-xs text-slate-100 focus:outline-none focus:border-amber-500"
                />
              </div>
              <div>
                <label className="block text-xs font-medium text-slate-300 mb-1">
                  待测接口协议
                </label>
                <select
                  value={susProtocol}
                  onChange={(e) =>
                    setSusProtocol(e.target.value as ProtocolType)
                  }
                  className="w-full bg-slate-950 border border-slate-800 rounded-xl px-3 py-2 text-xs text-slate-100 focus:outline-none focus:border-amber-500"
                >
                  {Object.entries(PROTOCOL_LABELS).map(([k, lbl]) => (
                    <option key={k} value={k}>
                      {lbl}
                    </option>
                  ))}
                </select>
              </div>
            </div>

            <div className="grid grid-cols-2 gap-3">
              <div>
                <label className="block text-xs font-medium text-slate-300 mb-1">
                  待测 Base URL
                </label>
                <input
                  type="text"
                  value={susBaseUrl}
                  onChange={(e) => setSusBaseUrl(e.target.value)}
                  placeholder="https://api.provider-xxx.com/v1"
                  className="w-full bg-slate-950 border border-slate-800 rounded-xl px-3 py-2 text-xs text-slate-100 font-mono focus:outline-none focus:border-amber-500"
                />
              </div>
              <div>
                <label className="block text-xs font-medium text-slate-300 mb-1">
                  待测模型 ID
                </label>
                <input
                  type="text"
                  value={susModelId}
                  onChange={(e) => setSusModelId(e.target.value)}
                  placeholder="如 claude-sonnet-4-6"
                  className="w-full bg-slate-950 border border-slate-800 rounded-xl px-3 py-2 text-xs text-slate-100 font-mono focus:outline-none focus:border-amber-500"
                />
              </div>
            </div>

            <div>
              <div className="flex justify-between items-center mb-1">
                <label className="text-xs font-medium text-slate-300">
                  待测渠道临时 API Key
                </label>
                <span className="text-[11px] text-emerald-400">
                  仅驻留内存 · 绝不保存
                </span>
              </div>
              <div className="relative">
                <input
                  type={showSusKey ? "text" : "password"}
                  value={susApiKey}
                  onChange={(e) => setSusApiKey(e.target.value)}
                  placeholder="填入待测服务商提供的 API Key"
                  autoComplete="off"
                  className="w-full bg-slate-950 border border-slate-800 rounded-xl pl-3 pr-9 py-2 text-xs text-slate-100 font-mono focus:outline-none focus:border-amber-500"
                />
                <button
                  type="button"
                  onClick={() => setShowSusKey(!showSusKey)}
                    aria-label={showSusKey ? "隐藏待测密钥" : "显示待测密钥"}
                  className="absolute right-2.5 top-1/2 -translate-y-1/2 text-slate-400 hover:text-slate-200 cursor-pointer"
                >
                  {showSusKey ? (
                    <EyeOff className="w-4 h-4" />
                  ) : (
                    <Eye className="w-4 h-4" />
                  )}
                </button>
              </div>
            </div>

            <div>
              <label className="block text-xs font-medium text-slate-300 mb-1">
                自定义报告标题（可选）
              </label>
              <input
                type="text"
                value={reportTitle}
                onChange={(e) => setReportTitle(e.target.value)}
                placeholder="留空将自动按 供应商名称 vs 官方模型 生成"
                className="w-full bg-slate-950 border border-slate-800 rounded-xl px-3 py-2 text-xs text-slate-100 focus:outline-none focus:border-amber-500"
              />
            </div>
          </div>

          <div className="pt-2 border-t border-slate-800/80 flex items-center justify-between gap-3">
            <button
              type="button"
              onClick={handleTestSuspect}
              disabled={susConnTesting}
              className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-medium bg-slate-800 hover:bg-slate-700 text-slate-200 transition cursor-pointer disabled:opacity-50"
            >
              {susConnTesting ? (
                <Loader2 className="w-3.5 h-3.5 animate-spin" />
              ) : (
                <Wifi className="w-3.5 h-3.5 text-amber-400" />
              )}
              测试待测端连通性
            </button>
            {susConnResult && (
              <div
                className={`text-xs truncate flex items-center gap-1 ${
                  susConnResult.ok ? "text-emerald-400" : "text-rose-400"
                }`}
              >
                {susConnResult.ok ? (
                  <CheckCircle2 className="w-3.5 h-3.5 shrink-0" />
                ) : (
                  <XCircle className="w-3.5 h-3.5 shrink-0" />
                )}
                <span className="truncate">{susConnResult.message}</span>
              </div>
            )}
          </div>
        </div>
      </div>

      <div className="space-y-3">
        <SamplingPolicyFields value={effectiveSampling} onChange={setSampling} locked={refMode==="saved_baseline"}/>
        <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
          {refMode==="live_endpoint"&&<DialectSelect label="官方接口参数约定" value={offDialect} onChange={setOffDialect}/>}
          <DialectSelect label="待测接口参数约定" value={susDialect} onChange={setSusDialect}/>
        </div>
      </div>

      {/* 探测档位与启动操作 */}
      <div className="bg-slate-900/90 border border-slate-800 rounded-2xl p-5 space-y-4">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2">
            <Sparkles className="w-4 h-4 text-indigo-400" />
            <h3 className="text-sm font-bold text-slate-100">
              3. 选择探测强度档位与附加控制
            </h3>
          </div>
        </div>

        <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
          {(["quick", "standard", "deep"] as AuditTier[]).map((t) => {
            const meta = TIER_META[t];
            const active = tier === t;
            return (
              <button
                key={t}
                type="button"
                onClick={() => setTier(t)}
                className={`p-4 rounded-xl border text-left transition cursor-pointer ${
                  active
                    ? "bg-indigo-500/15 border-indigo-500/60 shadow-lg shadow-indigo-950/40"
                    : "bg-slate-950/70 border-slate-800 hover:border-slate-700"
                }`}
              >
                <div className="flex items-center justify-between mb-1">
                  <span className="text-sm font-bold text-slate-100">
                    {meta.title}
                  </span>
                  <span
                    className={`text-[10px] px-2 py-0.5 rounded-full font-medium ${
                      active
                        ? "bg-indigo-500 text-white"
                        : "bg-slate-800 text-slate-400"
                    }`}
                  >
                    {meta.badge}
                  </span>
                </div>
                <p className="text-xs text-slate-400 leading-relaxed">
                  {meta.subtitle}
                </p>
              </button>
            );
          })}
        </div>

        <div className="pt-2 flex flex-wrap items-center justify-between gap-4 border-t border-slate-800/80">
          <div className="flex flex-wrap items-center gap-5 text-xs text-slate-300">
            <label className="inline-flex items-center gap-2 cursor-pointer select-none">
              <input
                type="checkbox"
                checked={enableVision}
                onChange={(e) => setEnableVision(e.target.checked)}
                className="rounded border-slate-700 bg-slate-950 text-indigo-500"
              />
              <span>启用多模态视觉网格探针 (Vision)</span>
            </label>

            <label className="inline-flex items-center gap-2 cursor-pointer select-none">
              <input
                type="checkbox"
                checked={forceFullRun}
                onChange={(e) => setForceFullRun(e.target.checked)}
                className="rounded border-slate-700 bg-slate-950 text-indigo-500"
              />
              <span>强制跑满全阶段（关闭高消耗项省流熔断）</span>
            </label>

            <p className="basis-full text-xs leading-relaxed text-slate-400">
              总体、各维度和题型的覆盖均须达到 80%。D2 须有三个官方锚点分别达到 90%。仅在能够裁决且检出双峰时自动复测，最多追加 6 次待测请求，可能产生额外费用。
            </p>

            {refMode === "live_endpoint" && (
              <div className="inline-flex items-center gap-2">
                <span className="text-slate-400">私有种子:</span>
                <input
                  type="text"
                  value={customSeed}
                  onChange={(e) => setCustomSeed(e.target.value)}
                  placeholder="默认每次随机生成"
                  className="bg-slate-950 border border-slate-800 rounded-lg px-2.5 py-1 text-xs font-mono text-slate-200 w-36 focus:outline-none focus:border-indigo-500"
                />
              </div>
            )}
          </div>

          <button
            type="button"
            onClick={handleSubmit}
            className="inline-flex items-center gap-2 px-6 py-3 rounded-xl font-bold text-sm bg-gradient-to-r from-indigo-600 to-violet-600 hover:from-indigo-500 hover:to-violet-500 text-white shadow-lg shadow-indigo-950/60 transition cursor-pointer"
          >
            <Play className="w-4 h-4 fill-current" />
            开始同源验真并生成模型报告
          </button>
        </div>
      </div>
    </div>
  );
};
