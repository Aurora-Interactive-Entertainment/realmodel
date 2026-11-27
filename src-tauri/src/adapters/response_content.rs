use std::collections::BTreeMap;
use serde_json::Value;
use crate::{diagnostics::LogprobsDiagnostics,models::TokenLogprobStep};

#[derive(Clone,Copy,PartialEq,Eq,PartialOrd,Ord)]
enum Source {Delta,TextDone,PartDone,ItemDone,Response}

/// 以输出项和内容块为键；完成快照替换增量，不能按 token 文本去重。
#[derive(Default)]
pub(super) struct ResponseContent {
    blocks:BTreeMap<(u64,u64),(Source,Vec<TokenLogprobStep>,bool)>,
    text:BTreeMap<(u64,u64),(Source,String)>,
    observed:BTreeMap<String,usize>,
}

impl ResponseContent {
    pub fn consume(&mut self,event:&Value) {
        let kind=event["type"].as_str().unwrap_or_default();
        let output=event["output_index"].as_u64().unwrap_or_default();
        let content=event["content_index"].as_u64().unwrap_or_default();
        match kind {
            "response.output_text.delta"=>{
                self.text((output,content),Source::Delta,&event["delta"]);
                self.accept((output,content),Source::Delta,kind,&event["logprobs"]);
            },
            "response.output_text.done"=>{
                self.text((output,content),Source::TextDone,&event["text"]);
                self.accept((output,content),Source::TextDone,kind,&event["logprobs"]);
            },
            "response.content_part.done"=>self.part((output,content),Source::PartDone,kind,&event["part"]),
            "response.output_item.done"=>self.item(output,Source::ItemDone,kind,&event["item"]),
            "response.completed"|"response.incomplete"|"response.failed"=>{
                if let Some(items)=event.pointer("/response/output").and_then(Value::as_array) {
                    for (index,item) in items.iter().enumerate() {self.item(index as u64,Source::Response,kind,item);}
                    // 完整响应给出权威索引，排除兼容增量缺少索引时形成的重复块。
                    let keys:std::collections::BTreeSet<_>=items.iter().enumerate().filter(|(_,item)|item["type"]=="message")
                        .flat_map(|(output,item)|item["content"].as_array().into_iter().flatten().enumerate()
                            .filter(|(_,part)|part["type"]=="output_text").map(move |(content,_)|(output as u64,content as u64))).collect();
                    if !keys.is_empty() {self.blocks.retain(|key,_|keys.contains(key));self.text.retain(|key,_|keys.contains(key));}
                }
            },
            _=>{}
        }
    }
    fn item(&mut self,output:u64,source:Source,event:&str,item:&Value) {
        if item["type"]!="message" {return;}
        if let Some(parts)=item["content"].as_array() {
            for (index,part) in parts.iter().enumerate() {self.part((output,index as u64),source,event,part);}
        }
    }
    fn part(&mut self,key:(u64,u64),source:Source,event:&str,part:&Value) {
        if part["type"]=="output_text" {self.text(key,source,&part["text"]);self.accept(key,source,event,&part["logprobs"]);}
    }
    fn text(&mut self,key:(u64,u64),source:Source,value:&Value) {
        let Some(text)=value.as_str().filter(|text|!text.is_empty()) else {return;};
        if let Some((previous,body))=self.text.get_mut(&key) {
            if source==Source::Delta&&*previous==Source::Delta {body.push_str(text);}
            else if source>=*previous {*previous=source;*body=text.into();}
        } else {self.text.insert(key,(source,text.into()));}
    }
    fn accept(&mut self,key:(u64,u64),source:Source,event:&str,value:&Value) {
        if value.is_null() {return;}
        let values=value.as_array().map(Vec::as_slice).unwrap_or_default();
        *self.observed.entry(event.into()).or_default()+=values.len();
        let valid_token=|v:&Value|v["token"].is_string()&&v["logprob"].as_f64().is_some();
        let malformed=!value.is_array()||values.iter().any(|v|!valid_token(v)
            ||!v["top_logprobs"].is_null()&&v["top_logprobs"].as_array().is_none_or(|a|a.iter().any(|v|!valid_token(v))));
        let mut parsed=Vec::new();super::openai_chat::parse_openai_logprobs(values,&mut parsed);
        // 空快照不能覆盖已收集的概率；后到的低优先级事件也不能重复累计。
        if parsed.is_empty()&&!malformed {return;}
        if let Some((previous,steps,invalid))=self.blocks.get_mut(&key) {
            if source==Source::Delta && *previous==Source::Delta {steps.extend(parsed);*invalid|=malformed;}
            else if source>=*previous {*previous=source;*steps=parsed;*invalid=malformed;}
        } else {self.blocks.insert(key,(source,parsed,malformed));}
    }
    pub fn finish(self,requested:bool)->(String,Vec<TokenLogprobStep>,LogprobsDiagnostics) {
        let malformed=self.blocks.values().any(|(_,_,invalid)|*invalid);
        let steps:Vec<_>=self.blocks.into_values().flat_map(|(_,steps,_)|steps).collect();
        let diagnostics=LogprobsDiagnostics {requested,parsed_tokens:steps.len(),malformed,observed_tokens:self.observed};
        (self.text.into_values().map(|(_,text)|text).collect(),steps,diagnostics)
    }
}
