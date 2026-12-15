import React from "react";
import { beforeEach, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { api, OFFICIAL_PRESETS } from "../lib/api";
import { AuditWizardView } from "../components/AuditWizardView";
import { BaselinesManagerView } from "../components/BaselinesManagerView";
import { ReportsHistoryView } from "../components/ReportsHistoryView";
import { LiveMonitorModal } from "../components/LiveMonitorModal";
import { baseline, reportItem } from "./fixtures";
import {DEFAULT_SAMPLING_POLICY} from "../lib/sampling";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn().mockResolvedValue(null) }));
const ready = { ok: true, latency_ms: 10, model_echo: "fixture", supports_streaming: true, supports_logprobs: true, supports_native_thinking: true, message: "连接成功" };
const click = (name: string | RegExp) => fireEvent.click(screen.getByRole("button", { name }));
const fill = (placeholder: string | RegExp, value: string) => fireEvent.change(screen.getByPlaceholderText(placeholder), { target: { value } });
const fillSuspect = () => {
  fill("https://api.provider-xxx.com/v1", "https://relay.example.com/v1");
  fill("填入待测服务商提供的 API Key", "relay-secret");
};

beforeEach(() => {
  vi.restoreAllMocks();
  vi.spyOn(window, "confirm").mockReturnValue(true);
});

it("预算策略在实时两端共享，基准复用锁定原策略，非法预算不会发请求",async()=>{
  const launch=vi.fn().mockResolvedValue(undefined);
  const view=render(<AuditWizardView baselines={[]} onLaunchAudit={launch} onJumpToBaselines={vi.fn()}/>);
  fillSuspect();
  fireEvent.change(screen.getByLabelText("首次总输出预算"),{target:{value:"0"}});
  click("开始同源验真并生成模型报告");expect(launch).not.toHaveBeenCalled();
  fireEvent.change(screen.getByLabelText("首次总输出预算"),{target:{value:"16384"}});
  fireEvent.change(screen.getByLabelText("思考模式"),{target:{value:"enabled"}});
  fireEvent.change(screen.getByLabelText("待测接口参数约定"),{target:{value:"deep_seek"}});
  click("开始同源验真并生成模型报告");
  await waitFor(()=>expect(launch).toHaveBeenCalledOnce());
  expect(launch.mock.calls[0][0].suspect.options).toMatchObject({dialect:"deep_seek",sampling:{reasoning_mode:"enabled",initial_output_tokens:16384}});
  expect(launch.mock.calls[0][0].official.endpoint.options.sampling).toEqual(launch.mock.calls[0][0].suspect.options.sampling);
  const sampling={...DEFAULT_SAMPLING_POLICY,initial_output_tokens:32768};
  view.rerender(<AuditWizardView baselines={[baseline({sampling})]} preselectedBaselineId="base-1" onLaunchAudit={launch} onJumpToBaselines={vi.fn()}/>);
  expect(screen.getByLabelText("首次总输出预算").matches(":disabled")).toBe(true);
  click("开始同源验真并生成模型报告");
  await waitFor(()=>expect(launch).toHaveBeenCalledTimes(2));
  expect(launch.mock.calls[1][0].suspect.options.sampling).toEqual(sampling);
});

