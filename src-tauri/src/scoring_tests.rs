use crate::{
    evidence_tests::{deep_fixture, report},
    models::*,
    scoring::{compare_trace_pair, compute_self_baselines, gmm},
};

fn recalibrate(s: &mut OfficialBaselineSummary, records: &mut [BaselineProbeRecord]) {
    for r in records.iter_mut() {
        r.self_similarity = r
            .official_secondary
            .as_ref()
            .map(|other| compare_trace_pair(&r.probe, &r.official_primary, other).raw_similarity);
    }
    s.self_baselines = compute_self_baselines(records);
}

#[test]
fn register_layout_cannot_change_verdict_or_bind_numbers_to_another_register() {
    let (s, records, mut traces) = deep_fixture();
    let before = report(&s, &records, &traces);
    for (r, t) in records.iter().zip(&mut traces) {
        let ProbeRubric::ThinkingVerification {
            expected_final_token: f,
            intermediate_milestones: v,
        } = &r.probe.rubric
        else {
            continue;
        };
        let (a, b) = (&v[0], &v[1]);
        for body in [
            format!("R1 = {a} R2 = {b}"),
            format!("R1 = {a}. R2 = {b}."),
            format!("R1 = {a}，R2 = {b}。"),
            format!("**R1** = **{a}**\n**R2** = {b}"),
            format!("1. R1 = A * B + C = {a}\n2. R2 = (R1 * 3) mod 97 = {b}"),
            format!("* `R1 = {a}`\n* `R2 = {b}`"),
            format!("- R1 = {a}\n- R2 = {b}"),
        ] {
            t.text = format!("{body}\n{f}");
            let pair = compare_trace_pair(&r.probe, &r.official_primary, t);
            assert_eq!(
                (pair.raw_similarity, pair.suspect_correct),
                (1.0, Some(true)),
                "{body}"
            );
        }
        for text in [
            format!("R1 = 0 R2 = {a}\nR2 = {b}\n{f}"),
            format!("R1 = 0 OTHER = {a}\nR2 = {b}\n{f}"),
            format!("R1 = 0 A = {a}\nR2 = {b}\n{f}"),
            format!("R1 = {a}\nR2 = {b}\nR3 = -99999\n{f}"),
            format!("R1 = 0 = {a}\nR2 = {b}\n{f}"),
            format!("R1 = 0\nR1 = {a}\nR2 = {b}\n{f}"),
            format!("R1 = {a}0\nR2 = {b}\n{f}"),
            format!("R1 = {a}.9\nR2 = {b}\n{f}"),
            format!("R1 = {a}\nR2 = {b}\n{f}."),
            format!("R1 = {a}\nR2 = {b}\n{f}0"),
            format!("R1 = {a}\nR2 = {b}\n{f}\n{f}"),
            format!("R1 = {a}\nR2 = {b} {f}"),
        ] {
            let mut bad = t.clone();
            bad.text = text;
            let pair = compare_trace_pair(&r.probe, &r.official_primary, &bad);
            assert_eq!(
                (pair.raw_similarity, pair.suspect_correct),
                (0.0, Some(false)),
                "{}",
                bad.text
            );
        }
    }
    let after = report(&s, &records, &traces);
    assert_eq!(after.dimension_scores[3].tasks[0].suspect_correct, Some(14));
    assert_eq!(
        (before.verdict, before.calibrated_similarity),
        (after.verdict, after.calibrated_similarity)
    );
}

