use std::{collections::VecDeque, time::Instant};
use futures_util::{stream::BoxStream, StreamExt};
use serde_json::Value;
use crate::{diagnostics::{self, FailureKind, TraceDiagnostics}, execution::ExecutionPlan, models::{CanonicalProbeRequest, CanonicalTrace,EphemeralEndpointConfig}};
use super::{is_retryable_status, sse::SseDecoder, AdapterCallError};

/// 每一次真实请求独立记录参数；不读取或保存可能包含凭据的上游错误正文。
pub fn plan(endpoint:&EphemeralEndpointConfig,probe:&CanonicalProbeRequest)->Result<ExecutionPlan,AdapterCallError> {
    probe.execution.clone().map(Ok).unwrap_or_else(||ExecutionPlan::for_probe(endpoint,probe))
        .map_err(|message|AdapterCallError {status:None,retryable:false,message,diagnostics:Default::default()})
}

pub async fn send(request:reqwest::RequestBuilder, body:&Value, plan:&ExecutionPlan) -> Result<(reqwest::Response,TraceDiagnostics),AdapterCallError> {
    let mut diagnostics=TraceDiagnostics {request:diagnostics::snapshot(body,plan.clone()),..Default::default()};
    let response=request.send().await.map_err(|error| AdapterCallError {
        status:None,retryable:error.is_timeout()||error.is_connect(),message:"网络连接或读取失败".into(),
        diagnostics:Box::new(TraceDiagnostics {failure_kind:Some(FailureKind::Network),..diagnostics.clone()}),
    })?;
    let status=response.status().as_u16();
    diagnostics.http_status=Some(status);
    if !response.status().is_success() {
        diagnostics.failure_kind=Some(if status==429 {FailureKind::RateLimited} else {FailureKind::Http});
        return Err(AdapterCallError {status:Some(status),retryable:is_retryable_status(status),
            message:format!("HTTP {status}：上游请求失败，请检查鉴权、模型及请求参数"),diagnostics:Box::new(diagnostics)});
    }
    Ok((response,diagnostics))
}

pub async fn read_json(response:reqwest::Response, diagnostics:&TraceDiagnostics) -> Result<Value,AdapterCallError> {
    response.json().await.map_err(|_| AdapterCallError {status:diagnostics.http_status,retryable:false,
        message:"解析 JSON 响应失败".into(),diagnostics:Box::new(TraceDiagnostics {failure_kind:Some(FailureKind::Protocol),..diagnostics.clone()})})
}

/// 解析错误不能抹掉同一个网络分块内已经收到的答案、思考和用量。
pub struct EventStream {
    stream: BoxStream<'static,Result<Vec<u8>,reqwest::Error>>,
    decoder:SseDecoder,
    ready:VecDeque<Value>,
    ended:bool,
    pub diagnostics:TraceDiagnostics,
}

impl EventStream {
    pub fn new(response:reqwest::Response,diagnostics:TraceDiagnostics)->Self {
        Self {stream:response.bytes_stream().map(|r|r.map(|b|b.to_vec())).boxed(),decoder:SseDecoder::default(),
            ready:VecDeque::new(),ended:false,diagnostics}
    }
    pub async fn next(&mut self)->Option<Value> {
        loop {
            if let Some(value)=self.ready.pop_front() {
                if let Some((kind,event,reason))=diagnostics::terminal_failure(&value) {
                    self.diagnostics.failure_kind=Some(kind);
                    self.diagnostics.terminal_event=Some(event);
                    self.diagnostics.termination_reason=Some(reason);
                    self.ended=true;
                    self.ready.clear();
                }
                return Some(value);
            }
            if self.ended {return None;}
            match self.stream.next().await {
                Some(Ok(bytes))=>match self.decoder.push(&bytes) {
                    Ok(values)=>self.ready.extend(values),
                    Err(_)=>{self.ready.extend(self.decoder.take_ready());self.fail(FailureKind::Protocol);}
                },
                Some(Err(_))=>self.fail(FailureKind::Network),
                None=>{
                    if self.decoder.finish().is_err() {self.fail(FailureKind::Protocol);}
                    self.ended=true;
                }
            }
        }
    }
    fn fail(&mut self,kind:FailureKind) {self.diagnostics.failure_kind=Some(kind);self.ended=true;}
    pub fn done(&self)->bool {self.decoder.done}
    pub fn complete(self,mut trace:CanonicalTrace)->CanonicalTrace {
        trace.diagnostics=self.diagnostics;
        if let Some(kind)=trace.diagnostics.failure_kind {diagnostics::set_failure(&mut trace,kind,None);}
        trace
    }
}

pub fn json_trace(mut trace:CanonicalTrace, mut diagnostics:TraceDiagnostics, value:&Value, started:Instant)->CanonicalTrace {
    if let Some((kind,event,reason))=diagnostics::terminal_failure(value) {
        diagnostics.failure_kind=Some(kind);diagnostics.terminal_event=Some(event);diagnostics.termination_reason=Some(reason);
    }
    trace.diagnostics=diagnostics;
    trace.timing.total_ms=started.elapsed().as_secs_f64()*1000.0;
    if let Some(kind)=trace.diagnostics.failure_kind {diagnostics::set_failure(&mut trace,kind,None);}
    trace
}
