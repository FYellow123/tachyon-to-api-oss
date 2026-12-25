//! The Teams messages in the app: their switch (a click on their box in the MCP page's diagram), the
//! chats the user leaves out, and reading them ahead in the background, so the list of the chats
//! opens at once and the first search does not wait.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use app_shared::knowledge::Level;

use super::Engine;
use crate::problem::Problem;
use crate::{ChatList, Choice};

/// After the start the app has more urgent things to do.
const READ_AFTER_START: Duration = Duration::from_secs(5);
/// While macOS refuses the Teams app's data: how often to see whether the user has allowed it, and
/// for how long (a click on the box starts anew).
const ASK_AGAIN: Duration = Duration::from_secs(3);
const ASK_TIMES: usize = 200;

impl Engine {
    /// What is known of the Teams app and its chats, into the status. (Whether the Teams app has data
    /// here may have changed: it was installed, or removed.)
    pub(super) fn check_teams(self: &Arc<Self>) {
        let found = self.library.teams.found();
        let blocked = self.library.teams.blocked();
        let count = self.library.teams.count(&self.cfg().teams);
        let changed = {
            let teams = &mut self.status().teams;
            let before = teams.clone();
            teams.found = found;
            teams.blocked = blocked;
            teams.chats = count.map(|(chats, _)| chats);
            teams.excluded = count.map_or(0, |(_, excluded)| excluded);
            *teams != before
        };
        if changed {
            self.publish();
        }
        if blocked {
            self.wait_for_permission();
        }
    }

    /// Read the chats as soon as the user has allowed it in the system settings.
    pub(super) fn wait_for_permission(self: &Arc<Self>) {
        static WAITING: AtomicBool = AtomicBool::new(false);
        if WAITING.swap(true, Ordering::Relaxed) {
            return;
        }
        let engine = self.clone();
        tokio::spawn(async move {
            let mut allowed = false;
            for _ in 0..ASK_TIMES {
                tokio::time::sleep(ASK_AGAIN).await;
                if !engine.cfg().teams.enabled || !engine.running() {
                    break;
                }
                allowed = !engine.library.teams.still_blocked();
                if allowed {
                    break;
                }
            }
            WAITING.store(false, Ordering::Relaxed);
            if allowed {
                log::info!("the Teams app's data can be read now");
                engine.read_ahead().await;
            }
        });
    }

    /// Read the chats while Teams is switched on.
    async fn read_ahead(self: &Arc<Self>) {
        let cfg = self.cfg().teams.clone();
        if !cfg.enabled || !self.running() || !self.library.teams.found() {
            return;
        }
        if let Err(e) = self.library.teams.list(&cfg, true).await {
            log::warn!("Teams: {e}");
        }
        if !self.cfg().teams.enabled {
            self.library.teams.forget(); // switched off meanwhile
        }
        self.check_teams();
    }

    pub(super) async fn read_teams_at_start(self: Arc<Self>) {
        tokio::time::sleep(READ_AFTER_START).await;
        self.read_ahead().await;
    }

    pub(super) async fn set_teams(self: &Arc<Self>, enabled: bool) -> Result<(), Problem> {
        self.ensure_running()?;
        self.update(|knowledge| knowledge.teams.enabled = enabled).await?;
        if enabled {
            self.note(Level::Info, "teams_on", &[], "the Teams messages on this computer are searched".into());
            let engine = self.clone();
            tokio::spawn(async move { engine.read_ahead().await });
        } else {
            self.library.teams.forget();
            self.note(Level::Info, "teams_off", &[], "the Teams messages on this computer are not searched any more".into());
        }
        self.check_teams();
        Ok(())
    }

    /// Every chat there is, for the window's list; `fresh`: as they are now, not as last read.
    pub(super) async fn teams_chats(self: &Arc<Self>, fresh: bool) -> Result<ChatList, Problem> {
        let cfg = self.cfg().teams.clone();
        let list = self.library.teams.list(&cfg, fresh).await.map_err(|e| Problem::new("teams.unreadable").because(e))?;
        self.check_teams();
        Ok(list)
    }

    /// Leave chats, teams or whole kinds of chats out of the search, or take them back in.
    pub(super) async fn choose_teams(self: &Arc<Self>, choices: Vec<Choice>, excluded: bool) -> Result<(), Problem> {
        self.ensure_running()?;
        self.update(|knowledge| {
            for choice in &choices {
                let above: Vec<&str> = choice.above.iter().map(String::as_str).collect();
                knowledge.teams.choose(&choice.level, &above, &choice.below, excluded);
            }
        })
        .await?;
        self.check_teams();
        Ok(())
    }
}
