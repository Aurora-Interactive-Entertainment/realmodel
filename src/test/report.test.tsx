import React from "react";
import { beforeEach, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { api } from "../lib/api";
import { toPng } from "html-to-image";
import { captureElementToA4PdfPages } from "../lib/pdfExport";
import { ReportDetailView } from "../components/ReportDetailView";
import { DimensionRadarChart, DilutionScatterChart } from "../components/charts/ForensicCharts";
import { report, probe, trace,tieProbe } from "./fixtures";

const chart = vi.hoisted(() => ({ setOption: vi.fn(), resize: vi.fn(), dispose: vi.fn() }));
vi.mock("echarts/core", () => ({ use: vi.fn(), init: vi.fn(() => chart) }));
vi.mock("html-to-image", () => ({ toPng: vi.fn() }));
vi.mock("../lib/pdfExport", () => ({ captureElementToA4PdfPages: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const click = (name: string | RegExp) => fireEvent.click(screen.getByRole("button", { name }));

beforeEach(() => {
  vi.restoreAllMocks(); vi.clearAllMocks();
  vi.mocked(toPng).mockResolvedValue("data:image/png;base64,AA==");
  vi.mocked(captureElementToA4PdfPages).mockResolvedValue([{width_px:1190,height_px:1684,jpeg_base64:"AA=="}]);
});

it("复现真实 TIE-20 报告：请求完成、选择不同，不出现互相矛盾的成功与失败",()=>{
  const item=tieProbe();
  render(<ReportDetailView report={report({probe_items:[item]})} onBack={vi.fn()}/>);
  click(/S1-D1-TIE-20/);
  expect(screen.getByText("采样请求：两端均已完成")).toBeTruthy();
  expect(screen.getByText("答案对比：选择偏好不同")).toBeTruthy();
  expect(screen.getAllByText(/请求执行 · 请求已完成/)).toHaveLength(2);
  expect(screen.queryByText(/成功完成|无异常原因|T=0 平局|Some\(/)).toBeNull();
  expect(screen.getByText(/单次选择差异不能单独证明模型身份/)).toBeTruthy();
});

it("报告展示两端证据，支持维度、异常与聚类筛选", () => {
  const r = report({early_stopped:true,early_stop_reason:"按有效证据停止",
    red_line_alerts:[{code:"a",severity:"critical",title:"关键告警",evidence:"具体证据"},{code:"b",severity:"warning",title:"提示告警",evidence:"提示证据"}]});
  r.dilution.is_diluted_bimodal = true; r.dilution.estimated_diluted_ratio = 0.3;
  const back = vi.fn();
  const view = render(<ReportDetailView report={r} onBack={back} />);
  expect(screen.getByText("关键告警")).toBeTruthy();
  click(/p2.*工具探针/);
  expect(screen.getByText(/正文内嵌 <think> 标签/)).toBeTruthy();
  expect(screen.getByText(/长文本已折叠/, {exact:false})).toBeTruthy();
  click("仅差异/待核查项"); expect(screen.queryByRole("button",{name:/p1.*词法探针/})).toBeNull();
  click("仅低分簇");
  fireEvent.change(screen.getByRole("combobox"),{target:{value:"thinking_chain"}});
  expect(screen.getByText("当前筛选条件下无匹配探针记录")).toBeTruthy();
  fireEvent.change(screen.getByRole("combobox"),{target:{value:"all"}});
  click("全部样本"); click(/p2.*工具探针/);
  view.rerender(<ReportDetailView report={report({tokenizer_regression:null,probe_items:[probe({full_prompt:"短题目",calibrated_similarity:80,official_trace:trace({text:"",thinking_text:null,tool_calls:[]}),suspect_trace:trace({error:"请求失败",thinking_text:null,tool_calls:[],timing:{...trace().timing,is_pseudo_stream:true}})})]})} onBack={back} />);
  click(/p1.*词法探针/); expect(screen.getByText("样本未参与评分: 请求失败")).toBeTruthy();
  click("返回列表"); expect(back).toHaveBeenCalledOnce();
});

it("五种报告导出处理成功、取消和写入失败", async () => {
  const exportReport = vi.spyOn(api,"exportReportDialog").mockResolvedValue("D:/report.json");
  const savePng = vi.spyOn(api,"savePngCardDialog").mockResolvedValue("D:/report.png");
  const savePdf = vi.spyOn(api,"savePdfReportDialog").mockResolvedValue("D:/report.pdf");
  render(<ReportDetailView report={report()} onBack={vi.fn()} />);
  for (const [name,format] of [["单文件交互 HTML","html"],["Markdown","markdown"],["JSON 取证包","json"]]) {
    click(name); await waitFor(() => expect(exportReport).toHaveBeenLastCalledWith("rep-1",format));
    await waitFor(() => expect((screen.getByRole("button",{name}) as HTMLButtonElement).disabled).toBe(false));
  }
  click(/一图流分享长图/); await screen.findByText(/高清长图已保存/);
  expect(savePng).toHaveBeenCalledWith("测试报告","data:image/png;base64,AA==");
  click("导出 PDF 报告"); await screen.findByText(/多页高清 PDF 报告（共 1 页）/);
  expect(savePdf).toHaveBeenCalledOnce();
  exportReport.mockResolvedValue(null); click("Markdown");
  await waitFor(() => expect((screen.getByRole("button",{name:"Markdown"}) as HTMLButtonElement).disabled).toBe(false));
  exportReport.mockRejectedValue(new Error("导出磁盘错误")); click("JSON 取证包"); await screen.findByText(/导出失败：Error: 导出磁盘错误/);
  vi.mocked(toPng).mockRejectedValue(new Error("图像失败")); click(/一图流分享长图/); await screen.findByText(/生成长图失败/);
  vi.mocked(captureElementToA4PdfPages).mockRejectedValue(new Error("分页失败")); click("导出 PDF 报告"); await screen.findByText(/导出 PDF 失败/);
});

it("图表管理生命周期并转义外部提示框内容", () => {
  const view = render(<DimensionRadarChart dimensions={report().dimension_scores} />);
  fireEvent(window,new Event("resize")); expect(chart.resize).toHaveBeenCalled();
  view.unmount(); expect(chart.dispose).toHaveBeenCalled();
  render(<DimensionRadarChart dimensions={[]} />);
  const scatter = render(<DilutionScatterChart probes={[probe({probe_id:'<img src=x>',title:'<svg onload="attack()">'}),probe({cluster_label:"outlier",calibrated_similarity:40})]} />);
  const option = chart.setOption.mock.calls.at(-1)![0];
  const tooltip = option.tooltip.formatter({data:[100,95,'<img src=x>','<svg onload="attack()">']});
  expect(tooltip).not.toContain("<img"); expect(tooltip).toContain("&lt;svg");
  expect(option.series[0].data).toHaveLength(1); expect(option.series[1].data).toHaveLength(1);
  scatter.unmount();
});

it("证据不足不展示为高分认证或狭窄置信区间", () => {
  render(<ReportDetailView report={report({verdict:"inconclusive",calibrated_similarity:99.9})} onBack={vi.fn()} />);
  expect(screen.getByText("无法判断")).toBeTruthy();
  expect(screen.getByText("有效证据不足，不提供统计区间")).toBeTruthy();
  expect(screen.queryByText("99.9%")).toBeNull();
});

it("旧报告不展示过期的有效计数或聚类，新散点图排除未评分样本",()=>{
  const r=report({scoring_revision:1,red_line_alerts:[{code:"PARTIAL_EVIDENCE",severity:"warning",title:"旧计数",evidence:"99/100"}]});
  const view=render(<ReportDetailView report={r} onBack={vi.fn()}/>);
  expect(screen.getByText("旧版报告 · D2 不可靠")).toBeTruthy();expect(screen.queryByText("99/100")).toBeNull();
  expect(screen.getByText(/历史聚类可能包含/)).toBeTruthy();view.unmount();
  render(<DilutionScatterChart probes={[probe(),probe({probe_id:"missing",dimension:"logprobs_dist",scoring_status:"missing_logprobs"})]}/>);
  const option=chart.setOption.mock.calls.at(-1)![0];
  expect(option.series[0].data.length+option.series[1].data.length).toBe(1);
});

it("区分旧权重与旧概率规则，早停保留计划分母，显示分项正确率及复测证据",()=>{
  const r=report({scoring_revision:2});
  const view=render(<ReportDetailView report={r} onBack={vi.fn()}/>);
  expect(screen.getByText("旧版报告 · 未重算")).toBeTruthy();
  expect(screen.queryByText(/D2 不可靠/)).toBeNull();
  const current=report({early_stopped:true,verdict:"inconclusive",repeat_checks:[
    {probe_id:"p1",similarity:91,crossed:true,trace:trace()},
    {probe_id:"p2",similarity:null,crossed:false,trace:trace({error:"网络错误"})}
  ]});
  current.dimension_scores[0].tasks=[{name:"状态追踪",planned:3,scored:2,similarity:50,official_correct:2,suspect_correct:1},
    {name:"表达风格",planned:1,scored:0,similarity:null,official_correct:null,suspect_correct:null}];
  current.evidence_summary={total:4,scored:2,not_run:2,parameter_mismatch:0,request_failed:0,empty_response:0,invalid_logprobs:0,missing_calibration:0,missing_logprobs:0};
  view.rerender(<ReportDetailView report={current} onBack={vi.fn()}/>);
  expect(screen.getByText("可评分 2 / 4")).toBeTruthy();
  expect(screen.getByText("未执行：2 条")).toBeTruthy();
  expect(screen.getByText("官方正确 2/2 · 待测正确 1/2")).toBeTruthy();
  expect(screen.getByText(/p1 · 91.0% · 跨簇/)).toBeTruthy();
  expect(screen.getByText(/p2 · 不可比/)).toBeTruthy();
});

it("行为相同可以共同答错，正确率和带方向的能力差异单独呈现",()=>{
  const r=report({calibrated_similarity:100,performance:{evaluated:10,official_correct:7,suspect_correct:6,capability_delta_pp:-10}});
  r.dimension_scores[3].tasks=[
    {name:"推理",scored:4,planned:4,evaluated:4,similarity:100,official_correct:0,suspect_correct:0,capability_delta_pp:0},
    {name:"视觉",scored:2,planned:2,evaluated:2,similarity:50,official_correct:1,suspect_correct:2,capability_delta_pp:50},
    {name:"格式与篇幅",scored:2,planned:2,similarity:50,official_correct:null,suspect_correct:null,format_passed:[2,1]}
  ];
  const view=render(<ReportDetailView report={r} onBack={vi.fn()}/>);
  expect(screen.getByText("官方正确 0/4 · 待测正确 0/4")).toBeTruthy();
  expect(screen.getByText("-10.0 个百分点")).toBeTruthy();
  expect(screen.getByText("能力差异 +50.0 个百分点")).toBeTruthy();
  expect(screen.getByText("格式达标 2/2 · 1/2（官方 · 待测）")).toBeTruthy();
  expect(screen.getByText("70.0%")).toBeTruthy();
  expect(screen.getByText("60.0%")).toBeTruthy();
  view.rerender(<ReportDetailView report={report({scoring_revision:3})} onBack={vi.fn()}/>);
  expect(screen.getByText("旧版报告 · 未重算")).toBeTruthy();
  expect(screen.queryByText(/D2 不可靠/)).toBeNull();
});

it("缺失样本跨越裁决线时，区分有效样本行为分和未裁决的总分",()=>{
  const r=report({verdict:"inconclusive",calibrated_similarity:0,observed_behavior:{observed:93.02,minimum:92.01,maximum:93.20}});
  render(<ReportDetailView report={r} onBack={vi.fn()}/>);
  expect(screen.getByText(/有效样本行为分 93.02%/)).toBeTruthy();
  expect(screen.getByText(/92.01% 至 93.20%/)).toBeTruthy();
  expect(screen.getByText("无法判断")).toBeTruthy();
  expect(screen.queryByText(/Bootstrap 95% CI/)).toBeNull();
});
