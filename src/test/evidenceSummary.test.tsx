import React from "react";
import {expect,it} from "vitest";
import {render,screen} from "@testing-library/react";
import {EvidenceSummaryPanel} from "../components/EvidenceSummaryPanel";
import {normalizeReportEvidence} from "../lib/reportPresentation";
import {report,probe,trace,evidenceReport} from "./fixtures";

it("100 条记录严格分成 81 条可评分、18 条缺概率和 1 条参数不一致",()=>{
  const r=normalizeReportEvidence(evidenceReport());
  expect(r.evidence_summary).toMatchObject({total:100,scored:81,missing_logprobs:18,parameter_mismatch:1});
  expect(r.probe_items.filter(p=>p.scoring_status==="scored")).toHaveLength(81);
  render(<EvidenceSummaryPanel report={r}/>);
  expect(screen.getByText("可评分 81 / 100")).toBeTruthy();
  expect(screen.getByText("缺少概率数据：18 条")).toBeTruthy();
  expect(screen.getByText("采样条件不一致：1 条")).toBeTruthy();
  expect(screen.getByText(/80%.*50%.*90%/)).toBeTruthy();
});

it("旧报告仅重新核对证据计数，不冒充已重算的统计结论",()=>{
  const original=evidenceReport(true);
  const r=normalizeReportEvidence(original);
  expect(r.calibrated_similarity).toBe(original.calibrated_similarity);
  expect(original.probe_items[0].scoring_status).toBeUndefined();
  render(<EvidenceSummaryPanel report={r}/>);
  expect(screen.getByText(/历史统计未按当前规则重算/)).toBeTruthy();
  expect(screen.getByText("可评分 81 / 100")).toBeTruthy();
});

it("请求失败、空响应、非法概率和缺失校准使用互斥状态计数",()=>{
  const r=normalizeReportEvidence(report({scoring_revision:1,probe_items:[
    probe({suspect_trace:trace({error:"断开连接"})}),
    probe({probe_id:"empty",suspect_trace:trace({text:"",tool_calls:[]})}),
    probe({probe_id:"invalid",scoring_status:"invalid_logprobs"}),
    probe({probe_id:"calibration",scoring_status:"missing_calibration"}),
  ]}));
  expect(r.evidence_summary).toMatchObject({total:4,scored:0,request_failed:1,empty_response:1,invalid_logprobs:1,missing_calibration:1});
  render(<EvidenceSummaryPanel report={r}/>);
  expect(screen.getByText("可评分 0 / 4")).toBeTruthy();
});

it("缺省元数据的旧报告和空样本仍能明确展示，不生成虚假的评分数",()=>{
  render(<EvidenceSummaryPanel report={report({scoring_revision:undefined,evidence_summary:undefined,probe_items:[]})}/>);
  expect(screen.getByText("可评分 0 / 0")).toBeTruthy();
  expect(screen.getByText(/历史统计未按当前规则重算/)).toBeTruthy();
});