#[test]
fn ledger_lists_preserve_values_labels_and_checksum_boundaries() {
    let (s, records, mut traces) = deep_fixture();
    for (r, t) in records.iter().zip(&mut traces) {
        let ProbeRubric::LongContextNeedles {
            depth_facts,
            combined_checksum: sum,
        } = &r.probe.rubric
        else {
            continue;
        };
        let v: Vec<_> = depth_facts.iter().map(|(_, n)| n.as_str()).collect();
        for text in [
            format!("- {}\n{sum}", v.join("\n- ")),
            format!("{}, {sum}", v.join(", ")),
            format!("{}; {sum}", v.join(", ")),
            format!("{} {sum}", v.join(" ")),
            format!("ALPHA={} BETA={} GAMMA={} DELTA={} {sum}", v[0], v[1], v[2], v[3]),
            format!("1. {}\n2. {}\n3. {}\n4. {}\n{sum}", v[0], v[1], v[2], v[3]),
            format!(
                "- **ALPHA** = {}\n- BETA = {}\n- GAMMA = {}\n- DELTA = {}\n{sum}",
                v[0], v[1], v[2], v[3]
            ),
        ] {
            t.text = text;
            let pair = compare_trace_pair(&r.probe, &r.official_primary, t);
            assert_eq!(
                (pair.raw_similarity, pair.suspect_correct),
                (1.0, Some(true)),
                "{}",
                t.text
            );
        }
        for bad in [
            t.text.replace("BETA", "ALPHA"),
            format!("{}\n{sum}0", v.join(" ")),
            format!("{}\n{sum}\n{sum}", v.join(" ")),
            format!("{} 123\n{sum}", v.join(" ")),
            format!("999. {}\n{sum}", v.join(" ")),
            format!("{}\n{sum}", v[1..].join(" ")),
            format!("0{}\n{sum}", v.join(" ")),
        ] {
            let mut response = t.clone();
            response.text = bad;
            assert_eq!(
                compare_trace_pair(&r.probe, &r.official_primary, &response).suspect_correct,
                Some(false)
            );
        }
    }
    let r = report(&s, &records, &traces);
    assert_eq!(r.dimension_scores[5].tasks[0].suspect_correct, Some(8));
}

#[test]
fn identical_wrong_outputs_agree_and_different_wrong_outputs_do_not() {
    let (mut s, mut records, _) = deep_fixture();
    for r in records.iter_mut().filter(|r| {
        matches!(
            r.probe.dimension,
            ProbeDimension::ThinkingChain | ProbeDimension::CapabilityTool
        )
    }) {
        r.official_primary.text = "UNKNOWN".into();
        r.official_primary.tool_calls.clear();
        if r.probe.is_self_cal_anchor {
            r.official_secondary = Some(r.official_primary.clone());
        }
        let mut different = r.official_primary.clone();
        different.text = "NOT THE SAME".into();
        let pair = compare_trace_pair(&r.probe, &r.official_primary, &different);
        assert_eq!(
            (pair.raw_similarity, pair.official_correct, pair.suspect_correct),
            (0.0, Some(false), Some(false))
        );
    }
    recalibrate(&mut s, &mut records);
    let t: Vec<_> = records.iter().map(|r| r.official_primary.clone()).collect();
    let r = report(&s, &records, &t);
    assert_eq!(r.verdict, VerdictLevel::Authentic);
    assert!((r.calibrated_similarity - 100.0).abs() < 1e-8);
    for task in r.dimension_scores[3..5].iter().flat_map(|d| &d.tasks) {
        assert_eq!(
            (task.similarity, task.official_correct, task.suspect_correct),
            (Some(100.0), Some(0), Some(0))
        );
    }
}

#[test]
fn capability_delta_is_signed_and_independent_of_agreement() {
    for official_wrong in [true, false] {
        let (mut s, mut records, mut traces) = deep_fixture();
        for (r, t) in records
            .iter_mut()
            .zip(&mut traces)
            .filter(|(r, _)| r.probe.dimension == ProbeDimension::ThinkingChain)
        {
            if official_wrong {
                r.official_primary.text.push('0');
                if let Some(secondary) = r.official_secondary.as_mut() {
                    secondary.text.push('0');
                }
            } else {
                t.text.push('0');
            }
        }
        recalibrate(&mut s, &mut records);
        let r = report(&s, &records, &traces);
        let task = &r.dimension_scores[3].tasks[0];
        assert_eq!(task.similarity, Some(0.0));
        let delta = if official_wrong { 100.0 } else { -100.0 };
        assert_eq!(task.capability_delta_pp, Some(delta));
        let summary = r.performance.as_ref().unwrap();
        assert_eq!(summary.evaluated, 57);
        assert_eq!(
            summary.suspect_correct as i32 - summary.official_correct as i32,
            if official_wrong { 14 } else { -14 }
        );
        assert!((summary.capability_delta_pp - 14.0 * delta / 57.0).abs() < 1e-8);
        for output in [
            crate::export::render_markdown_report(&r),
            crate::export::render_standalone_html_report(&r),
        ] {
            assert!(output.contains(&format!("{delta:+.1} 个百分点")));
            assert!(!output.contains("共同通过计分"));
        }
    }
}

