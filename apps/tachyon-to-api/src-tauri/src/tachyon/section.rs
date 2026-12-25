//! The section of Tachyon's chat list (an "agent session tab directory" in its API) that holds
//! every chat the app creates. It is found by its name the first time, so the user's computers
//! share one, and remembered by its id from then on, so one renamed on Tachyon's page stays the
//! app's; one that is gone is made anew. Tachyon deletes a section together with the chats in
//! it: the app deletes its section only when none is left.

use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::sessions::id_of;
use super::{TachyonClient, TachyonError};

const SECTIONS: &str = "/agent-session-tab-directories";

/// The section file. The id counts for this name only: another name in the settings means
/// another section.
#[derive(Serialize, Deserialize)]
struct Remembered {
    name: String,
    id: String,
}

impl TachyonClient {
    /// The id of the app's section, found or created when it is not known yet. None: this
    /// client puts its chats into no section (tests; the app's settings always name one).
    pub(super) async fn section(&self) -> Result<Option<String>, TachyonError> {
        let name = &self.inner.settings.section;
        if name.is_empty() {
            return Ok(None);
        }
        // One at a time: Tachyon takes a second section of the same name.
        let mut known = self.inner.section.lock().await;
        if known.is_none() {
            *known = self.remembered_section();
        }
        if let Some(id) = &*known {
            return Ok(Some(id.clone()));
        }
        let id = self.find_or_create_section(name).await.map_err(|e| match e.kind {
            Some(_) => e, // not logged in, unreachable: the message says what to do
            None => TachyonError::of(e.status, crate::problem::Problem::new("tachyon.section").arg("name", name).within(e.problem())),
        })?;
        self.remember_section(Some(&id));
        *known = Some(id.clone());
        Ok(Some(id))
    }

    async fn find_or_create_section(&self, name: &str) -> Result<String, TachyonError> {
        let listed = self.call_json(Method::GET, &self.ws(SECTIONS), None).await?;
        let Some(sections) = listed["directories"].as_array() else {
            return Err(TachyonError::of(502, crate::problem::Problem::new("tachyon.no_sections").because(format!("{:.200}", listed.to_string()))));
        };
        if let Some(id) = sections.iter().find(|s| s["name"] == name).and_then(|s| s["id"].as_str()) {
            log::info!("the app's chats go into the Tachyon section \"{name}\", which is there already");
            return Ok(id.to_string());
        }
        let created = self.call_json(Method::POST, &self.ws(SECTIONS), Some(&json!({"name": name}))).await?;
        log::info!("created the Tachyon section \"{name}\" for the app's chats");
        id_of(&created)
    }

    /// The section `id` is gone (deleted on Tachyon's page, or by the app on another computer
    /// as it quit): the next chat finds or creates one. False if another request saw it first.
    pub(super) async fn forget_section(&self, id: &str) -> bool {
        let mut known = self.inner.section.lock().await;
        let first = known.as_deref() == Some(id);
        if first {
            log::warn!("the app's Tachyon section is gone; finding or creating one");
            *known = None;
            self.remember_section(None);
        }
        first
    }

    /// Delete the app's section if no chat is left in it (as the app quits or logs out); one
    /// that holds a chat stays, for Tachyon would delete the chat with it. Never logs in for it.
    pub async fn delete_empty_section(&self) {
        if self.inner.settings.section.is_empty() || self.cookie_header().is_empty() {
            return;
        }
        let mut known = self.inner.section.lock().await;
        if known.is_none() {
            *known = self.remembered_section();
        }
        let Some(id) = known.clone() else { return };
        let listed = match self.call_json_with(Method::GET, &self.ws(SECTIONS), None, false).await {
            Ok(listed) => listed,
            Err(e) => return log::warn!("cannot look into the app's Tachyon section ({e}); it stays"),
        };
        let Some(sections) = listed["directories"].as_array() else {
            return log::warn!("Tachyon listed no sections; the app's stays");
        };
        if let Some(section) = sections.iter().find(|s| s["id"] == id.as_str()) {
            match section["agentSessionTabs"].as_array().map(Vec::len) {
                Some(0) => {
                    let url = self.ws(&format!("{SECTIONS}/{id}"));
                    if let Err(e) = self.call_with(Method::DELETE, &url, None, false).await {
                        return log::warn!("cannot delete the app's empty Tachyon section ({e}); it stays");
                    }
                    log::info!("deleted the app's Tachyon section: no chat was left in it");
                }
                Some(chats) => return log::info!("the app's Tachyon section stays: {chats} chat(s) in it"),
                None => return log::warn!("Tachyon does not say which chats the app's section holds; it stays"),
            }
        } // else: gone already
        *known = None;
        self.remember_section(None);
    }

    /// The id in the section file, if it was remembered for the name in the settings.
    fn remembered_section(&self) -> Option<String> {
        let path = self.inner.settings.section_file.as_deref()?;
        let remembered: Remembered = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
        (remembered.name == self.inner.settings.section && !remembered.id.is_empty()).then_some(remembered.id)
    }

    fn remember_section(&self, id: Option<&str>) {
        let Some(path) = &self.inner.settings.section_file else { return };
        let result = match id {
            None => match std::fs::remove_file(path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                other => other,
            },
            Some(id) => {
                let remembered = Remembered { name: self.inner.settings.section.clone(), id: id.into() };
                path.parent()
                    .map_or(Ok(()), std::fs::create_dir_all)
                    .and_then(|()| std::fs::write(path, serde_json::to_string(&remembered).expect("the section serializes")))
            }
        };
        if let Err(e) = result {
            log::warn!("could not save the Tachyon section to {}: {e}", path.display());
        }
    }
}

/// The body of a new chat's tab, in `section` if there is one.
pub(super) fn tab_body(title: &str, section: Option<&str>) -> Value {
    let mut body = json!({"userMessage": title, "attachedItems": []});
    if let Some(id) = section {
        body["agentSessionTabDirectoryId"] = json!(id);
    }
    body
}

#[cfg(test)]
mod tests;
