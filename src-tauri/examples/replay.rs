//! 用法：cargo run --example replay -- <本地数据库> [标签.json]
//! 标签数组中的每项为 {"report_id":"…","label":"same"|"different"|"mixed","ratio":0.2}。
//! 仅 mixed 需要 ratio，表示已知的混合比例。无标签时对最新完整报告进行离线对照。
use realmodel_lib::{baseline, models::*, scoring};
use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Sample {
    old: AuditReport,
    baseline: OfficialBaselineSummary,
    records: Vec<BaselineProbeRecord>,
    traces: Vec<CanonicalTrace>,
}

impl Sample {
    fn load(db: &Connection, id: &str) -> Result<Self> {
        let json: String =
            db.query_row("SELECT report_json FROM audit_reports WHERE id=?1", [id], |row| {
                row.get(0)
            })?;
        let old: AuditReport = serde_json::from_str(&json)?;
        let summary: String = db.query_row(
            "SELECT summary_json FROM official_baselines WHERE id=?1",
            [&old.baseline_id],
            |row| row.get(0),
        )?;
        let mut query =
            db.prepare("SELECT record_json FROM baseline_probes WHERE baseline_id=?1 ORDER BY seq_idx")?;
        let probes = query
            .query_map([&old.baseline_id], |row| row.get::<_, String>(0))?
            .map(|row| Ok(serde_json::from_str(&row?)?))
            .collect::<Result<Vec<_>>>()?;
        let mut bundle = PortableBaselineBundle {
            format_version: baseline::BASELINE_FORMAT.into(),
            exported_at: String::new(),
            summary: serde_json::from_str(&summary)?,
            probes,
        };
        baseline::validate_bundle(&mut bundle)?;
        if old.baseline_id != bundle.summary.id || old.seed_hex != bundle.summary.seed_hex || old.id != id {
            return Err("报告与基准不匹配".into());
        }
        let mut index: HashMap<_, _> = bundle
            .probes
            .into_iter()
            .map(|r| (r.probe.probe_id.clone(), r))
            .collect();
        let mut records = Vec::new();
        let mut traces = Vec::new();
        for p in &old.probe_items {
            let record = index.remove(&p.probe_id).ok_or("题目重复或无法匹配基准")?;
            if record.probe.user_prompt != p.full_prompt
                || record.probe.dimension != p.dimension
                || serde_json::to_value(&record.official_primary)? != serde_json::to_value(&p.official_trace)?
            {
                return Err("题面或官方响应与基准不一致".into());
            }
            records.push(record);
            traces.push(p.suspect_trace.clone());
        }
        let mut counts = old.tier.probe_counts();
        if records.iter().any(|r| r.probe.image_png_base64.is_some()) {
            counts[5] += old.tier.vision_count();
        }
        if old.early_stopped
            || ProbeDimension::all()
                .into_iter()
                .zip(counts)
                .any(|(d, n)| records.iter().filter(|r| r.probe.dimension == d).count() != n)
        {
            return Err("缺少完整任务计划，不能复算".into());
        }
        bundle.summary.self_baselines = scoring::compute_self_baselines(&records);
        Ok(Self {
            old,
            baseline: bundle.summary,
            records,
            traces,
        })
    }

    fn score(&self, traces: &[CanonicalTrace]) -> AuditReport {
        let r = &self.old;
        scoring::build_full_audit_report(
            r.id.clone(),
            r.report_title.clone(),
            r.created_at.clone(),
            r.tier,
            r.reference_mode.clone(),
            &self.baseline,
            r.suspect_label.clone(),
            r.suspect_protocol,
            r.suspect_host_masked.clone(),
            r.suspect_model_id.clone(),
            &self.records,
            traces,
            false,
            None,
        )
    }

