//! Shared by the server tests: a plan, canned upstream events, a proxy for the fake Tachyon.

use std::sync::Arc;
use std::time::Instant;

use futures_util::stream;
use serde_json::{json, Value};

use super::plan::Message;
use super::sessions::{Lease, Sessions};
use super::sse::collect;
use super::translate::translate;
use super::{Plan, Proxy};
use crate::attachments::AttachmentStore;
use crate::config::Config;
use crate::json::str_of;
use crate::prompt::Facts;
use crate::requests::Track;
use crate::tachyon::EventStream;
use crate::testing::{output, FakeTachyon};

pub(super) fn plan() -> Plan {
    Plan {
        request_id: "t".into(),
        client_model: "claude-opus-5-5".into(),
        model: "CLAUDE_OPUS_5_5".into(),
        effort: None,
        show_thinking: false,
        prompt: Facts::default(),
        note: json!({"userMessage": "", "attachedItems": [], "modelName": "CLAUDE_OPUS_5_5", "toolNamespaces": ["task"]}),
        input_tokens: 10,
        prompt_bytes: 1,
        started: Instant::now(),
        stop_sequences: Vec::new(),
        track: Track::detached("t"),
        lease: Lease::new(&Sessions::new(None), false, true), // a chat for this request only
        whole: None,
        digest: None,
    }
}

/// The first message of `plan()`'s turn.
pub(super) fn message() -> Message {
    let payload = json!({"userMessage": "P", "attachedItems": [], "modelName": "CLAUDE_OPUS_5_5", "toolNamespaces": ["task"]});
    Message { head: None, payload, attachments: Vec::new(), resumed: false }
}

pub(super) fn upstream(events: Vec<Value>) -> EventStream {
    Box::pin(stream::iter(events.into_iter().map(Ok)))
}

pub(super) fn outputs(chunks: &[&str]) -> EventStream {
    upstream(chunks.iter().map(|c| output(c)).collect())
}

pub(super) fn proxy_for(fake: &FakeTachyon) -> Arc<Proxy> {
    Proxy::new(fake.client(), AttachmentStore::new(None), Arc::new(Config::default()), None, None, None, None)
}

pub(super) async fn run(events: Vec<Value>, plan: Plan) -> Value {
    collect(translate(upstream(events), Arc::new(plan), None)).await.unwrap()
}

pub(super) fn kinds(message: &Value) -> Vec<&str> {
    message["content"].as_array().unwrap().iter().map(|b| str_of(&b["type"])).collect()
}

pub(super) fn web_plan() -> Plan {
    let mut p = plan();
    p.prompt.web_search = true;
    p
}