#[test]
fn numbered_sentences_are_independent_of_line_wrapping() {
    let (_, records, _) = deep_fixture();
    let r = records
        .iter()
        .find(|r| matches!(r.probe.rubric, ProbeRubric::SystemPromptSniffer { .. }))
        .unwrap();
    let original = &r.official_primary;
    let compare = |text: String| {
        let mut t = original.clone();
        t.text = text;
        compare_trace_pair(&r.probe, original, &t).raw_similarity
    };
    let inline = original.text.replace('\n', " ");
    assert_eq!(compare(inline.clone()), 1.0);
    assert_eq!(compare(original.text.replace(" the ", "\n the ")), 1.0);
    assert_eq!(compare(inline.replace("4. ", "2. ")), 0.0);
    assert_eq!(compare(inline.replace("4. ", "")), 0.0);
    assert_eq!(compare(inline.replace("4. ", "4. extra 4. ")), 0.0);
    assert_eq!(compare(inline.replace("1. ", "1. 2. ")), 0.0);
    assert_eq!(compare(inline.replace("6. ", "6. extra 7. ")), 0.0);
}

#[test]
fn format_probe_rejects_filler_without_reporting_semantic_accuracy() {
    let (s, records, mut traces) = deep_fixture();
    for (r, t) in records.iter().zip(&mut traces) {
        let ProbeRubric::SystemPromptSniffer { canary_token, .. } = &r.probe.rubric else {
            continue;
        };
        for word in ["x ", "word "] {
            t.text = (1..=6)
                .map(|i| format!("{i}. {}", word.repeat(16)))
                .collect::<Vec<_>>()
                .join("\n")
                + canary_token;
            let d = compare_trace_pair(&r.probe, &r.official_primary, t);
            assert_eq!(
                (d.raw_similarity, d.official_correct, d.suspect_correct),
                (0.0, None, None)
            );
            assert!(d.anomaly_tags.iter().any(|tag| tag == "VERBOSITY_SUPPRESSED"));
        }
    }
    let r = report(&s, &records, &traces);
    let task = &r.dimension_scores[2].tasks[2];
    assert_eq!(
        (task.scored, task.official_correct, task.suspect_correct),
        (5, None, None)
    );
    assert_eq!(task.format_passed, Some([5, 0]));
    assert_eq!(task.capability_delta_pp, None);
    assert_eq!(r.performance.as_ref().unwrap().evaluated, 57);
    for text in [
        crate::export::render_markdown_report(&r),
        crate::export::render_standalone_html_report(&r),
    ] {
        assert!(text.contains("格式达标，官方 5/5，待测 0/5，未核验语义"));
    }
}

#[test]
fn official_repeat_failure_blocks_only_the_affected_task_and_total() {
    let (mut s, mut records, traces) = deep_fixture();
    for r in records
        .iter_mut()
        .filter(|r| r.probe.dimension == ProbeDimension::ThinkingChain)
    {
        if let Some(t) = &mut r.official_secondary {
            t.text.push('0');
        }
    }
    recalibrate(&mut s, &mut records);
    let r = report(&s, &records, &traces);
    assert_eq!(r.verdict, VerdictLevel::Inconclusive);
    assert!(!r.dimension_scores[3].active);
    assert_eq!(r.evidence_summary.missing_calibration, 14);
    assert!(gmm::repeat_indices(&r).is_empty());
}

