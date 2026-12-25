//! The plan for one request: model and effort, the Tachyon chat it goes into (a kept one that
//! holds the conversation so far, or a new one), and the first message that chat is sent, with
//! its attachments. The plan stays as it is made; the messages are upstream.rs's to send.

mod message;

use std::sync::Arc;
use std::time::Instant;

use serde_json::Value;

use super::sessions::{note_payload, Digest, Lease, Origin};
use super::{plain, Proxy};
use crate::attachments::Attachment;
use crate::catalog::{capacity_bytes, resolve_effort, resolve_model, snap_effort, split_effort_suffix};
use crate::config::Config;
use crate::json::str_of;
use crate::prompt::{build_delta, build_prompt, estimate_tokens, Facts, Prompt, Rendered};
use crate::requests::Track;
use crate::tachyon::{TachyonClient, TachyonError};
use message::{attach_new, opening, payload, Setup};

pub(super) use message::{head_payload, keep_namespaces, set_attachments, whole_opening};

/// A kept chat is looked for at this many of the request's last replies: the last one (the
/// conversation simply goes on), and the ones before it (the client did not keep the chat's
/// last reply whole: it was interrupted, or the request is sent again).
const LOOK_BACK: usize = 3;
/// Room a kept chat must have besides the turn's message: for what else the turn puts into it
/// (the reply, notes from the bridge).
const TURN_ALLOWANCE: usize = 32 * 1024;

/// What a request is, decided once (make_plan) and shared by everything that works on it. What
/// its chat is sent changes from message to message, and is not here: see `Message`.
#[derive(Debug)]
pub(super) struct Plan {
    pub request_id: String,
    pub client_model: String,
    pub model: String,
    pub effort: Option<&'static str>,
    pub show_thinking: bool,
    /// What the prompt says about the request (its tools, what it asks for); its text went
    /// into the first message.
    pub prompt: Facts,
    /// The body of a message that goes on in the turn's chat, without its text: the model, the
    /// effort and the tool namespaces of the first one (bridge.rs).
    pub note: Value,
    /// The whole conversation in tokens, whatever part of it is sent.
    pub input_tokens: usize,
    /// The whole prompt in bytes.
    pub prompt_bytes: usize,
    pub started: Instant,
    pub stop_sequences: Vec<String>,
    /// The request's record in the request log.
    pub track: Track,
    /// The request's hold on its Tachyon chat.
    pub lease: Arc<Lease>,
    /// For a new chat, should the kept one turn out to be unusable: the whole prompt, not yet
    /// with its files attached. None: the first message is the whole prompt.
    pub whole: Option<Rendered>,
    /// The fingerprint of the request's conversation; with the reply added, the chat is kept
    /// under it. None: the chat is not kept.
    pub digest: Option<Digest>,
}

/// A message for the request's chat, as upstream.rs sends it: a turn's first one (the whole
/// prompt, or only what is new for a kept chat), or one that resumes the turn (bridge.rs).
pub(super) struct Message {
    /// Goes ahead into a new chat, as a message of its own.
    pub head: Option<Head>,
    /// The body of the request that sends it.
    pub payload: Value,
    /// The files attached with it.
    pub attachments: Vec<Attachment>,
    /// It resumes the turn in its chat: it means nothing in another one.
    pub resumed: bool,
}

/// The part every conversation of a client setup starts with (the bridge's rules, the client's
/// system prompt and tools), as a new chat's first message.
#[derive(Debug, Clone)]
pub(super) struct Head {
    pub text: String,
    /// Tells the heads apart (model and text).
    pub key: String,
}

