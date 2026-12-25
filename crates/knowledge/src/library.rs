//! What the MCP tools work with: the settings about the company's systems, the file server's index,
//! SharePoint's session, the Teams messages and the files handed over; and who hears of the calls.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, RwLock};

use app_shared::knowledge::protocol::{Folders, Reply};
use app_shared::requests::{write_dump, Observer, Record, Track};

use crate::{config, FileServer, KnowledgeCall, Originals, SharePoint, Source, Talk, Teams};

pub type CallObserver = Arc<dyn Fn(&KnowledgeCall) + Send + Sync>;

pub struct Library {
    /// Replaced when the settings change; a tool call reads it once.
    cfg: RwLock<Arc<config::Knowledge>>,
    dumps_dir: Option<PathBuf>,
    dumping: AtomicBool,
    /// Gets every change of a tool call's record (the app's request log).
    observer: OnceLock<Observer>,
    /// Gets the tool calls' talks to the company's systems (the window's diagram).
    calls: OnceLock<CallObserver>,
    /// The company's file server (its index of names).
    pub files: Arc<FileServer>,
    /// SharePoint's login session (kept in memory only).
    pub sharepoint: SharePoint,
    /// The messages the Teams app keeps on this computer (in memory only, while they are asked for).
    pub teams: Teams,
    /// The files the `read` tool hands over as they are, saved for the client's own tools.
    pub originals: Originals,
}

impl Library {
    pub fn new(cfg: config::Knowledge, folders: Folders) -> Arc<Self> {
        Arc::new(Self {
            cfg: RwLock::new(Arc::new(cfg)),
            dumps_dir: folders.dumps,
            dumping: AtomicBool::new(false),
            observer: OnceLock::new(),
            calls: OnceLock::new(),
            files: FileServer::new(folders.index),
            sharepoint: SharePoint::default(),
            teams: Teams::default(),
            originals: Originals::new(folders.originals),
        })
    }

    pub fn cfg(&self) -> Arc<config::Knowledge> {
        self.cfg.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn set_cfg(&self, cfg: config::Knowledge) {
        *self.cfg.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(cfg);
    }

    /// Report every tool call's record to `observer` (set once).
    pub fn observe(&self, observer: Observer) {
        let _ = self.observer.set(observer);
    }

    /// Report the tool calls' talks to the company's systems to `observer` (set once).
    pub fn observe_calls(&self, observer: CallObserver) {
        let _ = self.calls.set(observer);
    }

    /// Whether the tools' answers are written to the dumps folder.
    pub fn keep_dumps(&self, keep: bool) {
        self.dumping.store(keep, Ordering::Relaxed);
    }

    /// Answer what a client posted to /mcp.
    pub async fn answer(&self, user_agent: &str, body: &[u8]) -> Reply {
        crate::mcp::post(self, user_agent, body).await
    }

    pub(crate) fn track(&self, record: Record) -> Track {
        Track::new(record, self.observer.get().cloned())
    }

    pub(crate) fn knowledge_call(&self, client: &'static str, service: Source, talk: Talk) {
        if let Some(observer) = self.calls.get() {
            observer(&KnowledgeCall { client: client.into(), service, done: talk != Talk::Start, failed: talk == Talk::Failed });
        }
    }

    /// Write a tool's answer while dumps are kept; returns whether it was written.
    pub(crate) fn dump(&self, id: &str, text: &str) -> bool {
        match self.dumps_dir.as_ref().filter(|_| self.dumping.load(Ordering::Relaxed)) {
            Some(dir) => write_dump(dir, id, "output", text),
            None => false,
        }
    }
}