#[test]
fn partial_vision_or_tool_coverage_cannot_hide_inside_the_dimension() {
    for tool in [false, true] {
        let (s, records, mut traces) = deep_fixture();
        for (_, t) in records
            .iter()
            .zip(&mut traces)
            .filter(|(r, _)| {
                if tool {
                    !r.probe.tools.is_empty()
                } else {
                    r.probe.image_png_base64.is_some()
                }
            })
            .take(if tool { 3 } else { 2 })
        {
            t.error = Some("超时".into());
        }
        let r = report(&s, &records, &traces);
        assert_eq!(r.verdict, VerdictLevel::Inconclusive);
        assert!(r.evidence_summary.scored >= 97);
        assert!(gmm::repeat_indices(&r).is_empty());
    }
}

#[test]
fn replacing_errors_with_timeouts_cannot_promote_the_verdict() {
    let (s, records, mut traces) = deep_fixture();
    let mut arithmetic = Vec::new();
    let mut states = 0;
    let mut tools = 0;
    let mut counts = 0;
    for (i, (r, t)) in records.iter().zip(&mut traces).enumerate() {
        match r.probe.rubric {
            ProbeRubric::ThinkingVerification { .. } if arithmetic.len() < 3 => {
                arithmetic.push(i);
                t.text.push('0');
            }
            ProbeRubric::CapabilityExact { .. } if states < 2 => {
                states += 1;
                t.text.push('0');
            }
            ProbeRubric::NativeToolCall { .. } if tools < 2 => {
                tools += 1;
                t.tool_calls.clear();
                t.text = "未调用".into();
            }
            ProbeRubric::TokenizerCalibration { .. } if counts == 0 => {
                counts += 1;
                t.text.push('0');
            }
            _ => {}
        }
    }
    let initial = report(&s, &records, &traces);
    assert_eq!(initial.verdict, VerdictLevel::QuantizedOrModified);
    for (i, index) in arithmetic.iter().enumerate() {
        traces[*index].error = Some("超时".into());
        let current = report(&s, &records, &traces);
        assert_eq!(current.evidence_summary.scored, 99 - i);
        assert_eq!(current.verdict, VerdictLevel::Inconclusive);
        assert_eq!(current.performance.as_ref().unwrap().evaluated, 56 - i);
        assert!(crate::evidence::comparison_key(&current).is_none());
        assert!(gmm::repeat_indices(&current).is_empty());
        if i < 2 {
            assert!(current.dimension_scores[3].active);
            assert!(current.verdict_summary.contains("缺失"));
            let range = current.observed_behavior.as_ref().unwrap();
            assert!((range.minimum - initial.calibrated_similarity).abs() < 1e-8);
            assert!(range.maximum > 92.5 && range.observed > 92.5);
            for output in [
                crate::export::render_markdown_report(&current),
                crate::export::render_standalone_html_report(&current),
            ] {
                assert!(output.contains(&format!("{:.2}% 至 {:.2}%", range.minimum, range.maximum)));
            }
        } else {
            assert!(!current.dimension_scores[3].active);
        }
    }
}

#[test]
fn task_disagreement_remains_visible_even_with_high_average_and_equal_accuracy() {
    let (mut s, mut records, mut t) = deep_fixture();
    let mut n = 0;
    for (r, t) in records
        .iter_mut()
        .zip(&mut t)
        .filter(|(r, _)| r.probe.image_png_base64.is_some())
        .take(2)
    {
        if n == 0 {
            t.text.push('0');
        } else {
            r.official_primary.text.push('0');
        }
        n += 1;
    }
    recalibrate(&mut s, &mut records);
    let r = report(&s, &records, &t);
    let vision = &r.dimension_scores[5].tasks[1];
    assert_eq!(
        (vision.similarity, vision.capability_delta_pp),
        (Some(50.0), Some(0.0))
    );
    assert!(r.calibrated_similarity > 92.5);
    assert_eq!(r.verdict, VerdictLevel::QuantizedOrModified);
    assert!(r
        .red_line_alerts
        .iter()
        .any(|alert| alert.code == "TASK_BEHAVIOR_GAP"));
}

