# RealModel

RealModel 是基于 Tauri v2、Rust、React 19 与 Apache ECharts 的桌面模型行为对比工具。它采集参考端与待测端在同一组动态探针上的响应，提供自洽校准、差异诊断、可复用基准和报告导出。

## 结果的含义

报告描述的是本次有效探针范围内的行为一致性，不能单独证明模型权重身份、量化位宽、服务来源或真实流量配比。界面区分行为高度一致、存在一致性差异、疑似混合渠道、行为显著不一致及证据不足。

- 请求失败、空输出、未完成生成和密钥回显不作为有效样本参与相似度聚合。
- 有效样本少于 8 条、有效比例不足 80%、有效维度不足或缺少自洽校准时，不提供确定性结论。
- D2 在关闭思考、温度为 1 的条件下只比较答案首 token。两端必须返回单个 A 或 B，并同时报告两个标签的概率。其余词的概率合并为一类。相似度为 1 减去以 2 为底的 JS 散度的平方根。三个官方重复采样锚点的相似度均达到 90% 时才纳入 D2，直接使用测得的相似度计分。
- Bootstrap 95% 区间使用按维度分层重采样，重算校准和计量惩罚，并纳入自洽锚点波动。它是有限样本下的统计估计，不代表真实模型身份的概率。
- 混合模式分析同时使用相似度与相对参考端首包延迟；还要求同一维度内部出现分化，避免将能力强弱直接解释成渠道混用。
- 参考端和导入基准的来源由使用者确认。结构校验不能认证第三方基准的来源。

## 已实现功能

### 端点与协议

支持 OpenAI Chat、OpenAI Responses、Anthropic Messages 和 Gemini Native，包含流式响应、工具调用、思考内容、计量与可用的概率数据适配。Chat 与 Anthropic 同时支持非流式 JSON 响应。Responses 支持原生 Logprobs 请求与解析。

预设填写常用厂商地址和协议；模型 ID 与可用能力取决于账户、模型版本及上游接口。遇到不支持的可选参数时进行有界兼容重试，未开放的能力不会被当作已经验证。

### 探针与评分

包含词法习惯、概率分布、分词计量与提示词差异、可见思考内容、符号状态追踪、原生工具参数、长上下文凭证和可选视觉计数探针。工具参数同时检查必需字段、类型、枚举和期望值。

Quick / Standard / Deep 分别生成 18 / 46 / 96 条基础探针；视觉模式额外增加 1 / 2 / 4 条。采集参考基准还会重复执行自洽锚点，实际请求数因此高于基础探针数。

### 基准资产与任务

- 采集、保存、重命名、删除和导入导出 `.realbase.json` 基准包。
- 复用已保存基准时不发送参考端请求。
- 当前基准格式为 `realmodel.baseline.v4`。旧版基准需要重新采集。历史报告保留原始结果，并标记旧版 D2 及受其影响的综合结论不可靠。
- 降档重放按维度保留自洽锚点；不允许用低档基准执行高档测试，也不允许从无视觉基准中启用视觉测试。
- 乱序抽样只改变已有题目的选择和顺序，不能保证绕过上游请求缓存。
- 同时只运行一个验真或基准采集任务。取消会释放本地在途请求及重试等待，已经被上游处理的请求仍可能计费。

### 报告与导出

支持历史搜索、多渠道横向对照、六维雷达图、时序散点图、按维度及异常筛选、正文与思考内容及工具调用对照。

可导出 JSON 结构化取证包、独立交互 HTML、Markdown 摘要、PNG 概览及多页 A4 PDF。PDF 为图像页面，包含概览和关键差异摘要；需要全部结构化轨迹时使用 JSON。PDF 生成前验证 JPEG 图像结构、像素内容与尺寸。

### 凭据处理

接口配置中的 API Key 不写入数据库或报告结构。Rust 密钥包装在销毁时清零，验真和采集结束后清空前端密钥输入。上游错误正文不直接持久化；成功响应中回显的当前密钥会被脱敏并排除该样本。

