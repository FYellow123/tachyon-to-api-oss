//! The file server (\\fileserver) in the app: whether it can be reached (asked when the other
//! systems' tokens are checked), its switch (a click on its box in the window's diagram), and the
//! index of its file names: made in the background, and made anew once a day while it is searched.

use std::sync::Arc;
use std::time::{Duration, Instant};

use app_shared::knowledge::{Level, SmbState};

use super::{lock, Engine, RECHECK_AFTER};
use crate::problem::Problem;
use crate::Source;

/// An index older than this is made anew (the user's choice, 2026-11-10).
const INDEX_EVERY: Duration = Duration::from_secs(24 * 3600);
/// How often the window hears how far the walk is.
const PROGRESS_EVERY: Duration = Duration::from_secs(5);

impl Engine {
    /// The MCP switch and the file server's own are on: it is searched, so its index is kept fresh.
    fn searched(&self) -> bool {
        let cfg = self.cfg();
        cfg.mcp && cfg.smb.enabled && self.running()
    }

    /// What the file server knows of its shares and index, into the status.
    fn show(&self) {
        let overview = self.library.files.overview();
        let mut status = self.status();
        let smb = &mut status.smb;
        smb.shares = overview.shares;
        smb.files = overview.files;
        smb.indexed_at = overview.indexed_at;
        smb.indexing = overview.indexing;
        smb.progress = overview.progress;
        // While a walk runs, what it is measured against stays what the index held when it began
        // (each share's numbers change as its walk ends).
        if !overview.indexing || smb.total == 0 {
            smb.total = overview.entries;
        }
    }

    /// Ask the file server which shares the user can read (nothing is asked while it is switched
    /// off), then index it if that is due. `quiet`: keep showing the current state meanwhile.
    pub(super) async fn check_smb(self: &Arc<Self>, quiet: bool) {
        let cfg = self.cfg().smb.clone();
        let before = {
            let mut status = self.status();
            let smb = &mut status.smb;
            smb.enabled = cfg.enabled;
            smb.server.clone_from(&cfg.server);
            smb.state
        };
        if !cfg.enabled || !self.running() {
            return;
        }
        lock(&self.checked).insert(Source::Smb, Instant::now());
        if !quiet {
            self.status().smb.state = SmbState::Checking;
            self.publish();
        }
        let found = self.library.files.check(&cfg.server).await;
        if !self.cfg().smb.enabled {
            return; // switched off meanwhile
        }
        {
            let mut status = self.status();
            let smb = &mut status.smb;
            match &found {
                Ok(_) => (smb.state, smb.error) = (SmbState::Connected, None),
                Err(e) => (smb.state, smb.error) = (SmbState::Unreachable, Some(e.clone().beyond("smb.unreachable"))),
            }
        }
        match &found {
            Ok(shares) if before != SmbState::Connected => log::info!("the file server {} is there: {shares} share(s) to read", cfg.server),
            Err(e) if before != SmbState::Unreachable => log::warn!("cannot reach the file server {}: {e}", cfg.server),
            _ => {}
        }
        self.show();
        self.publish();
        self.index_if_due();
    }

    /// Check again quietly, at most once a minute: after a search or read of it failed, and when the
    /// main window comes to the front.
    pub(super) async fn recheck_smb(self: &Arc<Self>) {
        let due = lock(&self.checked).get(&Source::Smb).is_none_or(|at| at.elapsed() >= RECHECK_AFTER);
        if due {
            self.check_smb(true).await;
        }
    }

    /// Start making the index when the file server is searched and a share has none, or an old one.
    fn index_if_due(self: &Arc<Self>) {
        let files = &self.library.files;
        if self.searched() && !files.indexing() && files.due(INDEX_EVERY) {
            let engine = self.clone();
            tokio::spawn(async move { engine.index().await });
        }
    }

    /// Walk the shares and write their indexes; the window hears how far it is. Stopped when the
    /// file server is not searched any more (a switch went off, the app quits).
    async fn index(&self) {
        let files = self.library.files.clone();
        let work = files.refresh();
        tokio::pin!(work);
        log::info!("indexing the file names of the file server");
        let refreshed = loop {
            tokio::select! {
                refreshed = &mut work => break refreshed,
                () = tokio::time::sleep(PROGRESS_EVERY) => {
                    if !self.searched() {
                        files.stop();
                    }
                    self.show();
                    self.publish();
                }
            }
        };
        self.show();
        let Some(refreshed) = refreshed else {
            self.publish();
            return;
        };
        if refreshed.stopped {
            log::info!("stopped indexing the file server");
            self.publish();
            return;
        }
        for failure in &refreshed.failed {
            log::warn!("the file server's index stays as it was for {failure}");
        }
        let (files, folders, seconds) = (refreshed.totals.files, refreshed.totals.folders, refreshed.seconds);
        if files + folders == 0 {
            self.publish();
            return;
        }
        let text = format!("indexed {files} files in {folders} folders of the file server in {seconds} s");
        self.note(Level::Info, "smb_indexed", &[("files", &files.to_string())], text);
    }

    /// The file server's switch: on, it is searched (and asked right away); off, nothing asks it.
    pub(super) async fn set_smb(self: &Arc<Self>, enabled: bool) -> Result<(), Problem> {
        self.ensure_running()?;
        self.update(|knowledge| knowledge.smb.enabled = enabled).await?;
        let server = self.cfg().smb.server.clone();
        if enabled {
            self.note(Level::Info, "smb_on", &[("server", &server)], format!("the file server {server} is searched"));
            let engine = self.clone();
            tokio::spawn(async move { engine.check_smb(false).await });
        } else {
            self.library.files.stop();
            {
                let mut status = self.status();
                (status.smb.state, status.smb.error) = (SmbState::Unknown, None);
            }
            self.note(Level::Info, "smb_off", &[("server", &server)], format!("the file server {server} is not searched any more"));
        }
        Ok(())
    }
}
