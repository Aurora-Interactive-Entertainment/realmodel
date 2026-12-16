use crate::models::{AuditReport, VerdictLevel};
use crate::scoring::{HIGH_SIMILARITY,LOW_SIMILARITY};
use crate::reporting::{clustering_note,comparison_label,display_note,display_title,legacy_statistics,request_label,score_available,score_label,visible_alerts};

fn esc_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn scoring_rules()->String {
    format!("总体、各维度和各题型的证据覆盖均须达到 {}%。确定题逐个核对官方锚点的两次作答，要求结果一致。风格和偏好分别要求重复均值至少 {:.0}%。D2 的 {} 个锚点分别要求至少 {:.0}%。缺失项可能改变裁决时仅展示有效样本分。",
        crate::evidence::MIN_COVERAGE_PERCENT,crate::scoring::MIN_STYLE_REPEATABILITY*100.0,
        crate::scoring::probability::ANCHORS,crate::scoring::probability::MIN_REPEATABILITY*100.0)
}

fn legacy_warning(report:&AuditReport)->&'static str {
    if report.scoring_revision<crate::evidence::ALIGNED_PROBABILITY_REVISION {
        "历史统计未按当前规则重算。旧版 D2 的答案概率对齐与官方重复性未经验证，其分数及受其影响的综合结论不可靠。请重新采集官方基准并测试待测端。"
    } else {"历史统计未按当前规则重算。旧版行为分与正确率的计算口径不同，不能与新版横评。"}
}

fn detail_lines(r:&AuditReport)->Vec<String> {
    let mut lines=Vec::new();
    if let Some(b)=&r.observed_behavior {
        lines.push(format!("有效样本行为分 {:.2}%，缺失项按最低和最高分计算，完整计划的可能范围为 {:.2}% 至 {:.2}%。",b.observed,b.minimum,b.maximum));
    }
    if let Some(a)=&r.performance {
        lines.push(format!("确定题正确率（同题配对 {} 条），官方 {:.1}%（{}/{}），待测 {:.1}%（{}/{}）。能力差异为待测减官方，{:+.1} 个百分点。",
            a.evaluated,a.official_correct as f64*100.0/a.evaluated as f64,a.official_correct,a.evaluated,
            a.suspect_correct as f64*100.0/a.evaluated as f64,a.suspect_correct,a.evaluated,a.capability_delta_pp));
    }
    for d in &r.dimension_scores {
        for t in &d.tasks {
            let score=t.similarity.map_or_else(||"未评分".into(),|v|format!("行为分 {v:.1}%"));
            let accuracy=match (t.official_correct,t.suspect_correct,t.capability_delta_pp,t.format_passed) {
                (Some(a),Some(b),Some(delta),_)=>format!("，官方正确 {a}/{}，待测正确 {b}/{}，能力差异 {delta:+.1} 个百分点",t.evaluated,t.evaluated),
                (Some(a),Some(b),None,_)=>format!("，官方正确 {a}/{}，待测正确 {b}/{}",t.scored,t.scored),
                (_,_,_,Some([a,b]))=>format!("，格式达标，官方 {a}/{}，待测 {b}/{}，未核验语义",t.scored,t.scored),
                _=>String::new()
            };
            lines.push(format!("{} {}，可评分 {}/{}，{score}{accuracy}",d.code,t.name,t.scored,t.planned));
        }
    }
    for check in &r.repeat_checks {
        let value=check.similarity.map_or_else(||"不可比".into(),|v|format!("{v:.1}%"));
        lines.push(format!("同题复测 {}，{value}，{}",check.probe_id,if check.crossed {"跨簇"}else{"未确认跨簇"}));
    }
    lines
}

pub fn render_json_report(report: &AuditReport) -> serde_json::Result<String> {
    let mut archive = serde_json::to_value(report)?;
    if legacy_statistics(report) {
        archive["reliability_warning"] = legacy_warning(report).into();
    } else if report.verdict==VerdictLevel::Inconclusive {
        // 保持库内历史结构兼容，导出时明确区分未裁决与实测零分。
        for key in ["calibrated_similarity","raw_similarity","ci_95_low","ci_95_high"] {
            archive[key]=serde_json::Value::Null;
        }
    }
    serde_json::to_string_pretty(&archive)
}