/// The plan for a request, and the first message for its chat.
pub(super) async fn make_plan(proxy: &Proxy, body: &Value, track: Track) -> Result<(Plan, Message), TachyonError> {
    let cfg = proxy.cfg();
    let tachyon = proxy.tachyon();
    let client_model = plain(&body["model"]);
    let (base_name, suffix_effort) = split_effort_suffix(&client_model);
    let known = tachyon.chat_model_ids().await;
    let (model, how) = resolve_model(base_name, &known, &cfg.models.aliases, &cfg.models.default);
    let (wanted, source) = resolve_effort(body, suffix_effort, &cfg.effort.default, &cfg.effort.thresholds());
    let effort = proxy.cap_effort(&model, snap_effort(&model, &wanted, &cfg.effort.rounding));
    let Prompt { rendered, facts } = build_prompt(body);
    if let Err(e) = check_capacity(&track.id(), &model, &rendered.text) {
        track.update(|r| {
            r.model = Some(model.clone());
            r.prompt_chars = rendered.text.chars().count();
        });
        return Err(e);
    }
    let (prompt_bytes, prompt_chars) = (rendered.text.len(), rendered.text.chars().count());

    let mut found = find_chat(proxy, &cfg, &tachyon, &model, &rendered, &facts, body);
    let mut delta = found.from.map(|from| build_delta(body, from, &facts.tail, found.lease.dropped()));
    // What the chat would hold with this turn: past the capacity, Tachyon drops its first turns
    // (the system prompt, the tools) and cuts every message short, without a word.
    let capacity = capacity_bytes(&model);
    if let Some(new) = &delta
        && found.lease.bytes() + new.text.len() + TURN_ALLOWANCE > capacity
    {
        log::info!(
            "[{}] the kept Tachyon chat ({} bytes) has no room for this turn under the capacity of {model} \
             ({capacity} bytes): starting a new one with the whole conversation",
            track.id(),
            found.lease.bytes()
        );
        found.lease.abandon();
        (delta, found.origin) = (None, Origin::Full);
    }
    let setup = Setup { proxy, cfg: &cfg, tachyon: &tachyon, model: &model, effort };
    let (first, whole) = match delta {
        Some(delta) => {
            let (text, attachments) = attach_new(&setup, delta, facts.cwd.as_deref(), &found.lease).await?;
            let mut payload = payload(&cfg, text, &model, effort, facts.web_search, &attachments);
            keep_namespaces(&mut payload, found.lease.namespaces());
            (Message { head: None, payload, attachments, resumed: false }, Some(rendered))
        }
        None => (opening(&setup, &rendered, &facts, found.lease.keeps()).await?, None),
    };

    let stop_sequences = body["stop_sequences"].as_array().into_iter().flatten().filter_map(Value::as_str);
    let plan = Plan {
        request_id: track.id(),
        client_model,
        model,
        effort,
        show_thinking: matches!(body["thinking"]["type"].as_str(), Some("enabled" | "adaptive")),
        prompt: facts,
        note: note_payload(&first.payload, ""),
        input_tokens: prompt_bytes.div_ceil(4),
        prompt_bytes,
        started: Instant::now(),
        stop_sequences: stop_sequences.map(str::to_string).collect(),
        track,
        lease: found.lease,
        whole,
        digest: found.digest,
    };
    report(proxy, &plan, &first, &Chosen { how: &how, wanted: &wanted, source: &source }, found.origin, prompt_chars);
    Ok((plan, first))
}

/// Past the model's capacity Tachyon would quietly drop most of the prompt (catalog::CAPACITY),
/// so refuse it the way Anthropic does: the client compacts the conversation and retries.
fn check_capacity(id: &str, model: &str, text: &str) -> Result<(), TachyonError> {
    let capacity = capacity_bytes(model);
    if text.len() <= capacity {
        return Ok(());
    }
    log::warn!(
        "[{id}] the prompt ({} bytes) is past what Tachyon keeps for {model} ({capacity} bytes); \
         asking the client to compact",
        text.len()
    );
    Err(TachyonError::too_long(estimate_tokens(text), capacity / 4))
}

/// The chat a request goes into.
struct Found {
    lease: Arc<Lease>,
    /// The chat holds the request's messages before this one: only the rest is sent.
    from: Option<usize>,
    digest: Option<Digest>,
    origin: Origin,
}

