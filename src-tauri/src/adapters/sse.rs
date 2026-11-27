use serde_json::Value;
use super::AdapterCallError;

const MAX_EVENT_BYTES: usize = 4 * 1024 * 1024;
const MAX_STREAM_BYTES: usize = 16 * 1024 * 1024;

fn invalid(message: &str) -> AdapterCallError {
    AdapterCallError { status: None, retryable: false, message: message.into(), diagnostics: Default::default() }
}

/// 先按字节拼接完整行，再解码 UTF-8，避免网络分块截断多字节字符。
#[derive(Default)]
pub struct SseDecoder {
    pending: Vec<u8>,
    data: String,
    total_bytes: usize,
    ready: Vec<Value>,
    pub done: bool,
}

impl SseDecoder {
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<Value>, AdapterCallError> {
        self.total_bytes += bytes.len();
        if self.total_bytes > MAX_STREAM_BYTES { return Err(invalid("流响应超过大小上限")); }
        self.pending.extend_from_slice(bytes);
        while let Some(end) = self.pending.iter().position(|&b| b == b'\n') {
            let raw: Vec<_> = self.pending.drain(..=end).collect();
            let line = std::str::from_utf8(&raw).map_err(|_| invalid("流响应包含非法 UTF-8"))?
                .trim_end_matches(['\r', '\n']);
            if line.is_empty() {
                if let Some(event) = self.dispatch()? { self.ready.push(event); }
            } else if let Some(value) = line.strip_prefix("data:") {
                if !self.data.is_empty() { self.data.push('\n'); }
                self.data.push_str(value.strip_prefix(' ').unwrap_or(value));
            }
            if self.data.len() > MAX_EVENT_BYTES { return Err(invalid("SSE 事件超过大小上限")); }
        }
        if self.pending.len() > MAX_EVENT_BYTES { return Err(invalid("SSE 行超过大小上限")); }
        Ok(self.take_ready())
    }

    pub fn take_ready(&mut self) -> Vec<Value> { std::mem::take(&mut self.ready) }

    fn dispatch(&mut self) -> Result<Option<Value>, AdapterCallError> {
        let data = std::mem::take(&mut self.data);
        if data.is_empty() { return Ok(None); }
        if self.done { return Err(invalid("流结束标记之后出现额外数据")); }
        if data.trim() == "[DONE]" { self.done = true; return Ok(None); }
        let value: Value = serde_json::from_str(&data).map_err(|_| invalid("SSE 事件不是合法 JSON"))?;
        Ok(Some(value))
    }

    pub fn finish(&self) -> Result<(), AdapterCallError> {
        if !self.pending.is_empty() || !self.data.is_empty() {
            return Err(invalid("SSE 响应在事件完成前中断"));
        }
        Ok(())
    }
}
