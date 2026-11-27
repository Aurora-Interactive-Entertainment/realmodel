use serde_json::Value;
use super::AdapterCallError;

const MAX_EVENT_BYTES: usize = 4 * 1024 * 1024;
const MAX_STREAM_BYTES: usize = 16 * 1024 * 1024;

fn invalid(message: &str) -> AdapterCallError {
    AdapterCallError { status: None, retryable: false, message: message.into() }
}

/// 先按字节拼接完整行，再解码 UTF-8，避免网络分块截断多字节字符。
#[derive(Default)]
pub struct SseDecoder {
    pending: Vec<u8>,
    data: String,
    total_bytes: usize,
    pub done: bool,
}

impl SseDecoder {
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<Value>, AdapterCallError> {
        self.total_bytes += bytes.len();
        if self.total_bytes > MAX_STREAM_BYTES { return Err(invalid("流响应超过大小上限")); }
        self.pending.extend_from_slice(bytes);
        let mut events = Vec::new();
        while let Some(end) = self.pending.iter().position(|&b| b == b'\n') {
            let raw: Vec<_> = self.pending.drain(..=end).collect();
            let line = std::str::from_utf8(&raw).map_err(|_| invalid("流响应包含非法 UTF-8"))?
                .trim_end_matches(['\r', '\n']);
            if line.is_empty() {
                if let Some(event) = self.dispatch()? { events.push(event); }
            } else if let Some(value) = line.strip_prefix("data:") {
                if !self.data.is_empty() { self.data.push('\n'); }
                self.data.push_str(value.strip_prefix(' ').unwrap_or(value));
            }
            if self.data.len() > MAX_EVENT_BYTES { return Err(invalid("SSE 事件超过大小上限")); }
        }
        if self.pending.len() > MAX_EVENT_BYTES { return Err(invalid("SSE 行超过大小上限")); }
        Ok(events)
    }

    fn dispatch(&mut self) -> Result<Option<Value>, AdapterCallError> {
        let data = std::mem::take(&mut self.data);
        if data.is_empty() { return Ok(None); }
        if self.done { return Err(invalid("流结束标记之后出现额外数据")); }
        if data.trim() == "[DONE]" { self.done = true; return Ok(None); }
        let value: Value = serde_json::from_str(&data).map_err(|_| invalid("SSE 事件不是合法 JSON"))?;
        let kind = value.get("type").and_then(Value::as_str).unwrap_or_default();
        if value.get("error").is_some_and(|e| !e.is_null())
            || matches!(kind, "error" | "response.failed" | "response.incomplete") {
            // 上游错误正文可能回显密钥，不能进入日志、基准或导出报告。
            return Err(invalid("上游流报告失败或生成未完成，请检查接口配置与输出预算"));
        }
        Ok(Some(value))
    }

    pub fn finish(&self) -> Result<(), AdapterCallError> {
        if !self.pending.is_empty() || !self.data.is_empty() {
            return Err(invalid("SSE 响应在事件完成前中断"));
        }
        Ok(())
    }
}
