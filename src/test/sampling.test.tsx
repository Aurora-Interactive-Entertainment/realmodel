import React, { useState } from "react";
import { expect,it,vi } from "vitest";
import { fireEvent,render,screen } from "@testing-library/react";
import { DEFAULT_SAMPLING_POLICY,validateSamplingPolicy } from "../lib/sampling";
import { SamplingPolicyFields,DialectSelect } from "../components/SamplingPolicyFields";
import { TraceDiagnosticsPanel } from "../components/TraceDiagnosticsPanel";
import { trace } from "./fixtures";

it("预算输入必须满足上下界和整数约束",()=>{
  expect(validateSamplingPolicy(DEFAULT_SAMPLING_POLICY)).toBeNull();
  for(const change of [{initial_output_tokens:0},{initial_output_tokens:32769},{max_output_tokens:262145},{max_budget_retries:5},{max_budget_retries:-1},{initial_output_tokens:1024.5},{max_output_tokens:NaN}]) {
    expect(validateSamplingPolicy({...DEFAULT_SAMPLING_POLICY,...change})).toBeTruthy();
  }
});

it("采样策略支持修改、即时校验和基准锁定",()=>{
  function Form(){const [value,setValue]=useState(DEFAULT_SAMPLING_POLICY);return <SamplingPolicyFields value={value} onChange={setValue}/>;}
  const view=render(<Form/>);
  fireEvent.change(screen.getByLabelText("思考模式"),{target:{value:"enabled"}});
  fireEvent.change(screen.getByLabelText("思考强度"),{target:{value:"low"}});
  fireEvent.change(screen.getByLabelText("首次总输出预算"),{target:{value:"16384"}});
  fireEvent.change(screen.getByLabelText("总输出预算上限"),{target:{value:"8192"}});
  expect(screen.getByRole("alert")).toBeTruthy();
  fireEvent.change(screen.getByLabelText("总输出预算上限"),{target:{value:"32768"}});
  fireEvent.change(screen.getByLabelText("预算耗尽重试次数"),{target:{value:"1"}});
  expect(screen.queryByRole("alert")).toBeNull();
  fireEvent.change(screen.getByLabelText("思考模式"),{target:{value:"disabled"}});
  expect((screen.getByLabelText("思考强度") as HTMLSelectElement).disabled).toBe(true);
  view.rerender(<SamplingPolicyFields value={DEFAULT_SAMPLING_POLICY} onChange={vi.fn()} locked/>);
  expect(screen.getByLabelText("首次总输出预算").matches(":disabled")).toBe(true);
  expect(screen.getByText(/沿用所选基准/)).toBeTruthy();
});

it("接口参数约定可明确选择，并展示重试诊断而不执行响应内容",()=>{
  const change=vi.fn();
  const view=render(<DialectSelect label="待测参数约定" value="auto" onChange={change}/>);
  fireEvent.change(screen.getByLabelText("待测参数约定"),{target:{value:"deep_seek"}});
  expect(change).toHaveBeenCalledWith("deep_seek");
  view.rerender(<TraceDiagnosticsPanel trace={trace()}/>);
  expect(screen.getByText(/未记录采样参数/)).toBeTruthy();
  const request={plan:{dialect:"deep_seek" as const,sampling:DEFAULT_SAMPLING_POLICY,reasoning_mode:"enabled" as const,output_tokens:8192,omit_optional:false},parameters:{max_tokens:8192,thinking:{type:"enabled"}}};
  const t=trace({error:"总输出预算耗尽",diagnostics:{request,failure_kind:"budget_exhausted",http_status:200,terminal_event:"response.incomplete",termination_reason:"max_output_tokens",attempts:[{request,failure_kind:"budget_exhausted",usage:trace().usage,timing:trace().timing}]}});
  view.rerender(<TraceDiagnosticsPanel trace={t}/>);
  expect(screen.getByText("结束事件：response.incomplete · 终止说明：max_output_tokens")).toBeTruthy();
  expect(screen.getByText(/第 1 次/)).toBeTruthy();
  expect(screen.getAllByText(/8192/).length).toBeGreaterThan(0);
  view.rerender(<TraceDiagnosticsPanel trace={trace({diagnostics:{request,attempts:[]}})}/>);
  expect(screen.getByText(/请求执行 · 请求已完成/)).toBeTruthy();
  const unknown=trace({finish_reason:null,usage:{reference_bpe_input:0,reference_bpe_output:0},diagnostics:{request,failure_kind:"future_error",attempts:[{request:{parameters:{}},failure_kind:"future_error",usage:{reference_bpe_input:0,reference_bpe_output:0},timing:trace().timing}]}});
  view.rerender(<TraceDiagnosticsPanel trace={unknown}/>);
  expect(screen.getByText(/未收到结束事件/)).toBeTruthy();
  expect(screen.getByText(/实际输出 未返回/)).toBeTruthy();
  expect(screen.getByText(/第 1 次请求 · 预算 未知 · future_error/)).toBeTruthy();
  unknown.diagnostics!.attempts[0].failure_kind=null;
  view.rerender(<TraceDiagnosticsPanel trace={unknown}/>);
  expect(screen.getByText(/第 1 次请求 · 预算 未知 · 本次请求未报告错误/)).toBeTruthy();
});

it("固定预算与概率快照来源可追溯，非法字段和未请求概率的情况分别说明",()=>{
  const request={plan:{dialect:"open_ai" as const,sampling:DEFAULT_SAMPLING_POLICY,reasoning_mode:"enabled" as const,output_tokens:8192,omit_optional:false,budget_retry_mode:"fixed_reference" as const},parameters:{max_output_tokens:8192,top_logprobs:5}};
  const t=trace({logprobs:[{token:"a",logprob:-0.2,top_candidates:[]},{token:"a",logprob:-0.2,top_candidates:[]}],diagnostics:{request,http_status:200,logprobs:{requested:true,parsed_tokens:2,malformed:false,observed_tokens:{"response.output_text.delta":2,"response.output_text.done":2}},attempts:[]}});
  const view=render(<TraceDiagnosticsPanel trace={t}/>);
  expect(screen.getByText(/锁定基准预算，重试不扩容/)).toBeTruthy();
  expect(screen.getByText(/已在请求中要求 · 收集到 2 个 token/)).toBeTruthy();
  expect(screen.getByText("response.output_text.done：2 个概率条目")).toBeTruthy();
  const changed=trace({diagnostics:{request:{...request,plan:{...request.plan,budget_retry_mode:"adaptive"}},logprobs:{requested:false,parsed_tokens:0,malformed:true,observed_tokens:{}},attempts:[]}});
  view.rerender(<TraceDiagnosticsPanel trace={changed}/>);
  expect(screen.getByText(/主采样阶段允许在上限内扩容/)).toBeTruthy();
  expect(screen.getByText(/本次请求未携带概率参数/)).toBeTruthy();
  expect(screen.getByText(/概率字段结构不完整或类型不合法/)).toBeTruthy();
});