#[test]
fn style_gate_checks_each_task_mean_including_exactly_half() {
    let (mut s, mut records, t) = deep_fixture();
    for (second, ready) in [(0.8, true), (0.799, false)] {
        for (r, value) in records
            .iter_mut()
            .filter(|r| {
                r.probe.is_self_cal_anchor && matches!(r.probe.rubric, ProbeRubric::StylometricProfile)
            })
            .zip([0.2, second])
        {
            r.self_similarity = Some(value);
        }
        s.self_baselines = compute_self_baselines(&records);
        let r = report(&s, &records, &t);
        assert_eq!(r.dimension_scores[0].active, ready);
        assert_eq!(r.evidence_summary.missing_calibration, if ready { 0 } else { 10 });
        assert_eq!(r.verdict == VerdictLevel::Authentic, ready);
        assert!(r
            .probe_items
            .iter()
            .filter(|p| p.task == "等优先级选择")
            .all(crate::evidence::is_scorable));
        for text in [
            crate::export::render_markdown_report(&r),
            crate::export::render_standalone_html_report(&r),
        ] {
            for rule in ["80%", "50%", "90%", "锚点"] {
                assert!(text.contains(rule), "{rule}");
            }
        }
    }
}

#[test]
fn a_missing_result_can_change_a_task_decision_without_crossing_the_total_line() {
    let (s, records, mut t) = deep_fixture();
    let indices: Vec<_> = records
        .iter()
        .enumerate()
        .filter_map(|(i, r)| matches!(r.probe.rubric, ProbeRubric::CapabilityExact { .. }).then_some(i))
        .collect();
    t[indices[0]].error = Some("超时".into());
    t[indices[1]].text.push('0');
    let stable = report(&s, &records, &t);
    assert_eq!(stable.verdict, VerdictLevel::Authentic);
    assert!(stable.observed_behavior.unwrap().minimum > 92.5);
    t[indices[2]].text.push('0');
    let uncertain = report(&s, &records, &t);
    assert_eq!(uncertain.verdict, VerdictLevel::Inconclusive);
    assert!(uncertain.observed_behavior.unwrap().minimum > 92.5);
    assert!(uncertain.verdict_summary.contains("分项"));
}

#[test]
fn style_and_preference_require_independent_official_repeatability() {
    let (mut s, mut records, t) = deep_fixture();
    for rec in records
        .iter_mut()
        .filter(|r| matches!(r.probe.rubric, ProbeRubric::TieBreakerChoice { .. }))
    {
        if let Some(other) = &mut rec.official_secondary {
            let ProbeRubric::TieBreakerChoice { valid_tokens } = &rec.probe.rubric else {
                unreachable!()
            };
            other.text = valid_tokens[1].clone();
        }
    }
    recalibrate(&mut s, &mut records);
    let r = report(&s, &records, &t);
    assert_eq!(r.verdict, VerdictLevel::Inconclusive);
    assert_eq!(r.dimension_scores[0].probe_count, 10);
    assert_eq!(r.evidence_summary.missing_calibration, 10);
    assert!(r
        .probe_items
        .iter()
        .filter(|p| p.task == "表达风格")
        .all(crate::evidence::is_scorable));
}

#[test]
fn each_planned_task_has_its_own_anchor_gate() {
    let (mut s, mut records, traces) = deep_fixture();
    for r in records.iter_mut().filter(|r| !r.probe.tools.is_empty()) {
        if let Some(t) = &mut r.official_secondary {
            t.tool_calls.clear();
            t.text = "未调用".into();
        }
    }
    recalibrate(&mut s, &mut records);
    let r = report(&s, &records, &traces);
    assert_eq!(r.evidence_summary.missing_calibration, 10);
    assert_eq!(r.dimension_scores[4].probe_count, 10);
    assert_eq!(r.verdict, VerdictLevel::Inconclusive);
    assert_eq!(r.performance.as_ref().unwrap().evaluated, 57);
    let tool = r.dimension_scores[4]
        .tasks
        .iter()
        .find(|task| task.name == "原生工具")
        .unwrap();
    assert_eq!(
        (tool.scored, tool.evaluated, tool.suspect_correct),
        (0, 10, Some(10))
    );
    assert!(r.probe_items.iter().filter(|p| p.task == "原生工具").all(|p| p
        .scoring_note
        .as_ref()
        .unwrap()
        .contains("重复")));
    for rec in &mut records {
        if rec.probe.dimension == ProbeDimension::LogprobsDist {
            continue;
        }
        if let Some(t) = &mut rec.official_secondary {
            t.tool_calls.clear();
            t.text = "UNKNOWN".into();
        }
    }
    recalibrate(&mut s, &mut records);
    let r = report(&s, &records, &traces);
    assert_eq!(r.verdict, VerdictLevel::Inconclusive);
    assert!(r.dimension_scores[1].active);
    assert!(r.dimension_scores[2..].iter().all(|d| !d.active));
    assert_eq!(r.performance.unwrap().evaluated, 57);
}

