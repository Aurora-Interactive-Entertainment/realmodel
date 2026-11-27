import type { SamplingPolicy } from "../types";

export const MIN_OUTPUT_TOKENS=1024;
export const MAX_OUTPUT_TOKENS=262144;
export const MAX_BUDGET_RETRIES=4;
export const DEFAULT_SAMPLING_POLICY:SamplingPolicy={reasoning_mode:"provider_default",reasoning_effort:"high",initial_output_tokens:8192,max_output_tokens:32768,max_budget_retries:2};

export function validateSamplingPolicy(policy:SamplingPolicy):string|null {
  const {initial_output_tokens:initial,max_output_tokens:max,max_budget_retries:retries}=policy;
  if (![initial,max,retries].every(Number.isInteger) || initial<MIN_OUTPUT_TOKENS || initial>max || max>MAX_OUTPUT_TOKENS || retries<0 || retries>MAX_BUDGET_RETRIES) {
    return `总输出预算须满足 ${MIN_OUTPUT_TOKENS} ≤ 首次预算 ≤ 上限 ≤ ${MAX_OUTPUT_TOKENS}，扩容重试须为 0～${MAX_BUDGET_RETRIES} 的整数。`;
  }
  return null;
}

export const FAILURE_TITLES:Record<string,string>={budget_exhausted:"总输出预算耗尽",http:"HTTP 请求被拒绝",rate_limited:"上游限流或过载",network:"网络连接或读取失败",upstream:"上游执行失败",protocol:"响应协议不完整",content_filtered:"输出被内容策略拦截",empty_response:"响应没有有效答案",parameter_mismatch:"采样参数不一致或未生效",credentials_reflected:"响应回显凭据，载荷已丢弃"};
