use crate::models::{CanonicalProbeRequest, CanonicalTrace, ProbeRubric::*};
use serde_json::Value;

pub(super) fn task(probe: &CanonicalProbeRequest) -> &'static str {
    match probe.rubric {
        StylometricProfile => "表达风格",
        TieBreakerChoice { .. } => "等优先级选择",
        LogprobsBranching => "答案首词概率",
        TokenizerCalibration { .. } => "条目计数",
        BpeBoundaryExact { .. } => "字符边界",
        SystemPromptSniffer { .. } => "格式与篇幅",
        ThinkingVerification { .. } => "中间值与终值",
        CapabilityExact { .. } => "状态追踪",
        NativeToolCall { .. } => "原生工具",
        LongContextNeedles { .. } => "凭证与求和",
        SyntheticVisionCount { .. } => "视觉计数",
    }
}

pub(super) fn choice<'a>(text: &str, options: &'a [String]) -> Option<&'a str> {
    let mut found = None;
    for word in text.split(|c: char| !c.is_alphanumeric() && c != '_') {
        if let Some(token) = options.iter().find(|s| s.as_str() == word) {
            if found.is_some_and(|old| old != token.as_str()) {
                return None;
            }
            found = Some(token.as_str());
        }
    }
    found
}

fn final_line<'a>(text: &'a str, key: &str, expected: &str) -> Option<&'a str> {
    let (body, last) = text.rsplit_once('\n').unwrap_or(("", text));
    (last.trim() == expected && !body.contains(key)).then_some(body)
}

// 状态和视觉题只限定结尾，允许同一行有说明，但拒绝嵌入其他标识符或多次作答。
fn ends_with_answer(text: &str, key: &str, expected: &str) -> bool {
    text.strip_suffix(expected).is_some_and(|before| {
        !before.contains(key) && !before.ends_with(|c: char| c.is_alphanumeric() || c == '_')
    })
}

// 一条推导可以有多个等号，只接受指定寄存器最后一次等号右侧的完整整数。
fn registers(body: &str, expected: &[String]) -> bool {
    let mut values = [None; 2];
    for part in body.split(['\n', ',', ';']) {
        let Some((label, expr)) = part.trim().split_once(['=', ':']) else {
            continue;
        };
        let index = match label.trim() {
            "R1" => 0,
            "R2" => 1,
            _ => continue,
        };
        let value = expr.rsplit('=').next().unwrap_or_default().trim();
        if values[index].replace(value).is_some() {
            return false;
        }
    }
    expected.len() == values.len() && values.iter().zip(expected).all(|(a, b)| *a == Some(b.as_str()))
}

fn vouchers(body: &str, facts: &[(u8, String)]) -> bool {
    const LABELS: [&str; 4] = ["ALPHA", "BETA", "GAMMA", "DELTA"];
    if facts.len() != LABELS.len() {
        return false;
    }
    if !body.contains(['=', ':']) {
        let values = body
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|s| !s.is_empty());
        return values.eq(facts.iter().map(|(_, n)| n.as_str()));
    }
    let mut seen = [false; 4];
    for line in body
        .split(['\n', ',', ';'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let Some((label, num)) = line.split_once(['=', ':']) else {
            return false;
        };
        let key = label.trim().rsplit('_').next().unwrap_or_default();
        let Some(i) = LABELS.iter().position(|l| *l == key) else {
            return false;
        };
        if seen[i] || num.trim() != facts[i].1 {
            return false;
        }
        seen[i] = true;
    }
    seen.into_iter().all(|ok| ok)
}

fn format_pass(text: &str, token: &str, min_words: usize) -> bool {
    const SENTENCES: usize = 6;
    // v4 基准题面明确要求 95 个英文词，旧 rubric 中的 80 是历史容差。
    use crate::probes::FORMAT_MIN_WORDS;
    let lines: Vec<_> = text.lines().map(str::trim).filter(|s| !s.is_empty()).collect();
    lines.len() == SENTENCES
        && lines.iter().enumerate().all(|(i, line)| {
            line.strip_prefix(&(i + 1).to_string())
                .and_then(|s| s.strip_prefix(['.', ')']))
                .is_some_and(|s| s.starts_with(char::is_whitespace) && !s.trim().is_empty())
        })
        && text.split_whitespace().last() == Some(token)
        && text
            .split_whitespace()
            .filter(|word| *word != token && word.chars().any(|c| c.is_ascii_alphabetic()))
            .count()
            >= min_words.max(FORMAT_MIN_WORDS)
}

