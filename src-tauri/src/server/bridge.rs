//! Tool calls the bridge answers itself instead of forwarding them to the client
//! (tachyon_attach_file, read_media written as text, broken <tool_call> blocks), and resuming
//! the turn in its chat afterwards.

use std::sync::Arc;

use super::plan::{keep_namespaces, set_attachments, Message};
use super::sessions::note_payload;
use super::upstream::open_upstream;
use super::{plain, Plan, Proxy};
use crate::attachments::{resolve_path, Attachment, Source, ATTACH_TOOL, MAX_ATTACHMENTS, READ_MEDIA};
use crate::prompt::{continuation, DROPPED_AFTER_CALLS, READ_MEDIA_AS_TEXT};
use crate::tachyon::{EventStream, TachyonError};
use crate::toolcall::Call;

/// A call the bridge handles itself instead of forwarding it to the client.
pub(super) enum Bridge {
    Call(Call),
    /// An unparseable <tool_call> block (closed = false: cut off).
    Bad { closed: bool },
}

/// Run the bridge-side calls: (label, Attachment or error text) per call, in order.
pub(super) async fn run_bridge_calls(
    proxy: &Proxy,
    plan: &Plan,
    calls: &[Call],
) -> Result<Vec<(String, Result<Attachment, String>)>, TachyonError> {
    let attach: Vec<&Call> = calls.iter().filter(|c| c.name == ATTACH_TOOL).collect();
    let mut attached = attach_files(proxy, plan, &attach).await?.into_iter();
    Ok(calls
        .iter()
        .map(|c| match c.name.as_str() {
            ATTACH_TOOL => attached.next().expect("one result per attach call"),
            _ => (READ_MEDIA.to_string(), Err(READ_MEDIA_AS_TEXT.to_string())),
        })
        .collect())
}

async fn attach_files(
    proxy: &Proxy,
    plan: &Plan,
    calls: &[&Call],
) -> Result<Vec<(String, Result<Attachment, String>)>, TachyonError> {
    if calls.is_empty() {
        return Ok(Vec::new());
    }
    let cwd = plan.prompt.cwd.as_deref();
    let paths: Vec<String> = calls
        .iter()
        .map(|call| {
            let raw = plain(&call.input["path"]);
            // load() reports the problem with a path that can't be resolved
            resolve_path(&raw, cwd).map(|p| p.display().to_string()).unwrap_or(raw)
        })
        .collect();
    let sources: Vec<Source> = paths.iter().map(|p| Source::path(p)).collect();
    let results = proxy.store.resolve(&proxy.tachyon(), &sources, cwd).await?;
    for (path, result) in paths.iter().zip(&results) {
        let outcome = match result {
            Ok(_) => "attached",
            Err(e) => e.as_str(),
        };
        log::info!("[{}] {ATTACH_TOOL} {path}: {outcome}", plan.request_id);
    }
    Ok(paths.into_iter().zip(results).collect())
}

/// Continue the turn with one more message in its chat: the results of the calls the bridge
/// handled (`told`), a note saying how to go on, and the files in `new` the chat does not have
/// yet. `dropped`: the model wrote on after its calls, which was not passed on.
pub(super) async fn resume(
    proxy: &Arc<Proxy>,
    plan: &Arc<Plan>,
    told: &str,
    new: Vec<Attachment>,
    note: &str,
    dropped: bool,
) -> Result<EventStream, TachyonError> {
    let mut attachments: Vec<Attachment> = Vec::new();
    for attachment in new {
        if !plan.lease.has_file(&attachment.file_id) && !attachments.iter().any(|a| a.file_id == attachment.file_id) {
            attachments.push(attachment);
        }
    }
    let attachments = attachments.split_off(attachments.len().saturating_sub(MAX_ATTACHMENTS));
    let note = if dropped { format!("{DROPPED_AFTER_CALLS}\n\n{note}") } else { note.to_string() };
    let mut payload = note_payload(&plan.note, &continuation(told, &note));
    set_attachments(&mut payload, &attachments);
    // The chat keeps the namespaces it has had: the "file" one, for the files attached earlier in the turn.
    keep_namespaces(&mut payload, plan.lease.namespaces());
    open_upstream(proxy.clone(), plan.clone(), Message { head: None, payload, attachments, resumed: true }).await
}

#[cfg(test)]
mod tests;