    fn controls(&self) {
        let original = self.score(&self.traces);
        println!(
            "报告 {}，原版 v{} {:.4}%，当前 v{}",
            self.old.id, self.old.scoring_revision, self.old.calibrated_similarity, original.scoring_revision
        );
        if let Some(a) = &original.performance {
            println!(
                "确定题 {} 条，官方正确 {}，待测正确 {}，能力差异 {:+.2} 个百分点",
                a.evaluated, a.official_correct, a.suspect_correct, a.capability_delta_pp
            );
        }
        println!("{}", original.dilution.summary);
        for d in &original.dimension_scores {
            println!(
                "{} {:.2}%  锚点均值 {:.2}%  {}",
                d.code,
                d.raw_similarity,
                d.official_self_baseline,
                d.tasks
                    .iter()
                    .map(|t| {
                        let result =
                            t.official_correct
                                .zip(t.suspect_correct)
                                .map_or_else(String::new, |(a, b)| {
                                    format!(
                                        " 官方正确 {a}/{} 待测正确 {b}/{} 差异 {:+.2} 个百分点",
                                        t.evaluated,
                                        t.evaluated,
                                        t.capability_delta_pp.unwrap_or_default()
                                    )
                                });
                        format!("{} {}/{}{result}", t.name, t.scored, t.planned)
                    })
                    .collect::<Vec<_>>()
                    .join("  ")
            );
        }
        let mut lp = original
            .probe_items
            .iter()
            .filter(|p| p.js_divergence.is_some() && realmodel_lib::evidence::is_scorable(p))
            .collect::<Vec<_>>();
        lp.sort_by(|a, b| a.raw_similarity.total_cmp(&b.raw_similarity));
        let min = lp.first().map(|p| &p.probe_id);
        let max = lp.last().map(|p| &p.probe_id);
        for case in [
            "原样",
            "D4 中间值列表",
            "D4 中间值加粗",
            "D4 三题答错",
            "D4 三题答错改一题超时",
            "D4 三题答错改两题超时",
            "D6 视觉缺半",
            "首包时间相同",
            "D4 终值追加 0",
            "D4 终值改为 -9999",
            "D3 计量增加 10%",
            "D2 仅留最低",
            "D2 仅留最高",
            "D2 全缺",
            "D5 全缺",
        ] {
            let mut traces = self.traces.clone();
            let mut arithmetic = 0;
            let mut vision = 0;
            let images = self
                .records
                .iter()
                .filter(|r| r.probe.image_png_base64.is_some())
                .count();
            for (p, t) in original.probe_items.iter().zip(&mut traces) {
                match (case, p.dimension) {
                    ("D4 中间值列表" | "D4 中间值加粗", ProbeDimension::ThinkingChain) => {
                        t.text = t
                            .text
                            .lines()
                            .map(|line| {
                                if !line.starts_with("R1") && !line.starts_with("R2") {
                                    return line.to_owned();
                                }
                                if case == "D4 中间值列表" {
                                    format!("- {line}")
                                } else {
                                    format!("**{}**{}", &line[..2], &line[2..])
                                }
                            })
                            .collect::<Vec<_>>()
                            .join("\n");
                    }
                    (
                        "D4 三题答错" | "D4 三题答错改一题超时" | "D4 三题答错改两题超时",
                        ProbeDimension::ThinkingChain,
                    ) if arithmetic < 3 => {
                        let failed = match case {
                            "D4 三题答错改一题超时" => 1,
                            "D4 三题答错改两题超时" => 2,
                            _ => 0,
                        };
                        if arithmetic < failed {
                            t.error = Some("离线模拟超时".into());
                            t.text.clear();
                            t.finish_reason = None;
                        } else {
                            t.text = format!("{}0", t.text.trim_end());
                        }
                        arithmetic += 1;
                    }
                    ("D6 视觉缺半", ProbeDimension::LongContextVision)
                        if p.probe_id.contains("-VIS-") && vision < images / 2 =>
                    {
                        t.error = Some("离线排除视觉题".into());
                        vision += 1;
                    }
                    ("首包时间相同", _) => t.timing.ttft_ms = p.official_trace.timing.ttft_ms,
                    ("D4 终值追加 0", ProbeDimension::ThinkingChain) => {
                        t.text = format!("{}0", t.text.trim_end())
                    }
                    ("D4 终值改为 -9999", ProbeDimension::ThinkingChain) => {
                        t.text = format!("{}FINAL=-9999", t.text.rsplit_once("FINAL=").map_or("", |v| v.0))
                    }
                    ("D3 计量增加 10%", ProbeDimension::TokenizerWrapper) => {
                        t.usage.input_tokens = p
                            .official_trace
                            .usage
                            .input_tokens
                            .map(|n| (n as f64 * 1.1).round() as u32)
                    }
                    ("D2 仅留最低", ProbeDimension::LogprobsDist) if Some(&p.probe_id) != min => {
                        t.logprobs.clear()
                    }
                    ("D2 仅留最高", ProbeDimension::LogprobsDist) if Some(&p.probe_id) != max => {
                        t.logprobs.clear()
                    }
                    ("D2 全缺", ProbeDimension::LogprobsDist) => t.logprobs.clear(),
                    ("D5 全缺", ProbeDimension::CapabilityTool) => t.error = Some("离线排除".into()),
                    _ => {}
                }
            }
            let r = self.score(&traces);
            if let Some(b) = &r.observed_behavior {
                println!(
                    "有效样本 {:.2}%，缺失项影响范围 {:.2}% 至 {:.2}%",
                    b.observed, b.minimum, b.maximum
                );
            }
            println!(
                "{case}  {}/{}  D4 {:.2}%  β {}  {}  {}  双峰 {}",
                r.evidence_summary.scored,
                r.evidence_summary.total,
                r.dimension_scores[3].raw_similarity,
                r.tokenizer_regression
                    .map_or_else(|| "—".into(), |reg| format!("{:.5}", reg.slope_beta)),
                r.verdict.badge_text(),
                if r.verdict == VerdictLevel::Inconclusive {
                    "—".into()
                } else {
                    format!(
                        "{:.4}% [{:.2}, {:.2}]",
                        r.calibrated_similarity, r.ci_95_low, r.ci_95_high
                    )
                },
                if r.dilution.is_diluted_bimodal {
                    "是"
                } else {
                    "否"
                }
            );
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "label", rename_all = "snake_case", deny_unknown_fields)]
enum Label {
    Same { report_id: String },
    Different { report_id: String },
    Mixed { report_id: String, ratio: f64 },
}

#[derive(Default)]
struct Metrics {
    same: usize,
    different: usize,
    false_alerts: usize,
    misses: usize,
    unresolved: usize,
    mixed: usize,
    missing_modes: usize,
    absolute_error: f64,
}

impl Metrics {
    fn observe(&mut self, label: &Label, verdict: VerdictLevel, low: Option<f64>) -> Result<()> {
        if matches!(label,Label::Mixed{ratio,..} if !(0.0..1.0).contains(ratio)||*ratio==0.0) {
            return Err("混合比例必须在 0 和 1 之间".into());
        }
        if verdict == VerdictLevel::Inconclusive {
            self.unresolved += 1;
            return Ok(());
        }
        match label {
            Label::Same { .. } => {
                self.same += 1;
                self.false_alerts += usize::from(verdict != VerdictLevel::Authentic);
            }
            Label::Different { .. } => {
                self.different += 1;
                self.misses += usize::from(verdict == VerdictLevel::Authentic);
            }
            Label::Mixed { ratio, .. } => {
                if let Some(observed) = low {
                    self.mixed += 1;
                    self.absolute_error += (observed - ratio).abs();
                } else {
                    self.missing_modes += 1;
                }
            }
        }
        Ok(())
    }
}

fn rate(n: f64, total: usize) -> String {
    if total == 0 {
        "无样本".into()
    } else {
        format!("{:.2}%", n * 100.0 / total as f64)
    }
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let db = Connection::open_with_flags(
        args.next().ok_or("请指定数据库路径")?,
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    if let Some(path) = args.next() {
        let labels: Vec<Label> = serde_json::from_reader(std::fs::File::open(path)?)?;
        let mut seen = HashSet::new();
        let mut m = Metrics::default();
        for label in &labels {
            let id = match label {
                Label::Same { report_id }
                | Label::Different { report_id }
                | Label::Mixed { report_id, .. } => report_id,
            };
            if !seen.insert(id) {
                return Err("同一报告不能重复标注".into());
            }
            if db.query_row(
                "SELECT json_extract(report_json,'$.early_stopped') FROM audit_reports WHERE id=?1",
                [id],
                |row| row.get::<_, bool>(0),
            )? {
                m.observe(label, VerdictLevel::Inconclusive, None)?;
                continue;
            }
            let sample = Sample::load(&db, id)?;
            let r = sample.score(&sample.traces);
            m.observe(
                label,
                r.verdict,
                r.dilution
                    .is_diluted_bimodal
                    .then_some(r.dilution.estimated_diluted_ratio),
            )?;
        }
        println!("相同来源误报 {}/{} {}，不同来源漏报 {}/{} {}，未裁决 {}，混合样本未识别双峰 {}，检出双峰 {} 份的低分占比平均绝对误差 {}",
            m.false_alerts,m.same,rate(m.false_alerts as f64,m.same),m.misses,m.different,rate(m.misses as f64,m.different),
            m.unresolved,m.missing_modes,m.mixed,rate(m.absolute_error,m.mixed));
    } else {
        let id:String=db.query_row("SELECT id FROM audit_reports WHERE json_extract(report_json,'$.early_stopped')=0 ORDER BY created_at DESC LIMIT 1",[],|row|row.get(0))?;
        Sample::load(&db, &id)?.controls();
    }
    Ok(())
}

#[test]
fn labels_separate_unresolved_and_unobserved_modes() {
    let mut m = Metrics::default();
    let labels:Vec<Label>=serde_json::from_str(r#"[{"report_id":"a","label":"same"},{"report_id":"b","label":"different"},{"report_id":"c","label":"mixed","ratio":0.25}]"#).unwrap();
    m.observe(&labels[0], VerdictLevel::Inconclusive, None).unwrap();
    m.observe(&labels[0], VerdictLevel::QuantizedOrModified, None)
        .unwrap();
    m.observe(&labels[1], VerdictLevel::Authentic, None).unwrap();
    m.observe(&labels[2], VerdictLevel::Authentic, None).unwrap();
    m.observe(&labels[2], VerdictLevel::Authentic, Some(0.5)).unwrap();
    assert_eq!(
        (
            m.false_alerts,
            m.same,
            m.misses,
            m.different,
            m.unresolved,
            m.missing_modes,
            m.mixed
        ),
        (1, 1, 1, 1, 1, 1, 1)
    );
    assert_eq!(rate(m.absolute_error, m.mixed), "25.00%");
    assert_eq!(rate(0.0, 0), "无样本");
    assert!(m
        .observe(
            &Label::Mixed {
                report_id: "c".into(),
                ratio: 1.0
            },
            VerdictLevel::Authentic,
            None
        )
        .is_err());
}
