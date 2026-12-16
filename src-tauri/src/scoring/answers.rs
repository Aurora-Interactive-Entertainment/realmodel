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

// 只清理展示用标记，保留负号和数字边界。题面明确约束的 BPE 等答案不经过这里。
fn content(line: &str) -> &str {
    let line = line.trim();
    for marker in ["- ", "* ", "• ", "+ "] {
        if let Some(rest) = line.strip_prefix(marker) {
            return rest.trim();
        }
    }
    let digits = line.trim_start_matches(|c: char| c.is_ascii_digit());
    if digits.len() < line.len() {
        if let Some(rest) = digits.strip_prefix(". ").or_else(|| digits.strip_prefix(") ")) {
            return rest.trim();
        }
    }
    line
}

fn suffix<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let (before, _) = text.split_once(key)?;
    let value = &text[before.len()..];
    (!before.ends_with(|c: char| c.is_alphanumeric() || c == '_') && !value[key.len()..].contains(key))
        .then_some(value)
}

fn integer(token: &str) -> Option<i64> {
    let n = token.parse::<i64>().ok()?;
    (n.to_string() == token).then_some(n)
}

// 接受分步算式的最后一个整数，拒绝把另一个变量的赋值或矛盾的数字链当成结果。
fn expression(rhs: &str) -> Option<i64> {
    let mut chain = rhs.rsplit('=');
    let value = integer(chain.next()?.trim())?;
    for part in chain {
        let part = part.trim();
        if part.parse::<i64>().is_ok_and(|n| n != value)
            || !(part.contains(['+', '-', '*', '×', '%']) || part.contains("mod"))
        {
            return None;
        }
        if part
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .any(|word| {
                !word.is_empty()
                    && !matches!(word, "R1" | "R2" | "A" | "B" | "C" | "mod")
                    && !word.bytes().all(|b| b.is_ascii_digit())
            })
        {
            return None;
        }
    }
    Some(value)
}

fn registers(text: &str) -> Option<[i64; 3]> {
    let (body, last) = text.rsplit_once('\n')?;
    let result = integer(last.trim().trim_matches(['`', '*']).strip_prefix("FINAL=")?)?;
    if body.contains("FINAL=") {
        return None;
    }
    let body = body.replace("**", " ").replace('`', " ").replace('−', "-");
    let mut values = [None; 3];
    for line in body.split(['\n', ',', ';']).map(content) {
        let mut assignments = line
            .match_indices('R')
            .filter_map(|(start, _)| {
                if start > 0 && !line[..start].ends_with(char::is_whitespace) {
                    return None;
                }
                let name = line[start..].get(..2)?;
                let i = match name {
                    "R1" => 0,
                    "R2" => 1,
                    "R3" => 2,
                    _ => return None,
                };
                let rhs = line[start + 2..].trim_start().strip_prefix(['=', ':'])?;
                Some((start, i, line.len() - rhs.len()))
            })
            .peekable();
        while let Some((_, i, start)) = assignments.next() {
            let end = assignments.peek().map_or(line.len(), |next| next.0);
            let n = expression(&line[start..end])?;
            if values[i].replace(n).is_some() {
                return None;
            }
        }
    }
    // R3 可省略；若单独报告，必须与末行终值一致。
    if values[2].is_some_and(|n| n != result) {
        return None;
    }
    Some([values[0]?, values[1]?, result])
}

fn vouchers(text: &str, prompt: &str) -> Option<[i64; 5]> {
    const LABELS: [&str; 4] = ["ALPHA", "BETA", "GAMMA", "DELTA"];
    let text = text.replace("**", " ").replace('`', " ");
    let (body, sum) = text.split_once("SUM=")?;
    if !body.ends_with(|c: char| c.is_whitespace() || matches!(c, ',' | ';')) {
        return None;
    }
    let mut out = [0; 5];
    out[4] = integer(sum.trim())?;
    let parts = body
        .split(['\n', ',', ';'])
        .map(content)
        .filter(|p| !p.is_empty());
    if body.contains(['=', ':']) {
        let mut seen = [false; 4];
        let fields = parts.collect::<Vec<_>>().join(" ").replace(['=', ':'], " = ");
        let mut tokens = fields.split_whitespace();
        while let Some(key) = tokens.next() {
            if tokens.next()? != "=" {
                return None;
            }
            let value = tokens.next()?;
            let short = key.rsplit('_').next()?;
            if key != short && (!key.starts_with("SPECIAL_VOUCHER_") || !prompt.contains(&format!("`{key}`")))
            {
                return None;
            }
            let i = LABELS.iter().position(|v| *v == short)?;
            if std::mem::replace(&mut seen[i], true) {
                return None;
            }
            out[i] = integer(value)?;
        }
        if seen.contains(&false) {
            return None;
        }
    } else {
        let mut values = parts.flat_map(str::split_whitespace);
        for n in &mut out[..4] {
            *n = integer(values.next()?)?;
        }
        if values.next().is_some() {
            return None;
        }
    }
    Some(out)
}