pub fn render_markdown_report(r: &AuditReport) -> String {
    let mut md = String::new();
    md.push_str(&format!("# RealModel 模型行为对比报告：{}\n\n", r.report_title));
    md.push_str(&format!("- **生成时间**：`{}`\n", r.created_at));
    md.push_str(&format!("- **评分证据范围**：{}\n",r.evidence_summary.description()));
    let rules=if legacy_statistics(r){legacy_warning(r).into()}else{scoring_rules()};
    md.push_str(&format!("\n> {rules}\n\n"));
    md.push_str(&format!("- **测试档位**：`{}` (随机种子 `{}`)\n", r.tier.display_name(), r.seed_hex));
    md.push_str(&format!(
        "- **官方参照基准**：`{}`（模型 `{}` · `{}`）\n",
        r.baseline_name,
        r.official_model_id,
        r.official_protocol.display_name()
    ));
    md.push_str(&format!(
        "- **待测提供商**：`{}`（接口 `{}` · 模型 `{}` · `{}`）\n\n",
        r.suspect_label,
        r.suspect_host_masked,
        r.suspect_model_id,
        r.suspect_protocol.display_name()
    ));

    md.push_str("## 1. 核心裁决结论\n\n");
    if r.verdict == VerdictLevel::Inconclusive {
        md.push_str("- **综合行为分**：无法判断（有效证据不足，不提供统计区间）\n");
    } else { md.push_str(&format!(
        "- **综合行为分**：**{:.1}%**（95% 置信区间：`[{:.1}%, {:.1}%]`）\n",
        r.calibrated_similarity, r.ci_95_low, r.ci_95_high
    )); }
    md.push_str(&format!("- **最终定性裁决**：**{}**\n", r.verdict.badge_text()));
    md.push_str(&format!("- **综合判词**：{}\n\n", r.verdict_summary));

    let alerts:Vec<_>=visible_alerts(r).collect();
    if !alerts.is_empty() {
        md.push_str("### 差异与诊断\n\n");
        for alert in alerts {
            md.push_str(&format!(
                "- **[{}] {}**：{}\n",
                alert.severity.to_uppercase(),
                alert.title,
                alert.evidence
            ));
        }
        md.push('\n');
    }

    md.push_str("## 2. 各维度行为分与证据覆盖\n\n");
    md.push_str("| 维度 | 权重 | 行为分 | 诊断说明 |\n| :--- | :---: | :---: | :--- |\n");
    for d in &r.dimension_scores {
        let value=if d.probe_count>0 {format!("{:.1}%",d.calibrated_similarity)}else{"未评分".into()};
        md.push_str(&format!("| {} {} | {:.1}% | {} | {} |\n",d.code,d.title,d.weight_normalized*100.0,value,d.status_note));
    }
    md.push('\n');
    for line in detail_lines(r) {md.push_str(&format!("- {line}\n"));}
    md.push_str("\n## 3. 样本分布与输入计量诊断\n\n");
    md.push_str(&format!("- **双峰分析**：{}\n", clustering_note(r)));
    if let Some(reg) = &r.tokenizer_regression {
        md.push_str(&format!(
            "- **Tokenizer 线性回归**：样本对 `{}`，斜率 `β = {:.4}`，截距 `α = {:+.1} Tokens`，拟合优度 `R² = {:.4}`\n",
            reg.sample_pairs, reg.slope_beta, reg.intercept_alpha, reg.r_squared
        ));
    }
    md.push('\n');

    md.push_str("## 4. 探针差异与采样诊断（含未评分记录，最多 10 条）\n\n请求状态表示接口是否完成，答案差异不等于请求失败。\n\n");
    let mut sorted_items = r.probe_items.clone();
    sorted_items.sort_by(|a, b| {
        a.calibrated_similarity
            .partial_cmp(&b.calibrated_similarity)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    for item in sorted_items.iter().take(10) {
        md.push_str(&format!(
            "### `[{}]` {} — 行为分 `{}`\n",
            item.probe_id, display_title(item), score_label(item)
        ));
        md.push_str(&format!("- **答案对比**：{}\n- **比较依据**：{}\n",comparison_label(item),display_note(item)));
        md.push_str(&format!(
            "- **时序遥测**：官方 TTFT `{:.0}ms` vs 待测 TTFT `{:.0}ms`（单帧均值 `{:.1}` 字符）\n",
            item.official_trace.timing.ttft_ms,
            item.suspect_trace.timing.ttft_ms,
            item.suspect_trace.timing.avg_chars_per_chunk
        ));
        md.push_str(&format!(
            "- **官方输出摘要**：`{}`\n",
            item.official_trace
                .text
                .chars()
                .take(180)
                .collect::<String>()
                .replace('\n', " ")
        ));
        md.push_str(&format!(
            "- **待测输出摘要**：`{}`\n\n",
            item.suspect_trace
                .text
                .chars()
                .take(180)
                .collect::<String>()
                .replace('\n', " ")
        ));
        for (label,trace) in [("官方",&item.official_trace),("待测",&item.suspect_trace)] {
            md.push_str(&format!("- **{label}采样状态**：{}\n\n<details><summary>{label}采样参数与重试诊断</summary><pre>{}</pre></details>\n\n",
                request_label(trace),esc_html(&serde_json::to_string_pretty(&trace.diagnostics).unwrap_or_default())));
        }
    }

    md
}

pub fn render_standalone_html_report(r: &AuditReport) -> String {
    let accent = match r.verdict {
        VerdictLevel::Inconclusive => "#94a3b8",
        VerdictLevel::Authentic => "#10b981",
        VerdictLevel::QuantizedOrModified => "#f59e0b",
        VerdictLevel::DilutedPool => "#f97316",
        VerdictLevel::SpoofedOrReplaced => "#ef4444",
    };

    let radar_svg = build_radar_svg(r);
    let scatter_svg = build_scatter_svg(r);

    let mut alerts_html = String::new();
    for al in visible_alerts(r) {
        let cls = if al.severity == "critical" {
            "border-color:#ef4444;background:rgba(239,68,68,0.10);"
        } else {
            "border-color:#f59e0b;background:rgba(245,158,11,0.10);"
        };
        alerts_html.push_str(&format!(
            r#"<div style="border-left:4px solid;padding:12px 16px;border-radius:8px;margin-bottom:10px;{cls}">
                <div style="font-weight:700;font-size:14px;margin-bottom:4px;">{}</div>
                <div style="font-size:13px;color:#cbd5e1;">{}</div>
            </div>"#,
            esc_html(&al.title),
            esc_html(&al.evidence)
        ));
    }

    let mut dim_rows = String::new();
    for d in &r.dimension_scores {
        let value=if d.probe_count>0 {format!("{:.1}%",d.calibrated_similarity)}else{"未评分".into()};
        dim_rows.push_str(&format!("<tr><td>{} {}</td><td>{:.1}%</td><td>{}</td><td>{}</td></tr>",
            esc_html(&d.code),esc_html(&d.title),d.weight_normalized*100.0,value,esc_html(&d.status_note)));
    }
    let details=detail_lines(r).iter().map(|line|format!("<p>{}</p>",esc_html(line))).collect::<String>();
    let mut sorted_probes = r.probe_items.clone();
    sorted_probes.sort_by(|a, b| {
        a.calibrated_similarity
            .partial_cmp(&b.calibrated_similarity)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let mut diffs_html = String::new();
    for p in &sorted_probes {
        let is_low = !score_available(p) || p.calibrated_similarity < LOW_SIMILARITY || !p.anomaly_tags.is_empty();
        let score_color = if !score_available(p) {"#94a3b8"} else if p.calibrated_similarity >= HIGH_SIMILARITY {
            "#34d399"
        } else if p.calibrated_similarity >= LOW_SIMILARITY {
            "#fbbf24"
        } else {
            "#f87171"
        };
        let tags_html: String = p
            .anomaly_tags
            .iter()
            .map(|t| {
                let (background,color)=if t=="REQUEST_ERROR" {("rgba(239,68,68,0.18)","#fca5a5")} else {("rgba(245,158,11,0.12)","#fcd34d")};
                format!(
                    r#"<span style="background:{background};color:{color};padding:2px 8px;border-radius:999px;font-size:11px;margin-right:6px;">{}</span>"#,
                    esc_html(if t=="TIE_BREAKER_DIVERGED" {"选择偏好不同"} else {t})
                )
            })
            .collect();

        let off_think = p
            .official_trace
            .thinking_text
            .as_deref()
            .map(|t| {
                format!(
                    r#"<div style="background:#0f172a;border:1px dashed #334155;padding:8px;border-radius:6px;margin-bottom:8px;font-size:12px;color:#94a3b8;"><strong>[Thinking]</strong> {}</div>"#,
                    esc_html(&t.chars().take(600).collect::<String>())
                )
            })
            .unwrap_or_default();

        let sus_think = p
            .suspect_trace
            .thinking_text
            .as_deref()
            .map(|t| {
                format!(
                    r#"<div style="background:#0f172a;border:1px dashed #334155;padding:8px;border-radius:6px;margin-bottom:8px;font-size:12px;color:#94a3b8;"><strong>[Thinking{}]</strong> {}</div>"#,
                    if p.suspect_trace.has_faked_think_tag { " · 正文中的思考标签" } else { "" },
                    esc_html(&t.chars().take(600).collect::<String>())
                )
            })
            .unwrap_or_default();

        let off_tools = if !p.official_trace.tool_calls.is_empty() {
            format!(
                r#"<div style="font-family:monospace;font-size:12px;color:#38bdf8;margin-bottom:6px;">ToolCall: {}</div>"#,
                esc_html(&serde_json::to_string(&p.official_trace.tool_calls).unwrap_or_default())
            )
        } else {
            String::new()
        };
        let sus_tools = if !p.suspect_trace.tool_calls.is_empty() {
            format!(
                r#"<div style="font-family:monospace;font-size:12px;color:#38bdf8;margin-bottom:6px;">ToolCall: {}</div>"#,
                esc_html(&serde_json::to_string(&p.suspect_trace.tool_calls).unwrap_or_default())
            )
        } else {
            String::new()
        };

        diffs_html.push_str(&format!(
            r#"<details class="probe-card" data-low="{}" style="background:#1e293b;border:1px solid #334155;border-radius:10px;margin-bottom:10px;padding:12px 16px;">
                <summary style="cursor:pointer;display:flex;justify-content:space-between;align-items:center;gap:12px;">
                    <div>
                        <span style="color:#94a3b8;font-family:monospace;font-size:12px;">[{}]</span>
                        <strong style="margin-left:6px;">{}</strong>
                        <span style="margin-left:8px;">{}</span>
                    </div>
                    <div style="font-weight:800;color:{};white-space:nowrap;">行为分 {} · TTFT {:.0}ms</div>
                </summary>
                <div style="margin-top:12px;padding-top:12px;border-top:1px solid #334155;font-size:13px;">
                    <div style="color:#cbd5e1;margin-bottom:8px;"><strong>答案对比：</strong>{}<br/><strong>比较依据：</strong>{}</div>
                    <div style="background:#0f172a;padding:8px 10px;border-radius:6px;color:#94a3b8;font-size:12px;margin-bottom:10px;white-space:pre-wrap;"><strong>Prompt 摘要：</strong>{}</div>
                    <div style="display:grid;grid-template-columns:1fr 1fr;gap:12px;">
                        <div style="background:#0b1120;border:1px solid #1e293b;border-radius:8px;padding:10px;">
                            <div style="font-size:12px;color:#34d399;font-weight:700;margin-bottom:6px;">官方基准响应 (TTFT {:.0}ms · In {:?} / Out {:?})</div>
                            {}{}<div style="white-space:pre-wrap;font-size:12px;color:#e2e8f0;">{}</div>{}
                        </div>
                        <div style="background:#0b1120;border:1px solid #1e293b;border-radius:8px;padding:10px;">
                            <div style="font-size:12px;color:#f59e0b;font-weight:700;margin-bottom:6px;">待测渠道响应 (TTFT {:.0}ms · In {:?} / Out {:?})</div>
                            {}{}<div style="white-space:pre-wrap;font-size:12px;color:#e2e8f0;">{}</div>{}
                        </div>
                    </div>
                </div>
            </details>"#,
            if is_low { "1" } else { "0" },
            esc_html(&p.probe_id),
            esc_html(&display_title(p)),
            tags_html,
            score_color,
            score_label(p),
            p.suspect_trace.timing.ttft_ms,
            comparison_label(p),
            esc_html(&display_note(p)),
            esc_html(&p.full_prompt.chars().take(420).collect::<String>()),
            p.official_trace.timing.ttft_ms,
            p.official_trace.usage.input_tokens,
            p.official_trace.usage.output_tokens,
            off_think,
            off_tools,
            esc_html(&p.official_trace.text.chars().take(1200).collect::<String>()),
            trace_diagnostics_html(&p.official_trace),
            p.suspect_trace.timing.ttft_ms,
            p.suspect_trace.usage.input_tokens,
            p.suspect_trace.usage.output_tokens,
            sus_think,
            sus_tools,
            esc_html(&format!("{}\n{}",p.suspect_trace.error.as_deref().unwrap_or_default(),p.suspect_trace.text.chars().take(1200).collect::<String>())),
            trace_diagnostics_html(&p.suspect_trace)
        ));
    }

    let reg_note = r
        .tokenizer_regression
        .as_ref()
        .map(|reg| {
            format!(
                "Tokenizer 线性回归: 斜率 β = {:.4}, 截距 α = {:+.1} Tokens, R² = {:.4} (样本对 {})",
                reg.slope_beta, reg.intercept_alpha, reg.r_squared, reg.sample_pairs
            )
        })
        .unwrap_or_else(|| "Tokenizer 线性回归: 接口未返回足够 input_tokens 样本对".to_string());

    format!(
        r#"<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="UTF-8" />
<meta name="viewport" content="width=device-width, initial-scale=1.0" />
<title>RealModel 验真报告 — {title}</title>
<style>
  body {{ margin:0; font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,"PingFang SC","Microsoft YaHei",sans-serif; background:#090d16; color:#f1f5f9; line-height:1.55; }}
  .wrap {{ max-width:1180px; margin:0 auto; padding:28px 20px 60px; }}
  .hero {{ background:linear-gradient(135deg,#111827,#1e293b); border:1px solid #334155; border-top:4px solid {accent}; border-radius:16px; padding:24px; margin-bottom:20px; }}
  .grid2 {{ display:grid; grid-template-columns:1fr 1fr; gap:18px; margin-bottom:20px; }}
  .card {{ background:#111827; border:1px solid #1f2937; border-radius:14px; padding:18px; }}
  table {{ width:100%; border-collapse:collapse; font-size:13px; }}
  th, td {{ text-align:left; padding:10px 8px; border-bottom:1px solid #1f2937; }}
  th {{ color:#94a3b8; font-weight:600; }}
  button.flt {{ background:#1e293b; color:#e2e8f0; border:1px solid #334155; border-radius:8px; padding:6px 14px; cursor:pointer; margin-right:8px; font-size:12px; }}
  button.flt.active {{ background:#4f46e5; border-color:#6366f1; }}
  @media (max-width:860px) {{ .grid2 {{ grid-template-columns:1fr; }} }}
</style>
</head>
<body>
<div class="wrap">
  <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:14px;color:#94a3b8;font-size:12px;">
    <div><strong>RealModel</strong> · 模型行为对比报告</div>
    <div>生成时间: {created_at} · 档位: {tier} · 种子: {seed}</div>
  </div>

  <div class="hero">
    <div style="display:flex;justify-content:space-between;align-items:flex-start;flex-wrap:wrap;gap:20px;">
      <div style="flex:1;min-width:280px;">
        <div style="display:inline-block;background:{accent}22;color:{accent};border:1px solid {accent};padding:4px 12px;border-radius:999px;font-weight:700;font-size:13px;margin-bottom:10px;">{badge}</div>
        <h1 style="margin:0 0 8px;font-size:24px;">{title}</h1>
        <div style="font-size:13px;color:#94a3b8;margin-bottom:12px;">
          官方基准: <strong>{off_model}</strong> ({off_proto}) &nbsp;|&nbsp;
          待测渠道: <strong>{sus_label}</strong> · <code>{sus_host}</code> · <strong>{sus_model}</strong> ({sus_proto})
        </div>
        <div style="font-size:14px;color:#e2e8f0;">{summary}</div>
      </div>
      <div style="text-align:right;background:#090d16;padding:16px 22px;border-radius:12px;border:1px solid #1f2937;">
        <div style="font-size:12px;color:#94a3b8;">综合行为分</div>
        <div style="font-size:44px;font-weight:900;color:{accent};line-height:1.1;">{score_display}</div>
        <div style="font-size:12px;color:#94a3b8;margin-top:4px;">{interval_display}</div>
      </div>
    </div>
  </div>

  <div class="card" style="margin-bottom:20px;"><strong>评分证据范围</strong><p>{evidence_summary}</p><p>{statistics_note}</p></div>
  {alerts_html}

  <div class="grid2">
    <div class="card">
      <h3 style="margin:0 0 10px;font-size:15px;">达标维度行为分</h3>
      {radar_svg}
    </div>
    <div class="card">
      <h3 style="margin:0 0 10px;font-size:15px;">单请求首字延迟 (TTFT) × 行为分</h3>
      {scatter_svg}
      <div style="font-size:12px;color:#94a3b8;margin-top:8px;">{dilution_summary}<br/>{reg_note}</div>
    </div>
  </div>

  <div class="card" style="margin-bottom:20px;">
    <h3 style="margin:0 0 12px;font-size:15px;">行为分与任务正确率</h3>
    <table>
      <thead>
        <tr><th>测试维度</th><th>权重</th><th>行为分</th><th>诊断说明</th></tr>
      </thead>
      <tbody>{dim_rows}</tbody>
    </table>
    {details}
  </div>

  <div class="card">
    <div style="display:flex;justify-content:space-between;align-items:center;margin-bottom:14px;">
      <h3 style="margin:0;font-size:15px;">逐探针回答对比与请求诊断 ({probe_total} 条)</h3>
      <div>
        <button class="flt active" onclick="filterCards('all', this)">全部探针</button>
        <button class="flt" onclick="filterCards('low', this)">仅看差异/待核查项</button>
      </div>
    </div>
    {diffs_html}
  </div>
</div>
<script>
function filterCards(mode, btn) {{
  document.querySelectorAll('button.flt').forEach(b => b.classList.remove('active'));
  btn.classList.add('active');
  document.querySelectorAll('.probe-card').forEach(el => {{
    if (mode === 'all') el.style.display = '';
    else el.style.display = el.getAttribute('data-low') === '1' ? '' : 'none';
  }});
}}
</script>
</body>
</html>"#,
        title = esc_html(&r.report_title),
        created_at = esc_html(&r.created_at),
        tier = esc_html(r.tier.display_name()),
        seed = esc_html(&r.seed_hex),
        accent = accent,
        badge = if legacy_statistics(r) {"旧版报告 · 历史统计".into()} else {esc_html(r.verdict.badge_text())},
        evidence_summary=esc_html(&r.evidence_summary.description()),
        statistics_note=if legacy_statistics(r) {legacy_warning(r).into()} else {scoring_rules()},
        off_model = esc_html(&r.official_model_id),
        off_proto = esc_html(r.official_protocol.display_name()),
        sus_label = esc_html(&r.suspect_label),
        sus_host = esc_html(&r.suspect_host_masked),
        sus_model = esc_html(&r.suspect_model_id),
        sus_proto = esc_html(r.suspect_protocol.display_name()),
        summary = esc_html(&r.verdict_summary),
        score_display = if r.verdict == VerdictLevel::Inconclusive { "无法判断".into() } else { format!("{:.1}%",r.calibrated_similarity) },
        interval_display = if r.verdict == VerdictLevel::Inconclusive { "有效证据不足，不提供统计区间".into() } else { format!("Bootstrap 95% CI [{:.1}%, {:.1}%]",r.ci_95_low,r.ci_95_high) },
        alerts_html = alerts_html,
        radar_svg = radar_svg,
        scatter_svg = scatter_svg,
        dilution_summary = esc_html(clustering_note(r)),
        reg_note = esc_html(&reg_note),
        dim_rows = dim_rows,
        probe_total = r.probe_items.len(),
        diffs_html = diffs_html,
    )
}

fn trace_diagnostics_html(trace:&crate::models::CanonicalTrace)->String {
    format!("<details><summary>请求执行：{}</summary><p>接口请求完成不代表回答一致，请查看答案对比。</p><pre style=\"white-space:pre-wrap;overflow-wrap:anywhere\">{}</pre></details>",request_label(trace),
        esc_html(&serde_json::to_string_pretty(&trace.diagnostics).unwrap_or_default()))
}

fn build_radar_svg(r: &AuditReport) -> String {
    let cx = 210.0f64;
    let cy = 145.0f64;
    let radius = 100.0f64;
    let active:Vec<_>=r.dimension_scores.iter().filter(|d|d.active).collect();
    let n=active.len();
    if n<3 {return "<p>达标维度不足，未绘制雷达图。</p>".into();}

    let mut grid_polys = String::new();
    for ring in [0.25, 0.5, 0.75, 1.0] {
        let mut pts = Vec::new();
        for i in 0..n {
            let angle = -std::f64::consts::FRAC_PI_2 + (i as f64) * 2.0 * std::f64::consts::PI / (n as f64);
            let x = cx + radius * ring * angle.cos();
            let y = cy + radius * ring * angle.sin();
            pts.push(format!("{:.1},{:.1}", x, y));
        }
        grid_polys.push_str(&format!(
            r##"<polygon points="{}" fill="none" stroke="#1e293b" stroke-width="1" />"##,
            pts.join(" ")
        ));
    }

    let mut axes = String::new();
    let mut base_pts = Vec::new();
    let mut sus_pts = Vec::new();

    for (i, d) in active.iter().enumerate() {
        let angle = -std::f64::consts::FRAC_PI_2 + (i as f64) * 2.0 * std::f64::consts::PI / (n as f64);
        let ax = cx + radius * angle.cos();
        let ay = cy + radius * angle.sin();
        let lx = cx + (radius + 26.0) * angle.cos();
        let ly = cy + (radius + 18.0) * angle.sin();
        axes.push_str(&format!(
            r##"<line x1="{cx}" y1="{cy}" x2="{ax:.1}" y2="{ay:.1}" stroke="#334155" stroke-width="1" />
               <text x="{lx:.1}" y="{ly:.1}" fill="#cbd5e1" font-size="11" text-anchor="middle">{code} ({val:.0}%)</text>"##,
            code = esc_html(&d.code),
            val = d.calibrated_similarity
        ));

        base_pts.push(format!("{:.1},{:.1}", ax, ay));
        let ratio = (d.calibrated_similarity / 100.0).clamp(0.0, 1.0);
        let sx = cx + radius * ratio * angle.cos();
        let sy = cy + radius * ratio * angle.sin();
        sus_pts.push(format!("{:.1},{:.1}", sx, sy));
    }

    format!(
        r##"<svg viewBox="0 0 420 290" width="100%" height="260">
            {grid_polys}
            {axes}
            <polygon points="{base}" fill="rgba(16,185,129,0.07)" stroke="#10b981" stroke-dasharray="4 3" stroke-width="1.5" />
            <polygon points="{sus}" fill="rgba(99,102,241,0.30)" stroke="#818cf8" stroke-width="2.2" />
        </svg>"##,
        base = base_pts.join(" "),
        sus = sus_pts.join(" ")
    )
}

fn build_scatter_svg(r: &AuditReport) -> String {
    if legacy_statistics(r) {return "<p>历史聚类未按当前证据资格重算。</p>".into();}
    let w = 420.0f64;
    let h = 230.0f64;
    let pad_l = 42.0;
    let pad_r = 18.0;
    let pad_t = 16.0;
    let pad_b = 32.0;

    let max_ttft = r
        .probe_items
        .iter()
        .filter(|p|score_available(p) && p.cluster_label!="unclassified")
        .map(|i| i.suspect_trace.timing.ttft_ms)
        .fold(1000.0f64, f64::max)
        .max(200.0);

    let mut dots = String::new();
    for p in &r.probe_items {
        if !score_available(p) || p.cluster_label=="unclassified" {continue;}
        let x_ratio = (p.suspect_trace.timing.ttft_ms / max_ttft).clamp(0.0, 1.0);
        let y_ratio = (p.calibrated_similarity / 100.0).clamp(0.0, 1.0);
        let x = pad_l + x_ratio * (w - pad_l - pad_r);
        let y = pad_t + (1.0 - y_ratio) * (h - pad_t - pad_b);
        let color = if p.cluster_label == "degraded_cluster" || p.calibrated_similarity < LOW_SIMILARITY {
            "#f97316"
        } else {
            "#38bdf8"
        };
        dots.push_str(&format!(
            r##"<circle cx="{x:.1}" cy="{y:.1}" r="5" fill="{color}" fill-opacity="0.82" stroke="#0f172a" stroke-width="1">
                <title>[{}] {} — 行为分 {:.1}%, TTFT {:.0}ms</title>
            </circle>"##,
            esc_html(&p.probe_id),
            esc_html(&display_title(p)),
            p.calibrated_similarity,
            p.suspect_trace.timing.ttft_ms
        ));
    }

    format!(
        r##"<svg viewBox="0 0 420 230" width="100%" height="220">
            <line x1="{pad_l}" y1="{pad_t}" x2="{pad_l}" y2="{by}" stroke="#334155" />
            <line x1="{pad_l}" y1="{by}" x2="{rx}" y2="{by}" stroke="#334155" />
            <text x="8" y="26" fill="#94a3b8" font-size="10">100%</text>
            <text x="14" y="{by}" fill="#94a3b8" font-size="10">0%</text>
            <text x="{pad_l}" y="222" fill="#94a3b8" font-size="10">0ms</text>
            <text x="{rx_lbl}" y="222" fill="#94a3b8" font-size="10">{max_ttft:.0}ms (TTFT)</text>
            {dots}
        </svg>"##,
        by = h - pad_b,
        rx = w - pad_r,
        rx_lbl = w - pad_r - 78.0,
        max_ttft = max_ttft,
        dots = dots
    )
}


#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PdfPagePayload {
    pub width_px: u32,
    pub height_px: u32,
    pub jpeg_base64: String,
}

/// Builds a standards-compliant multi-page PDF 1.4 document from high-DPI A4 JPEG page slices.
/// Preserves CJK fonts, dark-theme gradients, and ECharts visualizations with zero font-missing issues.
pub fn build_pdf_from_jpeg_pages(pages: &[PdfPagePayload]) -> Result<Vec<u8>, String> {
    use base64::Engine;
    const MAX_PAGES: usize = 200;
    const MAX_PAGE_PIXELS: u64 = 16_000_000;
    const MAX_DOCUMENT_BYTES: usize = 64 * 1024 * 1024;

    if pages.is_empty() {
        return Err("没有可写入 PDF 的页面图像数据".to_string());
    }
    if pages.len() > MAX_PAGES { return Err("PDF 页数超过 200 页上限".into()); }

    let mut decoded_pages: Vec<(u32, u32, Vec<u8>)> = Vec::with_capacity(pages.len());
    let mut total_bytes = 0;
    for (idx, p) in pages.iter().enumerate() {
        let clean_b64 = p
            .jpeg_base64
            .split_once(',')
            .map(|(_, b)| b)
            .unwrap_or(&p.jpeg_base64);
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(clean_b64.trim())
            .map_err(|e| format!("第 {} 页 JPEG Base64 解码失败: {}", idx + 1, e))?;
        total_bytes += bytes.len();
        if total_bytes > MAX_DOCUMENT_BYTES { return Err("PDF 图像总量超过 64 MiB 上限".into()); }
        let reader = image::ImageReader::with_format(std::io::Cursor::new(&bytes),image::ImageFormat::Jpeg);
        let (width,height) = reader.into_dimensions().map_err(|_| format!("第 {} 页 JPEG 结构无效",idx+1))?;
        if width == 0 || height == 0 || (width,height) != (p.width_px,p.height_px)
            || u64::from(width)*u64::from(height) > MAX_PAGE_PIXELS {
            return Err(format!("第 {} 页尺寸不匹配或超过图像上限",idx+1));
        }
        let decoded = image::load_from_memory_with_format(&bytes,image::ImageFormat::Jpeg)
            .map_err(|_| format!("第 {} 页 JPEG 像素解码失败",idx+1))?;
        if decoded.color() != image::ColorType::Rgb8 { return Err("PDF 页面需要 RGB JPEG 图像".into()); }
        decoded_pages.push((width, height, bytes));
    }

    let mut out: Vec<u8> = Vec::with_capacity(256 * 1024);
    out.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

    let total_objects = 2 + decoded_pages.len() * 3; // obj 1..=total_objects
    let mut offsets: Vec<usize> = vec![0; total_objects + 1];

    // 1 0 obj: Catalog
    offsets[1] = out.len();
    out.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");

    // 2 0 obj: Pages Root
    offsets[2] = out.len();
    let kids_refs: Vec<String> = (0..decoded_pages.len())
        .map(|i| format!("{} 0 R", 3 + i * 3))
        .collect();
    let pages_obj = format!(
        "2 0 obj\n<< /Type /Pages /Kids [{}] /Count {} >>\nendobj\n",
        kids_refs.join(" "),
        decoded_pages.len()
    );
    out.extend_from_slice(pages_obj.as_bytes());

    // Per-page objects: Page (base), Content Stream (base+1), JPEG XObject (base+2)
    for (i, (w_px, h_px, jpeg_bytes)) in decoded_pages.iter().enumerate() {
        let page_id = 3 + i * 3;
        let content_id = 4 + i * 3;
        let image_id = 5 + i * 3;

        let page_w_pt = 595.28f64;
        let page_h_pt = (page_w_pt * (*h_px as f64) / (*w_px as f64)).clamp(200.0, 2000.0);

        offsets[page_id] = out.len();
        let page_dict = format!(
            "{page_id} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {page_w_pt:.2} {page_h_pt:.2}] \
             /Resources << /ProcSet [/PDF /ImageC] /XObject << /Im0 {image_id} 0 R >> >> \
             /Contents {content_id} 0 R >>\nendobj\n"
        );
        out.extend_from_slice(page_dict.as_bytes());

        offsets[content_id] = out.len();
        let stream_cmd = format!(
            "q\n{page_w_pt:.2} 0 0 {page_h_pt:.2} 0 0 cm\n/Im0 Do\nQ\n"
        );
        let content_obj = format!(
            "{content_id} 0 obj\n<< /Length {} >>\nstream\n{}endstream\nendobj\n",
            stream_cmd.len(),
            stream_cmd
        );
        out.extend_from_slice(content_obj.as_bytes());

        offsets[image_id] = out.len();
        let img_header = format!(
            "{image_id} 0 obj\n<< /Type /XObject /Subtype /Image /Width {w_px} /Height {h_px} \
             /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
            jpeg_bytes.len()
        );
        out.extend_from_slice(img_header.as_bytes());
        out.extend_from_slice(jpeg_bytes);
        out.extend_from_slice(b"\nendstream\nendobj\n");
    }

    let xref_offset = out.len();
    let xref_count = total_objects + 1;
    out.extend_from_slice(format!("xref\n0 {}\n", xref_count).as_bytes());
    out.extend_from_slice(b"0000000000 65535 f \r\n");
    for offset in offsets.iter().skip(1) {
        out.extend_from_slice(format!("{:010} 00000 n \r\n", offset).as_bytes());
    }

    let trailer = format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
        xref_count, xref_offset
    );
    out.extend_from_slice(trailer.as_bytes());

    Ok(out)
}