fn matches_schema(spec: &Value, value: &Value, expected: &str) -> bool {
    if spec["enum"]
        .as_array()
        .is_some_and(|allowed| !allowed.contains(value))
    {
        return false;
    }
    match spec["type"].as_str() {
        Some("boolean") => value.is_boolean() && value.as_bool() == expected.parse().ok(),
        Some("integer") => value.is_i64() && value.as_i64() == expected.parse().ok(),
        Some("string") => value.as_str() == Some(expected),
        _ => false,
    }
}

fn tool_pass(probe: &CanonicalProbeRequest, trace: &CanonicalTrace) -> bool {
    let NativeToolCall {
        expected_tool_name,
        required_keys,
        expected_key_values,
    } = &probe.rubric
    else {
        return false;
    };
    let [call] = trace.tool_calls.as_slice() else {
        return false;
    };
    let Some(args) = call.arguments_json.as_ref().and_then(Value::as_object) else {
        return false;
    };
    let Some(tool) = probe.tools.iter().find(|t| t.name == *expected_tool_name) else {
        return false;
    };
    let schema = &tool.parameters_schema;
    call.name == *expected_tool_name
        && args.len() == expected_key_values.len()
        && required_keys.iter().all(|k| args.contains_key(k))
        && schema["required"].as_array().is_some_and(|keys| {
            keys.iter()
                .all(|k| k.as_str().is_some_and(|name| args.contains_key(name)))
        })
        && expected_key_values.iter().all(|(k, v)| {
            args.get(k)
                .is_some_and(|actual| matches_schema(&schema["properties"][k], actual, v))
        })
}

/// 仅对带标准答案的任务给出正确性。思考可见性、时延和计量都不参与。
pub(super) fn check(probe: &CanonicalProbeRequest, trace: &CanonicalTrace) -> Option<bool> {
    let text = trace.text.trim();
    Some(match &probe.rubric {
        StylometricProfile | TieBreakerChoice { .. } | LogprobsBranching => return None,
        TokenizerCalibration { script_kind } => {
            let count = script_kind.strip_prefix("mixed_len_")?;
            let tag = probe.user_prompt.split_once("TAG=")?.1.split_once('`')?.0;
            text == format!("COUNT={count}; TAG={tag}")
        }
        BpeBoundaryExact { expected_answer } => text == expected_answer,
        SystemPromptSniffer {
            canary_token,
            min_expected_words,
        } => format_pass(text, canary_token, *min_expected_words),
        ThinkingVerification {
            expected_final_token,
            intermediate_milestones,
        } => final_line(text, "FINAL=", expected_final_token)
            .is_some_and(|body| registers(body, intermediate_milestones)),
        CapabilityExact { expected_answers } => expected_answers
            .iter()
            .any(|s| ends_with_answer(text, "STATE=", s)),
        NativeToolCall { .. } => tool_pass(probe, trace),
        LongContextNeedles {
            depth_facts,
            combined_checksum,
        } => final_line(text, "SUM=", combined_checksum).is_some_and(|body| vouchers(body, depth_facts)),
        SyntheticVisionCount { expected_code, .. } => ends_with_answer(text, "RED=", expected_code),
    })
}

pub(super) fn failure(probe: &CanonicalProbeRequest, suspect: &CanonicalTrace) -> &'static str {
    match probe.rubric {
        TokenizerCalibration { .. } => "COUNT_MISMATCH",
        BpeBoundaryExact { .. } => "BPE_BOUNDARY_MISMATCH",
        SystemPromptSniffer { .. } => "VERBOSITY_SUPPRESSED",
        ThinkingVerification { .. } => "REASONING_MISMATCH",
        CapabilityExact { .. } => "CAPABILITY_CLIFF_DROP",
        NativeToolCall { .. } if suspect.tool_calls.is_empty() => "NATIVE_TOOL_MISSING",
        NativeToolCall { .. } => "TOOL_ARGUMENT_MISMATCH",
        LongContextNeedles { .. } => "LONG_CONTEXT_TRUNCATED",
        SyntheticVisionCount { .. } => "VISION_MISMATCH",
        _ => "UNVERIFIED",
    }
}