it("实时验真校验字段、传递配置并在成功后清空密钥", async () => {
  const launch = vi.fn().mockResolvedValue(undefined);
  render(<AuditWizardView baselines={[]} onLaunchAudit={launch} onJumpToBaselines={vi.fn()} />);
  click("开始同源验真并生成模型报告");
  expect(screen.getByText(/请完整填写右侧/)).toBeTruthy();
  fillSuspect();
  fill("https://api.anthropic.com", "");
  click("开始同源验真并生成模型报告");
  expect(screen.getByText(/请完整填写左侧/)).toBeTruthy();
  for (const preset of OFFICIAL_PRESETS) click(preset.name);
  fill("https://api.anthropic.com", "https://official.example.com");
  fill("sk-ant-... / sk-...", "official-secret");
  fill("留空将自动按 模型名 + 档位 + 时间 命名保存", "参考基准");
  fill("例如：XX聚合中转特惠组", "测试渠道");
  fill("留空将自动按 供应商名称 vs 官方模型 生成", "指定报告");
  fill("默认每次随机生成", "私有种子");
  for (const checkbox of screen.getAllByRole("checkbox")) fireEvent.click(checkbox);
  click("显示官方密钥"); click("隐藏官方密钥");
  click("显示待测密钥"); click("隐藏待测密钥");
  fireEvent.change(screen.getAllByRole("combobox")[0], { target: { value: "open_ai_responses" } });
  fireEvent.change(screen.getAllByRole("combobox")[1], { target: { value: "gemini_native" } });
  click(/Deep 深度取证/);
  click("开始同源验真并生成模型报告");
  await waitFor(() => expect(launch).toHaveBeenCalledOnce());
  expect(launch.mock.calls[0][0]).toMatchObject({ report_title: "指定报告", tier: "deep", enable_vision: true, force_full_run: true, custom_seed: "私有种子",
    official: { mode: "live_endpoint", endpoint: { api_key: "official-secret", protocol: "open_ai_responses" } }, suspect: { api_key: "relay-secret", protocol: "gemini_native" } });
  await waitFor(() => expect((screen.getByPlaceholderText("填入待测服务商提供的 API Key") as HTMLInputElement).value).toBe(""));
});

it("连接测试覆盖缺失参数、成功和失败反馈", async () => {
  const test = vi.spyOn(api,"testConnection").mockResolvedValue(ready);
  render(<AuditWizardView baselines={[]} onLaunchAudit={vi.fn()} onJumpToBaselines={vi.fn()} />);
  click("测试待测端连通性");
  expect(screen.getByText(/请先填写待测/)).toBeTruthy();
  fill("https://api.anthropic.com", "");
  click(/测试官方/);
  expect(screen.getByText(/请先填写官方/)).toBeTruthy();
  fill("https://api.anthropic.com", "https://official.example.com");
  fillSuspect();
  click(/测试官方/);
  await screen.findByText("连接成功");
  click("测试待测端连通性");
  await waitFor(() => expect(test).toHaveBeenCalledTimes(2));
  test.mockRejectedValue(new Error("网络失败"));
  click(/测试官方/);
  await screen.findByText("Error: 网络失败");
  click("测试待测端连通性");
  await waitFor(() => expect(screen.getAllByText("Error: 网络失败")).toHaveLength(2));
});

it("基准复用拒绝档位和视觉不足，保留抽样策略并清理失败任务密钥", async () => {
  const launch = vi.fn().mockRejectedValue(new Error("任务失败"));
  const props = { baselines: [baseline({ tier: "quick", enable_vision: false })], preselectedBaselineId: "base-1", onLaunchAudit: launch, onJumpToBaselines: vi.fn() };
  const view = render(<AuditWizardView {...props} />);
  fillSuspect();
  click(/Deep 深度取证/);
  click("开始同源验真并生成模型报告");
  expect(screen.getByText(/无法覆盖当前档位/)).toBeTruthy();
  click(/Quick 快速摸底/);
  fireEvent.click(screen.getAllByRole("checkbox")[0]);
  click("开始同源验真并生成模型报告");
  expect(launch).not.toHaveBeenCalled();
  fireEvent.click(screen.getAllByRole("checkbox")[0]);
  click(/题池乱序抽样/);
  click("开始同源验真并生成模型报告");
  await screen.findByText("Error: 任务失败");
  expect(launch.mock.calls[0][0].official.strategy).toBe("pool_sample");
  expect((screen.getByPlaceholderText("填入待测服务商提供的 API Key") as HTMLInputElement).value).toBe("");
  view.rerender(<AuditWizardView {...props} baselines={[baseline({ probe_revision: 0 })]} />);
  click("开始同源验真并生成模型报告");
  expect(screen.getByText(/基准版本不兼容/)).toBeTruthy();
});

