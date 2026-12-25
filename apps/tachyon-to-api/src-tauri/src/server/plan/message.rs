//! The messages a plan sends: what is new for a kept chat, or what a new chat is sent first (the
//! whole prompt, or its head ahead as a message of its own), with the files attached; and the
//! body of the request that carries a message.

use serde_json::{json, Value};

use super::{Head, Message, Plan};
use crate::attachments::{sha256_hex, Attachment, Source, MAX_ATTACHMENTS};
use crate::catalog::supported_efforts;
use crate::config::Config;
use crate::prompt::{apply_attachments, attachment_hint, head_message, Delta, Facts, Rendered};
use crate::server::sessions::{note_payload, Lease};
use crate::server::Proxy;
use crate::tachyon::{message_body, TachyonClient, TachyonError};

/// What a request's messages are made with, as read once when the request is planned.
#[derive(Clone, Copy)]
pub(super) struct Setup<'a> {
    pub proxy: &'a Proxy,
    pub cfg: &'a Config,
    pub tachyon: &'a TachyonClient,
    pub model: &'a str,
    pub effort: Option<&'a str>,
}

/// The system prompt and tools go ahead as a message of their own from this size on: below
/// it, the cache has little to give for the extra exchange.
const HEAD_MIN_BYTES: usize = 16_000;

/// A chat keeps the tool namespaces it has had: they come before the messages in what the model
/// caches, and the files attached earlier are still read with the "file" one.
pub(in crate::server) fn keep_namespaces(payload: &mut Value, kept: Option<Value>) {
    let Some(Value::Array(mut namespaces)) = kept else { return };
    for namespace in payload["toolNamespaces"].as_array().into_iter().flatten() {
        if !namespaces.contains(namespace) {
            namespaces.push(namespace.clone());
        }
    }
    payload["toolNamespaces"] = Value::Array(namespaces);
}

/// What is new for the kept chat, with its files attached: only the files the chat does not
/// have yet are attached.
pub(super) async fn attach_new(setup: &Setup<'_>, delta: Delta, cwd: Option<&str>, lease: &Lease) -> Result<(String, Vec<Attachment>), TachyonError> {
    let mut text = delta.text;
    let mut attachments: Vec<Attachment> = Vec::new();
    if !delta.sources.is_empty() || !delta.marked.is_empty() {
        let sources: Vec<Source> = delta.marked.iter().chain(&delta.sources).cloned().collect();
        let results = setup.proxy.store.resolve(setup.tachyon, &sources, cwd).await?;
        let (marked, placed) = results.split_at(delta.marked.len());
        let (with_notices, placed) = apply_attachments(&text, placed, MAX_ATTACHMENTS);
        text = with_notices;
        for attachment in marked.iter().flatten().cloned().chain(placed) {
            if !lease.has_file(&attachment.file_id) && !attachments.iter().any(|a| a.file_id == attachment.file_id) {
                attachments.push(attachment);
            }
        }
        attachments = attachments.split_off(attachments.len().saturating_sub(MAX_ATTACHMENTS));
    }
    if !attachments.is_empty() {
        text = format!("{text}\n\n{}", attachment_hint(&attachments));
    }
    Ok((text, attachments))
}

/// What a new chat is sent first: the prompt with its files attached (see apply_attachments),
/// as one message, or its head ahead as a message of its own (`keep`: the chat is kept, see
/// [tachyon] shared_prefix).
pub(super) async fn opening(setup: &Setup<'_>, rendered: &Rendered, facts: &Facts, keep: bool) -> Result<Message, TachyonError> {
    let Setup { proxy, cfg, tachyon, model, effort } = *setup;
    let (ahead, rest) = rendered.text.split_at(rendered.head_len);
    // Only the Claude models read another chat's first message from the cache.
    let split = keep
        && cfg.tachyon.shared_prefix
        && model.starts_with("CLAUDE_")
        && rendered.head_len >= HEAD_MIN_BYTES
        && !ahead.contains("[[tachyon-attachment:");
    let (head, text) = match split {
        true => (Some(Head { key: sha256_hex(&[model.as_bytes(), b"\0", ahead.as_bytes()]), text: head_message(ahead) }), rest.trim_start()),
        false => (None, rendered.text.as_str()),
    };
    let (mut text, attachments) = match rendered.sources.is_empty() {
        true => (text.to_string(), Vec::new()),
        false => {
            let results = proxy.store.resolve(tachyon, &rendered.sources, facts.cwd.as_deref()).await?;
            apply_attachments(text, &results, MAX_ATTACHMENTS)
        }
    };
    if !attachments.is_empty() {
        text = format!("{text}\n\n{}", attachment_hint(&attachments));
    }
    let payload = payload(cfg, text, model, effort, facts.web_search, &attachments);
    Ok(Message { head, payload, attachments, resumed: false })
}

/// The kept chat cannot be used after all: the whole conversation, for a new chat. None: the
/// plan is for a new chat already, and its first message is the whole conversation.
pub(in crate::server) async fn whole_opening(proxy: &Proxy, plan: &Plan) -> Result<Option<Message>, TachyonError> {
    let Some(whole) = &plan.whole else { return Ok(None) };
    let (cfg, tachyon) = (proxy.cfg(), proxy.tachyon());
    let setup = Setup { proxy, cfg: &cfg, tachyon: &tachyon, model: &plan.model, effort: plan.effort };
    opening(&setup, whole, &plan.prompt, true).await.map(Some)
}

/// The head as the message it is sent as: like `payload`'s, at the lowest effort (its reply is
/// thrown away), and with the same tool namespaces: they come before the messages in what the
/// model caches.
pub(in crate::server) fn head_payload(head: &Head, payload: &Value, model: &str) -> Value {
    let mut message = note_payload(payload, &head.text);
    let fields = message.as_object_mut().expect("payload is an object");
    if let Some(lowest) = supported_efforts(model).first()
        && fields.contains_key("reasoningEffort")
    {
        fields.insert("reasoningEffort".into(), json!(lowest));
    }
    message
}

/// The body of POST message-requests (the message a Tachyon chat is sent).
pub(super) fn payload(
    cfg: &Config,
    text: String,
    model: &str,
    effort: Option<&str>,
    web_search: bool,
    attachments: &[Attachment],
) -> Value {
    let mut namespaces = cfg.tachyon.tool_namespaces.clone();
    if web_search && !namespaces.iter().any(|n| n == "web_search") {
        namespaces.push("web_search".into());
    }
    let mut payload = message_body(text, model, effort, &namespaces);
    if !cfg.tachyon.time_zone.is_empty() {
        payload["timeZone"] = json!(cfg.tachyon.time_zone);
    }
    set_attachments(&mut payload, attachments);
    payload
}

pub(in crate::server) fn set_attachments(payload: &mut Value, attachments: &[Attachment]) {
    payload["attachedItems"] = attachments
        .iter()
        .enumerate()
        .map(|(i, a)| {
            json!({"type": a.item_type(), "id": a.file_id, "displayTitle": a.name,
                   "attachedIndex": 0, "attachedOrder": i})
        })
        .collect();
    let namespaces = payload["toolNamespaces"].as_array_mut().expect("toolNamespaces is a list");
    if !attachments.is_empty() && !namespaces.iter().any(|n| n == "file") {
        // The "file" namespace provides read_media, the only way the model can read attachments.
        namespaces.push(json!("file"));
    }
}
