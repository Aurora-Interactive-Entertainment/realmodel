# RealModel — 大模型同源验真与官方相似度取证系统

**RealModel** 是基于 **Tauri v2 + 纯原生 Rust 探测引擎 + React 19 + Apache ECharts** 构建的桌面端大模型验真工具，用于验证第三方模型服务商（API 中转站、聚合网关、云推理平台）提供的模型与官方原版模型是否为同一模型，并输出经官方自洽波动校准的**可靠同源相似度**与多维取证报告。

## 核心特性

1. **零凭据落盘 · 官方基准免配复用**
   - 所有 API Key 均采用 `ZeroizeOnDrop` 内存态单次使用并在任务结束后立即擦除，**绝不写入本地 SQLite 数据库或任何导出文件**。
   - 官方模型只需运行一次，其动态探针集、响应分布、Tokenizer 计量与双次自洽波动基线即自动沉淀至本地基准库；后续测试任意第三方渠道可直接**零官方 Token 消耗、免填官方配置**一键重放对比，并支持导出/导入 `.realbase.json` 纯净基准包。
2. **多协议统一适配与国内外官方一键预设**
   - 原生支持 `OpenAI Chat (/v1/chat/completions)`、`OpenAI Responses (/v1/responses)`、`Anthropic Messages (/v1/messages)` 与 `Google Gemini Native (v1beta)`，支持“官方原生协议 vs 第三方兼容协议”跨协议对齐测试。
   - 内置 **Anthropic、OpenAI、Google Gemini、DeepSeek、阿里云百炼 Qwen、Kimi (Moonshot)、MiniMax、智谱 GLM** 官方接口一键模板。
3. **六维动态反作弊探针体系**
   - **D1 词法与微习惯指纹**：14 维排版/标点/结构特征向量 + `T=0` 平局决断锚点。
   - **D2 概率分布散度（自适应灰盒）**：内置 Logprobs 概率公理防伪校验 + Top-K **Jensen-Shannon 散度 ($D_{JS}$)**，精准识别 FP8 降 INT4 量化。
   - **D3 分词斜率与套壳嗅探**：利用多长度探针 `usage.input_tokens` 最小二乘回归（$y = \beta x + \alpha$）自动分离**跨家族模型替换（$\beta \neq 1$）**与**网关注入隐藏 System Prompt（$\alpha \gg 0, \beta \approx 1$）**，辅以 BPE 子词切片与省流压制嗅探。
   - **D4 思考链（Thinking）验真**：区分协议原生思考块与正文 `<think>` 文本伪装，核验思考长度占比。
   - **D5 能力断崖与原生 Tool Use**：多步符号状态机追踪 + 多字段 JSON Schema 原生工具调用 AST 校验。
   - **D6 长上下文深水区截断检测 + 可选视觉探针**：`15% / 45% / 75% / 90%` 四位点动态交叉凭证（抓拍中段偷截断）+ 纯 Rust 程序化合成几何网格 PNG 视觉计数探针。
4. **自洽基线校准相似度 + GMM 号池掺水聚类**
   - 以官方模型双次独立采样的天然随机波动上限归一化为 `100%` 基准，给出 `Bootstrap 95% 置信区间` 与硬性红线一票否决告警。
   - 对每条请求独立评分并与微秒级 `TTFT` 首包延迟联合执行双分量高斯混合模型（`GMM`）$\Delta\text{BIC}$ 检验，精准识别“70% 真渠道 + 30% 低价假渠道”的负载均衡**号池掺水**行为。
5. **五格式一键取证导出（含多页高清 PDF）**
   - 支持导出**多页 A4 高清防断行 PDF 报告**、**零外部依赖单文件交互式 HTML 报告**、**高清一图流分享长图（PNG）**、**Markdown 报告**及 **JSON 原始取证包**。

## 本地开发与打包命令

```powershell
# 1. 安装前端依赖
npm install

# 2. 启动 Tauri 桌面开发模式（热重载）
npm run tauri dev

# 3. 运行 Rust 核心算法与跨协议流式 E2E 单元测试
cd src-tauri
cargo test

# 4. 构建生产环境安装包 (.exe / .msi)
npm run tauri build
```