前端字符串、IPC 与 HTTP 库可能产生由运行时管理的内存副本，因此不承诺整个进程所有内存副本都能立即物理擦除。导入文件与模型正文也不等同于已经通过通用敏感信息审查，分享前应确认内容。

## 构建与验证

需要 Node.js 24、Rust stable、Windows MSVC 构建工具和 WebView2。

```powershell
npm ci
npm run build
npm test
npm run test:coverage
cargo test --manifest-path src-tauri/Cargo.toml --locked

# Rust 覆盖率工具只需安装一次
rustup component add llvm-tools-preview
cargo install cargo-llvm-cov --locked --version 0.9.1
cargo coverage --manifest-path src-tauri/Cargo.toml

# 使用已安装的 Edge 从本地静态文件验证界面、PNG 与原生 PDF，不启动开发服务
npm run test:visual

# Windows x64 安装包（构建机需 PowerShell 7 和 Inno Setup 7）
winget install --id JRSoftware.InnoSetup.7 -e --scope user
npm run package:windows
# 验收机需 Python 3，在未安装 RealModel 的测试账户验证窗体、安装、覆盖安装与卸载
npm run test:installer
```

安装程序默认生成在 `src-tauri/target/installer/`，应用安装在当前用户目录。首次打包会下载微软签名的 WebView2 引导程序，目标电脑缺少运行时时需要联网补装。卸载保留本地基准和报告。

在 GitHub 的 **Releases → Publish release** 发布正式版或预发行版后，Actions 会从该标签对应的提交打包。标签使用 `v1.2.3` 或 `v1.2.3-rc.1` 格式（可省略 `v`），安装包版本自动取自标签。Windows x64 生成 Inno 安装程序，macOS 生成同时支持 Intel 和 Apple Silicon 的通用 DMG，Linux x64 和 ARM64 各生成 DEB、RPM、AppImage。全部构建通过后，八个安装包会作为附件加入该 Release。构建失败可在 Actions 重跑。

在 **Actions → 发布桌面安装包 → Run workflow** 可用同一流程试打包；此方式仅将安装包保存在该次运行的 Artifacts 中。目前未配置 Windows 代码签名或 macOS Developer ID 签名、公证。

从 v0.1.1 起，正式客户端启动和空闲时会检查 GitHub 最新正式版，运行期间每六小时再次检查。下载的更新须通过内置公钥和目标版本验签。macOS、Linux 在任务空闲时安装，用户点击提示后重启；Windows 在用户确认重启后交由 Inno 安装并重新打开应用。Linux 根据当前安装格式匹配 AppImage、DEB 或 RPM，系统包更新可能要求管理员授权。v0.1.0 用户需要手动安装一次新客户端。

发布流程从仓库 Secret `TAURI_SIGNING_PRIVATE_KEY` 读取更新私钥，先校验每个更新包，再发布包含签名的 `latest.json`。私钥需要安全备份，后续版本应沿用同一公钥。macOS 的自动更新使用通用 `.app.tar.gz`，手动安装仍使用 DMG。

前端覆盖率门禁检查行、语句、分支和函数均不低于 80%；覆盖全部业务 TS/TSX，排除测试代码、纯类型与启动入口。Rust 门禁检查业务行、区域和函数均不低于 80%，并要求每个业务源文件的行覆盖率不低于 80%；排除测试代码、程序入口与原生对话框命令边界。业务校验、探测引擎、适配器、评分、存储和导出均纳入统计。

前端覆盖率报告位于 `coverage/index.html`，Rust 报告位于 `src-tauri/target/llvm-cov/html/index.html`。GitHub Actions 使用相同检查。自动测试采用本地可控接口，不消耗真实模型 Token。

协议依据：[OpenAI Responses](https://developers.openai.com/api/reference/resources/responses/methods/create)、[Responses 流事件](https://developers.openai.com/api/reference/resources/responses/streaming-events)、[Claude 流事件](https://platform.claude.com/docs/en/build-with-claude/streaming)。