it("没有基准时提供录制和导入入口", () => {
  const jump = vi.fn();
  render(<AuditWizardView baselines={[]} onLaunchAudit={vi.fn()} onJumpToBaselines={jump} />);
  click(/免配复用基准/);
  expect(screen.getByText("本地暂无已保存的官方模型基准数据")).toBeTruthy();
  click("导入基准包"); expect(jump).toHaveBeenCalledOnce();
  fillSuspect(); click("开始同源验真并生成模型报告");
  expect(screen.getByText(/请先选择一个已保存/)).toBeTruthy();
  click("去连接官方模型");
  expect(screen.getByPlaceholderText("sk-ant-... / sk-...")).toBeTruthy();
});

it("基准库支持导入导出、重命名和确认删除，错误可见", async () => {
  const refresh = vi.fn().mockResolvedValue(undefined);
  const select = vi.fn();
  const imported = vi.spyOn(api,"importOfficialBaselineDialog").mockResolvedValue(baseline());
  const exported = vi.spyOn(api,"exportOfficialBaselineDialog").mockResolvedValue("D:/baseline.json");
  const rename = vi.spyOn(api,"renameOfficialBaseline").mockResolvedValue(undefined);
  const remove = vi.spyOn(api,"deleteOfficialBaseline").mockResolvedValue(undefined);
  render(<BaselinesManagerView baselines={[baseline()]} onRefresh={refresh} onSelectForAudit={select} onRecordOfficialOnly={vi.fn()} />);
  click("导入 .realbase.json"); await screen.findByText(/已成功导入/);
  fireEvent.click(screen.getByTitle("导出脱敏 .realbase.json")); await screen.findByText(/已导出脱敏基准包/);
  fireEvent.click(screen.getByTitle("重命名"));
  fireEvent.change(screen.getByDisplayValue("测试基准"), { target: { value: "新名称" } });
  click("保存"); await waitFor(() => expect(rename).toHaveBeenCalledWith("base-1","新名称"));
  click("免配以此基准测新渠道"); expect(select).toHaveBeenCalledWith("base-1");
  vi.mocked(window.confirm).mockReturnValueOnce(false);
  fireEvent.click(screen.getByTitle("删除基准")); expect(remove).not.toHaveBeenCalled();
  fireEvent.click(screen.getByTitle("删除基准")); await waitFor(() => expect(remove).toHaveBeenCalled());
  imported.mockRejectedValue(new Error("格式错误")); click("导入 .realbase.json"); await screen.findByText(/导入失败/);
  exported.mockRejectedValue(new Error("磁盘错误")); fireEvent.click(screen.getByTitle("导出脱敏 .realbase.json")); await screen.findByText(/导出失败/);
  remove.mockRejectedValue(new Error("数据库忙")); fireEvent.click(screen.getByTitle("删除基准")); await screen.findByText(/删除失败/);
});

it("基准采集成功关闭表单，失败保留表单且清空密钥", async () => {
  const record = vi.fn().mockRejectedValue(new Error("采样失败"));
  render(<BaselinesManagerView baselines={[]} onRefresh={vi.fn()} onSelectForAudit={vi.fn()} onRecordOfficialOnly={record} />);
  expect(screen.getByText("尚无本地官方模型基准数据")).toBeTruthy();
  click("单独采集新官方基准");
  for (const preset of OFFICIAL_PRESETS) click(preset.name);
  fill("如 Claude Sonnet 4.6 官方标准基线","我的基准");
  fill("sk-...","secret");
  fill("自定义私有种子(可选)","seed");
  click("显示密钥"); click("隐藏密钥");
  fireEvent.change(screen.getAllByRole("combobox")[0],{target:{value:"open_ai_responses"}});
  fireEvent.change(screen.getAllByRole("combobox")[1],{target:{value:"deep"}});
  fireEvent.click(screen.getByRole("checkbox"));
  click("开始采集并入库");
  await screen.findByText(/采集失败/);
  expect((screen.getByPlaceholderText("sk-...") as HTMLInputElement).value).toBe("");
  record.mockResolvedValue(undefined); click("开始采集并入库");
  await waitFor(() => expect(screen.queryByPlaceholderText("sk-...")).toBeNull());
  expect(record.mock.calls[0][0]).toMatchObject({baseline_name:"我的基准",tier:"deep",enable_vision:true});
  click("单独采集新官方基准"); click("取消");
});

