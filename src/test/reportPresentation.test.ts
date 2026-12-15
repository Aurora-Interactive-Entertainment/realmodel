import {expect,it} from "vitest";
import {probe,trace} from "./fixtures";
import {comparisonPresentation,requestExecutionLabel,probeDisplayTitle,probeDisplayNote,isScoredProbe,anomalyLabel} from "../lib/reportPresentation";

it("计量诊断不冒充答错，区分共同失败与单边失败",()=>{
  const p=probe({anomaly_tags:["INPUT_TOKEN_MISMATCH"],official_correct:true,suspect_correct:true});
  expect(comparisonPresentation(p).label).toBe("两端均通过");
  expect(comparisonPresentation({...p,official_correct:false}).label).toBe("官方未通过，待测通过");
  expect(comparisonPresentation({...p,suspect_correct:false}).label).toBe("官方通过，待测未通过");
  expect(comparisonPresentation({...p,official_correct:false,suspect_correct:false}).label).toBe("两端均未通过");
  expect(comparisonPresentation(probe({anomaly_tags:["CHOICE_UNCLEAR"]})).label).toBe("选择不明确");
});

it("请求完成与答案选择差异是独立状态，历史 T=0 文案不能冒充已验证参数",()=>{
  const item=probe({probe_id:"S1-D1-TIE-20",title:"T=0 平局决断与格式微指纹 #20",calibrated_similarity:63.1,anomaly_tags:["TIE_BREAKER_DIVERGED"],forensic_note:'T=0 平局默认决策对比: 官方选 Some("OPT_20_BETA"), 待测选 Some("OPT_32_ALPHA")；结构相似度 75.5%'});
  expect(requestExecutionLabel(item.suspect_trace)).toBe("请求已完成");
  expect(comparisonPresentation(item).label).toBe("选择偏好不同");
  expect(comparisonPresentation(item).tone).toBe("difference");
  expect(probeDisplayTitle(item)).not.toContain("T=0");
  expect(probeDisplayNote(item)).not.toContain("Some(");
  expect(probeDisplayNote(item)).toContain("未确认两端以 temperature=0 采样");
  expect(anomalyLabel("TIE_BREAKER_DIVERGED")).toBe("选择偏好不同");
});

it("请求错误、空响应、参数不一致和缺失概率证据不能显示为对比成功",()=>{
  expect(requestExecutionLabel(trace({error:"连接失败"}))).toBe("请求未成功完成");
  expect(requestExecutionLabel(trace({finish_reason:null}))).toBe("请求完成状态未确认");
  const mismatch=trace({error:"采样参数不一致",diagnostics:{request:{parameters:{}},failure_kind:"parameter_mismatch",attempts:[]}});
  expect(requestExecutionLabel(mismatch)).toBe("请求已完成，样本不可比");
  expect(comparisonPresentation(probe({suspect_trace:mismatch})).label).toBe("采样条件不一致，未评分");
  expect(requestExecutionLabel({...mismatch,finish_reason:"length"})).toBe("请求未成功完成");
  expect(requestExecutionLabel(trace({diagnostics:{request:{parameters:{}},http_status:500,attempts:[]}}))).toBe("请求未成功完成");
  expect(comparisonPresentation(probe({suspect_trace:trace({error:"连接失败"})})).tone).toBe("error");
  expect(comparisonPresentation(probe({suspect_trace:trace({text:"",tool_calls:[]})})).label).toBe("没有有效回答，未评分");
  const missing=probe({dimension:"logprobs_dist"});
  expect(isScoredProbe(missing)).toBe(false);
  expect(comparisonPresentation(missing).label).toBe("概率证据不足，未评分");
  const logprobs=[{token:"a",logprob:-0.1,top_candidates:[]}];
  expect(isScoredProbe({...missing,official_trace:trace({logprobs}),suspect_trace:trace({logprobs})})).toBe(true);
});

it("普通差异与未知标签保留事实，未标记差异也不宣称请求身份已验证",()=>{
  expect(comparisonPresentation(probe({calibrated_similarity:60})).label).toBe("回答存在差异");
  expect(comparisonPresentation(probe()).label).toBe("未标记明显差异");
  expect(anomalyLabel("FUTURE_CODE")).toBe("FUTURE_CODE");
  expect(probeDisplayTitle(probe())).toBe("词法探针");
  expect(probeDisplayNote(probe())).toBe("对照证据");
  const t=trace({diagnostics:{request:{parameters:{temperature:0}},attempts:[]}});
  const item=probe({probe_id:"S1-D1-TIE-02",official_trace:t,suspect_trace:t});
  expect(probeDisplayNote(item)).toContain("两端请求均发送 temperature=0");
});