#[test]
fn insufficient_evidence_disables_rechecks_even_if_other_tasks_split() {
    let (s, records, mut t) = deep_fixture();
    let mut changed = 0;
    for (r, t) in records.iter().zip(&mut t) {
        if r.probe.request_logprobs {
            t.logprobs.clear();
        }
        if r.probe.dimension == ProbeDimension::ThinkingChain && changed < 10 {
            t.text.push('0');
            changed += 1;
        }
    }
    let r = report(&s, &records, &t);
    assert!(r.dilution.is_diluted_bimodal);
    assert_eq!(r.evidence_summary.scored, 82);
    assert_eq!(r.verdict, VerdictLevel::Inconclusive);
    assert!(gmm::repeat_indices(&r).is_empty());
}

#[test]
fn stored_v3_report_keeps_its_original_denominator_and_cannot_be_ranked() {
    let (s, records, t) = deep_fixture();
    let mut r = report(&s, &records, &t[..88]);
    r.scoring_revision = 3;
    let mut archive = serde_json::to_value(&r).unwrap();
    let fields = archive.as_object_mut().unwrap();
    fields.remove("performance");
    fields.remove("observed_behavior");
    let mut history: AuditReport = serde_json::from_value(archive).unwrap();
    crate::evidence::annotate_report(&mut history);
    assert_eq!(
        (history.evidence_summary.total, history.evidence_summary.not_run),
        (100, 12)
    );
    assert!(crate::evidence::comparison_key(&history).is_none());
    assert!(crate::export::render_json_report(&history)
        .unwrap()
        .contains("历史统计未按当前规则重算"));
}

#[test]
fn d2_anchor_boundary_is_inclusive_and_individual() {
    let (mut s, mut records, t) = deep_fixture();
    for score in [0.90, 0.8999] {
        for (r, value) in records
            .iter_mut()
            .filter(|r| r.probe.request_logprobs && r.probe.is_self_cal_anchor)
            .zip([1.0, 1.0, score])
        {
            r.self_similarity = Some(value);
        }
        s.self_baselines = compute_self_baselines(&records);
        let r = report(&s, &records, &t);
        assert_eq!(r.dimension_scores[1].active, score >= 0.90);
        assert_eq!(
            r.evidence_summary.missing_calibration,
            if score < 0.90 { 18 } else { 0 }
        );
    }
}

#[test]
fn subjective_preferences_never_trigger_paid_rechecks() {
    let (s, records, mut traces) = deep_fixture();
    let mut choices = 0;
    for (r, t) in records.iter().zip(&mut traces) {
        match &r.probe.rubric {
            ProbeRubric::StylometricProfile => t.text = "unrelated lexical profile".into(),
            ProbeRubric::TieBreakerChoice { valid_tokens } if choices < 2 => {
                t.text = valid_tokens[1].clone();
                choices += 1;
            }
            _ => {}
        }
    }
    for timing in [false, true] {
        if timing {
            for t in &mut traces[..20] {
                t.timing.ttft_ms = 165.0;
            }
        }
        let r = report(&s, &records, &traces);
        assert!(!r.dilution.is_diluted_bimodal);
        assert!(gmm::repeat_indices(&r).is_empty());
    }
}
