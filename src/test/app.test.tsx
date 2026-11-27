import React from "react";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { App } from "../App";
import { api } from "../lib/api";
import { baseline, report, reportItem } from "./fixtures";
import type { AuditProgressEvent } from "../types";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));
vi.mock("../components/AuditWizardView", () => ({ AuditWizardView: (props: {onLaunchAudit: (req: unknown) => Promise<void>; onJumpToBaselines: () => void; preselectedBaselineId?: string}) => <div>
  <span>选中基准-{props.preselectedBaselineId}</span>
  <button onClick={() => void props.onLaunchAudit({suspect:{label:"待测",model_id:"fixture"}}).catch(() => {})}>启动测试验真</button>
  <button onClick={props.onJumpToBaselines}>跳转基准</button>
</div> }));
vi.mock("../components/BaselinesManagerView", () => ({ BaselinesManagerView: (props: {onRecordOfficialOnly: (req:unknown) => Promise<void>; onSelectForAudit:(id:string)=>void}) => <div>
  <button onClick={() => void props.onRecordOfficialOnly({baseline_name:"测试基准"}).catch(() => {})}>录制测试基准</button>
  <button onClick={() => props.onSelectForAudit("base-1")}>选择测试基准</button>
</div> }));
vi.mock("../components/ReportsHistoryView", () => ({ ReportsHistoryView: (props: {onOpenReport:(id:string)=>Promise<void>;onDeleteReport:(id:string)=>Promise<void>}) => <div>
  <button onClick={() => void props.onOpenReport("rep-1")}>打开测试报告</button>
  <button onClick={() => void props.onDeleteReport("rep-1").catch(() => {})}>删除测试报告</button>
</div> }));
vi.mock("../components/ReportDetailView", () => ({ ReportDetailView: (props: {report:{report_title:string};onBack:()=>void}) => <div>{props.report.report_title}<button onClick={props.onBack}>返回测试列表</button></div> }));

let sendProgress: (event: AuditProgressEvent) => void;
let unsubscribe = vi.fn<() => void>();
const click = (name:string|RegExp) => fireEvent.click(screen.getByRole("button",{name}));
beforeEach(() => {
  vi.restoreAllMocks();
  unsubscribe = vi.fn();
  vi.spyOn(api,"listOfficialBaselines").mockResolvedValue([baseline()]);
  vi.spyOn(api,"listAuditReports").mockResolvedValue([reportItem()]);
  vi.spyOn(api,"onAuditProgress").mockImplementation(async (handler) => {sendProgress=handler;return unsubscribe;});
  vi.spyOn(api,"startAudit").mockResolvedValue(report());
  vi.spyOn(api,"recordOfficialBaseline").mockResolvedValue(baseline());
  vi.spyOn(api,"cancelRunningTask").mockResolvedValue(undefined);
  vi.spyOn(api,"getAuditReport").mockResolvedValue(report());
  vi.spyOn(api,"deleteAuditReport").mockResolvedValue(undefined);
});

it("应用编排验真、进度、取消及报告切换，并正确取消监听", async () => {
  let complete!: (value:ReturnType<typeof report>) => void;
  vi.mocked(api.startAudit).mockImplementation(() => new Promise((resolve) => {complete=resolve;}));
  const view = render(<App />);
  await screen.findByRole("button",{name:/历史报告与横评 \(1\)/});
  click("启动测试验真");
  expect(screen.getByText(/正在验真：待测/)).toBeTruthy();
  act(() => {
    for (let n=0;n<90;n++) sendProgress({phase:"suspect_probing",stage:2,completed_steps:n,total_steps:100,current_probe_title:`探针${n}`,message:`完成${n}`,est_tokens_used:n*100});
  });
  expect(screen.getByText("完成89")).toBeTruthy();
  click("中止探测"); await waitFor(() => expect(api.cancelRunningTask).toHaveBeenCalled());
  await act(async () => complete(report()));
  expect(screen.getByText("测试报告")).toBeTruthy();
  click("返回测试列表"); click("打开测试报告");
  await screen.findByText("测试报告"); click("返回测试列表"); click("删除测试报告");
  await waitFor(() => expect(api.deleteAuditReport).toHaveBeenCalledWith("rep-1"));
  click(/新建验真工作台/); click("跳转基准"); click("选择测试基准");
  expect(screen.getByText("选中基准-base-1")).toBeTruthy();
  click(/官方基准资产库/); click("录制测试基准");
  await waitFor(() => expect(api.recordOfficialBaseline).toHaveBeenCalled());
  await waitFor(() => expect(screen.queryByText(/正在采集官方基准/)).toBeNull());
  view.unmount(); expect(unsubscribe).toHaveBeenCalledOnce();
});

it("数据库、验真、采样及报告读取失败均结束忙碌状态并展示错误", async () => {
  vi.mocked(api.listAuditReports).mockRejectedValueOnce(new Error("数据库错误"));
  render(<App />);
  await screen.findByText(/读取本地数据库失败/); click("关闭");
  vi.mocked(api.startAudit).mockRejectedValueOnce(new Error("验真失败"));
  click("启动测试验真"); await screen.findByText("Error: 验真失败");
  expect(screen.queryByRole("button",{name:"中止探测"})).toBeNull();
  click("关闭"); click(/官方基准资产库/);
  vi.mocked(api.recordOfficialBaseline).mockRejectedValueOnce(new Error("采集失败"));
  click("录制测试基准"); await screen.findByText("Error: 采集失败");
  click(/历史报告与横评/);
  vi.mocked(api.getAuditReport).mockRejectedValueOnce(new Error("报告损坏"));
  click("打开测试报告"); await screen.findByText(/加载报告详情失败/);
});

it("延迟订阅在卸载后仍释放，不遗留监听器", async () => {
  let resolve!: (fn:()=>void) => void;
  vi.mocked(api.onAuditProgress).mockImplementation(() => new Promise((done) => {resolve=done;}));
  const view = render(<App />);
  await waitFor(() => expect(api.listOfficialBaselines).toHaveBeenCalled());
  view.unmount();
  await act(async () => resolve(unsubscribe));
  expect(unsubscribe).toHaveBeenCalledOnce();
});