/// Find the kept chat that holds the request's conversation, or decide on a new one.
fn find_chat(proxy: &Proxy, cfg: &Config, tachyon: &TachyonClient, model: &str, rendered: &Rendered, facts: &Facts, body: &Value) -> Found {
    let delete = cfg.tachyon.delete_sessions;
    let messages: &[Value] = body["messages"].as_array().map(Vec::as_slice).unwrap_or_default();
    let alone = (facts.web_search && !facts.web_in_chat) || messages.last().is_none_or(|m| m["role"] == "assistant");
    let origin = match () {
        _ if !cfg.tachyon.reuse_sessions => Some(Origin::Off),
        _ if tachyon.is_free(model) => Some(Origin::Free),
        _ if alone => Some(Origin::Single),
        _ => None,
    };
    if let Some(origin) = origin {
        return Found { lease: Lease::new(&proxy.sessions, false, delete), from: None, digest: None, origin };
    }

    let mut digest = Digest::new(model, &rendered.text[..rendered.head_len], &facts.tail);
    // The fingerprint at each reply the history has: (the index of the message after it, key).
    let mut replies: Vec<(usize, String)> = Vec::new();
    for (i, message) in messages.iter().enumerate() {
        digest.message(message);
        if message["role"] == "assistant" && messages.get(i + 1).is_some_and(|next| next["role"] != "assistant") {
            replies.push((i + 1, digest.key()));
        }
    }
    let keys: Vec<String> = replies.iter().rev().take(LOOK_BACK).map(|(_, key)| key.clone()).collect();
    let Some((lease, n)) = Lease::find(&proxy.sessions, &keys, delete) else {
        let origin = if replies.is_empty() { Origin::First } else { Origin::Unmatched };
        return Found { lease: Lease::new(&proxy.sessions, true, delete), from: None, digest: Some(digest), origin };
    };
    let from = replies[replies.len() - 1 - n].0;
    let origin = if lease.resumes() { Origin::Resumed } else { Origin::Continued };
    Found { lease, from: Some(from), digest: Some(digest), origin }
}

/// How the model and the effort came about, for the log: how the client's model name led to the
/// model, the effort that was asked for, and where that came from.
struct Chosen<'a> {
    how: &'a str,
    wanted: &'a str,
    source: &'a str,
}

/// Log the plan, fill in its record in the request log, and dump the prompt (debug mode).
fn report(proxy: &Proxy, plan: &Plan, first: &Message, chosen: &Chosen<'_>, origin: Origin, prompt_chars: usize) {
    let Chosen { how, wanted, source } = *chosen;
    let text = str_of(&first.payload["userMessage"]);
    if !plan.prompt.unsupported_tools.is_empty() {
        log::warn!(
            "[{}] tools the bridge cannot provide were left out: {}",
            plan.request_id,
            plan.prompt.unsupported_tools.join(", ")
        );
    }
    let head_chars = first.head.as_ref().map_or(0, |head| head.text.chars().count());
    log::info!(
        "[{}] {} -> {} ({how}) | effort {wanted} -> {} ({source}) | thinking {} | tools {} | files {} \
         | prompt {prompt_chars} chars | chat {} | sending {} chars",
        plan.request_id,
        plan.client_model,
        plan.model,
        plan.effort.unwrap_or("n/a"),
        if plan.show_thinking { "shown" } else { "hidden" },
        plan.prompt.tool_names.len(),
        first.attachments.len(),
        origin.name(),
        head_chars + text.chars().count(),
    );
    plan.track.update(|r| {
        r.model = Some(plan.model.clone());
        r.effort = plan.effort.map(str::to_string);
        r.thinking = plan.show_thinking;
        r.tools = plan.prompt.tool_names.len();
        r.files = first.attachments.len();
        r.prompt_chars = prompt_chars;
        r.chat = Some(origin.name().to_string());
        r.dumped = proxy.dumping();
    });
    match &first.head {
        Some(head) => proxy.dump(&plan.request_id, "prompt", &[&format!("{}\n\n===== next message =====\n\n{text}", head.text)]),
        None => proxy.dump(&plan.request_id, "prompt", &[text]),
    };
}