pub(super) fn format_pass(text: &str, token: &str, min_words: usize) -> bool {
    const SENTENCES: usize = 6;
    // v4 基准题面明确要求 95 个英文词，旧 rubric 中的 80 是历史容差。
    use crate::probes::FORMAT_MIN_WORDS;
    let lines: Vec<_> = text.lines().map(str::trim).filter(|s| !s.is_empty()).collect();
    let Some(body) = text
        .strip_suffix(token)
        .filter(|s| s.ends_with(char::is_whitespace))
    else {
        return false;
    };
    let words = body
        .split_whitespace()
        .map(|s| s.trim_matches(|c: char| !c.is_ascii_alphabetic()))
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);
    // 仅核验可观察的格式与篇幅，排除单词重复填充，不声称验证了语义。
    let count = words.clone().count();
    let distinct = words.collect::<std::collections::HashSet<_>>().len();
    lines.len() == SENTENCES
        && count >= min_words.max(FORMAT_MIN_WORDS)
        && distinct >= SENTENCES
        && lines.iter().enumerate().all(|(i, line)| {
            line.strip_prefix(&(i + 1).to_string())
                .and_then(|s| s.strip_prefix(['.', ')']))
                .is_some_and(|s| {
                    s.starts_with(char::is_whitespace)
                        && s.trim_end_matches(token).chars().any(|c| c.is_ascii_alphabetic())
                })
        })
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

// 正确性对照题目标准，行为只比较两端实际结果。无法解析时，只允许相同原始输出相互匹配。
#[derive(PartialEq)]
enum Answer<'a> {
    Raw(&'a str),
    Registers([i64; 3]),
    Ledger([i64; 5]),
    Literal(&'a str),
    Tools(Vec<(&'a str, Option<&'a Value>, &'a str)>),
}

fn observe<'a>(probe: &CanonicalProbeRequest, t: &'a CanonicalTrace) -> (Answer<'a>, bool) {
    let text = t.text.trim();
    let invalid = (Answer::Raw(text), false);
    match &probe.rubric {
        TokenizerCalibration { script_kind } => {
            let count = script_kind.strip_prefix("mixed_len_");
            let tag = probe
                .user_prompt
                .split_once("TAG=")
                .and_then(|(_, s)| s.split_once('`'))
                .map(|(s, _)| s);
            (
                Answer::Literal(text),
                count
                    .zip(tag)
                    .is_some_and(|(count, tag)| text == format!("COUNT={count}; TAG={tag}")),
            )
        }
        BpeBoundaryExact { expected_answer } => (Answer::Literal(text), text == expected_answer),
        ThinkingVerification {
            expected_final_token,
            intermediate_milestones,
        } => {
            let Some(v) = registers(text) else { return invalid };
            let correct = intermediate_milestones.len() == 2
                && intermediate_milestones
                    .iter()
                    .zip(v)
                    .all(|(n, actual)| n.parse() == Ok(actual))
                && *expected_final_token == format!("FINAL={}", v[2]);
            (Answer::Registers(v), correct)
        }
        CapabilityExact { expected_answers } => suffix(text, "STATE=")
            .map(|s| (Answer::Literal(s), expected_answers.iter().any(|a| a == s)))
            .unwrap_or(invalid),
        NativeToolCall { .. } => {
            let tools = t
                .tool_calls
                .iter()
                .map(|c| {
                    (
                        c.name.as_str(),
                        c.arguments_json.as_ref(),
                        if c.arguments_json.is_some() {
                            ""
                        } else {
                            c.arguments_raw.as_str()
                        },
                    )
                })
                .collect();
            let answer = if t.tool_calls.is_empty() {
                Answer::Raw(text)
            } else {
                Answer::Tools(tools)
            };
            (answer, tool_pass(probe, t))
        }
        LongContextNeedles {
            depth_facts,
            combined_checksum,
        } => {
            let Some(v) = vouchers(text, &probe.user_prompt) else {
                return invalid;
            };
            let correct = depth_facts.len() == 4
                && depth_facts
                    .iter()
                    .zip(v)
                    .all(|((_, n), actual)| n.parse() == Ok(actual))
                && *combined_checksum == format!("SUM={}", v[4]);
            (Answer::Ledger(v), correct)
        }
        SyntheticVisionCount { expected_code, .. } => suffix(text, "RED=")
            .map(|s| (Answer::Literal(s), expected_code == s))
            .unwrap_or(invalid),
        _ => unreachable!("该题型没有标准答案"),
    }
}

pub(super) fn compare(
    probe: &CanonicalProbeRequest,
    official: &CanonicalTrace,
    suspect: &CanonicalTrace,
) -> (bool, bool, bool) {
    let (a, ok_a) = observe(probe, official);
    let (b, ok_b) = observe(probe, suspect);
    (a == b, ok_a, ok_b)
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