it("历史报告支持搜索、横评、取消选择、打开和删除错误反馈", async () => {
  const open = vi.fn(); const remove = vi.fn().mockRejectedValue(new Error("删除失败"));
  render(<ReportsHistoryView reports={[reportItem(),reportItem({id:"rep-2",report_title:"另一报告",suspect_label:"另一渠道",verdict:"diluted_pool",dilution_rate:0.3,red_line_count:2,calibrated_similarity:80})]} onOpenReport={open} onDeleteReport={remove} />);
  for (const box of screen.getAllByRole("checkbox")) fireEvent.click(box);
  expect(screen.getByText(/同基准行为分对比/)).toBeTruthy();
  fireEvent.click(screen.getAllByRole("checkbox")[0]);
  fireEvent.click(screen.getAllByRole("checkbox")[0]);
  click("清空勾选");
  fireEvent.click(screen.getAllByRole("button",{name:"查看报告"})[0]); expect(open).toHaveBeenCalledWith("rep-1");
  vi.mocked(window.confirm).mockReturnValueOnce(false);
  fireEvent.click(screen.getAllByTitle("删除报告")[0]); expect(remove).not.toHaveBeenCalled();
  fireEvent.click(screen.getAllByTitle("删除报告")[0]); await screen.findByRole("alert");
  remove.mockResolvedValue(undefined); fireEvent.click(screen.getAllByTitle("删除报告")[0]);
  await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  fill("搜索渠道名、官方模型或报告标题...","另一渠道"); expect(screen.queryByText("测试报告")).toBeNull();
  fill("搜索渠道名、官方模型或报告标题...","不存在"); expect(screen.getByText("暂无匹配的模型验真报告")).toBeTruthy();
});

it("历史评分版本不能与当前报告混排",()=>{
  render(<ReportsHistoryView reports={[reportItem({id:"old",scoring_revision:1}),reportItem({id:"new"})]} onOpenReport={vi.fn()} onDeleteReport={vi.fn()}/>);
  for(const checkbox of screen.getAllByRole("checkbox"))fireEvent.click(checkbox);
  expect(screen.getByText(/所选报告包含旧评分版本/)).toBeTruthy();
  expect(screen.queryByText(/同基准行为分对比/)).toBeNull();
  click("清空勾选");expect(screen.queryByText(/所选报告包含旧评分版本/)).toBeNull();
});

it.each([{comparison_key:"different"},{comparison_key:null},{verdict:"inconclusive" as const},{tier:"deep" as const}])("不同范围或未裁决报告禁止排榜 %j",overrides=>{
  render(<ReportsHistoryView reports={[reportItem(),reportItem({id:"b",...overrides})]} onOpenReport={vi.fn()} onDeleteReport={vi.fn()}/>);
  for(const checkbox of screen.getAllByRole("checkbox"))fireEvent.click(checkbox);
  expect(screen.getByRole("status").textContent).toContain("同一基准");
  expect(screen.queryByText(/同基准行为分对比/)).toBeNull();
});

it("任务监控呈现各阶段并提供取消入口", () => {
  const cancel = vi.fn();
  const props = { open:false,title:"正在验真",latestEvent:null,eventLogs:[],onCancel:cancel };
  const view = render(<LiveMonitorModal {...props} />);
  expect(screen.queryByText("正在验真")).toBeNull();
  view.rerender(<LiveMonitorModal {...props} open />);
  expect(screen.getByText("等待首包流式响应返回...")).toBeTruthy();
  for (const phase of ["official_baseline","self_calibration","suspect_probing","early_stopped","scoring","completed"]) {
    const event = {phase,stage:3,completed_steps:12,total_steps:10,current_probe_title:"测试探针",message:`事件-${phase}`,est_tokens_used:100};
    view.rerender(<LiveMonitorModal {...props} open latestEvent={event} eventLogs={[event]} />);
    expect(screen.getByText(`事件-${phase}`)).toBeTruthy();
  }
  click("中止探测"); expect(cancel).toHaveBeenCalledOnce();
});
