//! The MCP `read` tool: one search result in full, as text, in pages of PAGE_CHARS.
//!
//! Ids (what `search` lists): `confluence:<content id>` (page, blog post, comment, attachment),
//! `jira:<KEY-1>`, `jira-attachment:<id>`, Bitbucket's (a file or folder on any branch, branches,
//! commits, pull requests: bitbucket.rs), Backlog's (backlog.rs), `sharepoint:<path>` (a file, a
//! folder, a library, a site, a page or a list item: sharepoint.rs), and `smb:<share>/<path>` on the file server (a
//! file, or a folder: what is in it now; smb.rs), and `teams:<chat>/<message>` (teams.rs). Links to these work too, and the file server's
//! addresses (\\server\share\path). The converted text is kept for a while, so reading on from an
//! offset does not download and convert again.
//!
//! A file with no text to give (a picture, a scanned PDF, another format), and any file asked for
//! with `original`, is saved on this computer instead and its path given (originals.rs).

mod bitbucket;
mod fetch;
mod jira;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::backlog;
use super::extract::{split_archive, Archive, ARCHIVE};
use super::originals::{Handover, Originals, Saved, HANDOVER};
use super::{dotted, sharepoint, smb, teams, FileServer, Report, Service, SharePoint, Source, Talking, Teams};
use app_shared::knowledge as config;
use fetch::fetch;

/// About 20k tokens of Japanese at most: Claude Code warns above 10k and cuts at 25k per result.
pub(super) const PAGE_CHARS: usize = 20_000;
const CACHE_ENTRIES: usize = 8;
const CACHE_FOR: Duration = Duration::from_secs(15 * 60);

#[derive(Debug, Clone, PartialEq)]
enum Target {
    Confluence(String),
    /// A /display/SPACE/Title link (blog posts: /display/SPACE/2026/11/16/Title, `day` set).
    ConfluenceTitle { space: String, title: String, day: Option<String> },
    Jira(String),
    JiraAttachment(String),
    Bitbucket { project: String, repo: String, what: bitbucket::What },
    Backlog(backlog::Item),
}

impl Target {
    fn service(&self) -> Service {
        match self {
            Target::Confluence(_) | Target::ConfluenceTitle { .. } => Service::Confluence,
            Target::Jira(_) | Target::JiraAttachment(_) => Service::Jira,
            Target::Bitbucket { .. } => Service::Bitbucket,
            Target::Backlog(_) => Service::Backlog,
        }
    }

    /// What of the id becomes a part of the path a request goes to.
    fn path_parts(&self) -> Vec<&str> {
        match self {
            Target::Confluence(id) | Target::Jira(id) | Target::JiraAttachment(id) => vec![id],
            Target::ConfluenceTitle { .. } => Vec::new(), // asked for in a query
            Target::Bitbucket { project, repo, what } => {
                let path = match what {
                    bitbucket::What::Path { path, .. } | bitbucket::What::Commits { path, .. } => path.as_str(),
                    _ => "",
                };
                vec![project, repo, path]
            }
            Target::Backlog(item) => item.path_parts(),
        }
    }
}

/// What an id names in one of the four systems (the file server's ids are smb::parse_id's).
fn parse(id: &str, cfg: &config::Knowledge) -> Result<Target, String> {
    let target = parse_target(id, cfg)?;
    if target.path_parts().into_iter().any(dotted) {
        return Err(format!("cannot read {:?}: an id has no \".\" or \"..\" among the parts of its path", id.trim()));
    }
    Ok(target)
}

fn parse_target(id: &str, cfg: &config::Knowledge) -> Result<Target, String> {
    let id = id.trim();
    let bad = || {
        format!(
            "cannot read {id:?}: use an id from search (confluence:123, jira:ABC-1, jira-attachment:10001, bitbucket:PROJECT/repo/path, bitbucket-commits:PROJECT/repo, bitbucket-pr:PROJECT/repo/12, bitbucket-prs:PROJECT/repo, bitbucket-repos:PROJECT, backlog:KEY-1, backlog-wiki:123, sharepoint:/sites/name/library/file, smb:share/folder/file, …) or a link to the page"
        )
    };
    if id.starts_with("http://") || id.starts_with("https://") {
        return parse_link(id, cfg).ok_or_else(bad);
    }
    let (kind, rest) = id.split_once(':').ok_or_else(bad)?;
    let rest = rest.trim();
    let kind = kind.trim().to_ascii_lowercase();
    if kind.starts_with("backlog") {
        return backlog::parse(&kind, rest).map(Target::Backlog).ok_or_else(bad);
    }
    if kind.starts_with("bitbucket") {
        let (project, repo, what) = bitbucket::parse_id(&kind, rest).ok_or_else(bad)?;
        return Ok(Target::Bitbucket { project, repo, what });
    }
    let target = match kind.as_str() {
        "confluence" if !rest.is_empty() => Target::Confluence(rest.into()),
        "jira" if !rest.is_empty() => Target::Jira(rest.to_ascii_uppercase()),
        "jira-attachment" if !rest.is_empty() => Target::JiraAttachment(rest.into()),
        _ => return Err(bad()),
    };
    Ok(target)
}

/// A link to a Confluence page, a Jira issue, a Backlog item or a Bitbucket file, folder, branch
/// list, commit list, commit or pull request.
fn parse_link(link: &str, cfg: &config::Knowledge) -> Option<Target> {
    let url = url::Url::parse(link).ok()?;
    let under = |service: Service| {
        let base = &service.settings(cfg).url;
        link.starts_with(base.as_str()).then(|| link[base.len()..].split(['?', '#']).next().unwrap_or_default().to_string())
    };
    if let Some(path) = under(Service::Confluence) {
        // /x/<code>: the page id, base64-coded (Confluence's tiny links).
        if let Some(code) = path.strip_prefix("/x/") {
            return tiny_link(code.trim_matches('/')).map(|id| Target::Confluence(id.to_string()));
        }
        // /display/SPACE/Title, /display/SPACE/2026/11/16/Title (a blog post)
        if let Some(rest) = path.strip_prefix("/display/") {
            let decode = |s: &str| percent_encoding::percent_decode_str(&s.replace('+', " ")).decode_utf8_lossy().to_string();
            let parts: Vec<String> = rest.trim_matches('/').split('/').map(decode).collect();
            return match parts.as_slice() {
                [space, title] => Some(Target::ConfluenceTitle { space: space.clone(), title: title.clone(), day: None }),
                [space, y, m, d, title] if [y, m, d].iter().all(|n| n.chars().all(|c| c.is_ascii_digit())) => {
                    Some(Target::ConfluenceTitle { space: space.clone(), title: title.clone(), day: Some(format!("{y}-{m}-{d}")) })
                }
                _ => None,
            };
        }
        let page = url.query_pairs().find(|(k, _)| k == "pageId").map(|(_, v)| v.to_string());
        return page.or_else(|| {
            // .../pages/123/Title
            let path = under(Service::Confluence)?;
            let mut parts = path.split('/').skip_while(|p| *p != "pages").skip(1);
            parts.next().filter(|p| p.chars().all(|c| c.is_ascii_digit())).map(str::to_string)
        }).map(Target::Confluence);
    }
    if let Some(path) = under(Service::Jira) {
        let key = path.strip_prefix("/browse/")?.trim_matches('/');
        return (!key.is_empty()).then(|| Target::Jira(key.to_ascii_uppercase()));
    }
    if let Some(path) = under(Service::Backlog) {
        return backlog::parse_link(&path).map(Target::Backlog);
    }
    if let Some(path) = under(Service::Bitbucket) {
        let (project, repo, what) = bitbucket::parse_link(&path, &url)?;
        return Some(Target::Bitbucket { project, repo, what });
    }
    None
}

/// A tiny link's page id: the id's bytes (little-endian, trailing zeros left out) in base64, with
/// `-` for `/` and `_` for `+` (/x/_AO6D is page 213517304).
fn tiny_link(code: &str) -> Option<u64> {
    use base64::Engine;
    if code.is_empty() || code.len() > 11 {
        return None;
    }
    let mut padded: String = code.chars().map(|c| match c { '-' => '/', '_' => '+', c => c }).collect();
    while padded.len() < 11 {
        padded.push('A');
    }
    padded.push('=');
    let bytes = base64::engine::general_purpose::STANDARD.decode(padded).ok()?;
    Some(u64::from_le_bytes(bytes.get(..8)?.try_into().ok()?)).filter(|id| *id > 0)
}

/// What `read` is asked for.
#[derive(Debug, Clone, Copy)]
pub struct Asked<'a> {
    pub id: &'a str,
    /// Characters to skip.
    pub offset: usize,
    /// The file itself, saved on this computer, instead of its text.
    pub original: bool,
}

/// What `read` gives: the text, and the file that was saved for the client's own tools when the
/// text only says where that is.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub text: String,
    pub file: Option<Saved>,
}

/// Read `asked.id` from `asked.offset` (characters). `report` hears of the system it is read from
/// (also when the text comes from the cache: the window shows the client reading it).
/// "<id>!/<path>" reads a file in the zip file `<id>` (extract/archive.rs). A file that is handed
/// over as it is goes into `originals`.
pub async fn read(
    cfg: &config::Knowledge,
    files: &FileServer,
    sharepoint: &SharePoint,
    teams: &Teams,
    originals: &Originals,
    asked: Asked<'_>,
    report: Report<'_>,
) -> Result<Reading, String> {
    let full = asked.id.trim();
    let (id, entry) = split_archive(full);
    let archive = Archive { id: id.to_string(), entry: entry.map(str::to_string) };
    let handover = Arc::new(Handover::new(originals, asked.original));
    let reading = ARCHIVE.scope(archive, read_text(cfg, files, sharepoint, teams, id, entry, report));
    let text = HANDOVER.scope(handover.clone(), reading).await?;
    Ok(Reading { text: page(&text, asked.offset, full), file: handover.saved() })
}

/// The whole text of `id` (or of the file `entry` in it), from the cache when it is there.
async fn read_text(
    cfg: &config::Knowledge,
    files: &FileServer,
    sharepoint: &SharePoint,
    teams: &Teams,
    id: &str,
    entry: Option<&str>,
    report: Report<'_>,
) -> Result<Arc<String>, String> {
    // "share/folder/name" on the file server, which is read in its own way.
    if let Some(path) = smb::parse_id(id, &cfg.smb.server) {
        return file_server(&cfg.smb, files, &path, entry, report).await;
    }
    if let Some(target) = sharepoint::parse_id(id, &cfg.sharepoint) {
        return share_point(&cfg.sharepoint, sharepoint, &target, entry, report).await;
    }
    if let Some(target) = teams::parse_id(id) {
        return teams_messages(&cfg.teams, teams, &target, report).await;
    }
    let target = parse(id, cfg)?;
    let service = target.service();
    let settings = service.settings(cfg).clone();
    if settings.token.is_empty() {
        return Err(format!("{} is not connected: the user can connect it {}", service.label(), crate::connections_page()));
    }
    let mut talking = Talking::start(service, report);
    let key = format!("{}|{:?}|{entry:?}", settings.url, target);
    let text = match cached(&key) {
        Some(text) => text,
        None => {
            let text = Arc::new(fetch(&settings, &target).await?);
            remember(key, text.clone());
            text
        }
    };
    talking.done();
    Ok(text)
}

/// Messages of Teams: never kept with the other texts, the user may leave the chat out any time.
async fn teams_messages(cfg: &config::Teams, teams: &Teams, target: &teams::Target, report: Report<'_>) -> Result<Arc<String>, String> {
    if !cfg.enabled {
        return Err(format!("Teams is switched off: the user can switch it on in the diagram {}", crate::connections_page()));
    }
    let mut talking = Talking::start(Source::Teams, report);
    let text = teams.read(cfg, target).await?;
    talking.done();
    Ok(Arc::new(text))
}

/// A folder (listed anew every time) or a file (its text kept like the others') of the file server.
async fn file_server(cfg: &config::Smb, files: &FileServer, path: &str, entry: Option<&str>, report: Report<'_>) -> Result<Arc<String>, String> {
    if !cfg.enabled {
        return Err(format!(
            "the file server \\\\{} is switched off: the user can switch it on in the diagram {}",
            cfg.server,
            crate::connections_page()
        ));
    }
    let mut talking = Talking::start(Source::Smb, report);
    let key = format!("smb|{}|{path}|{entry:?}", cfg.server);
    if let Some(text) = cached(&key) {
        talking.done();
        return Ok(text);
    }
    let (text, keep) = files.read(path).await?;
    talking.done();
    let text = Arc::new(text);
    if keep {
        remember(key, text.clone());
    }
    Ok(text)
}

/// A file, folder, site, page or list item of SharePoint: a file's and a page's text is kept like
/// the others', a listing is asked for anew.
async fn share_point(
    cfg: &config::SharePoint,
    sharepoint: &SharePoint,
    target: &sharepoint::Target,
    entry: Option<&str>,
    report: Report<'_>,
) -> Result<Arc<String>, String> {
    if !cfg.connected {
        return Err(format!("SharePoint is not connected: the user can connect it {}", crate::connections_page()));
    }
    let mut talking = Talking::start(Source::SharePoint, report);
    let key = format!("sharepoint|{}|{target:?}|{entry:?}", cfg.url);
    if let Some(text) = cached(&key) {
        talking.done();
        return Ok(text);
    }
    let (text, keep) = sharepoint.read(cfg, target).await?;
    talking.done();
    let text = Arc::new(text);
    if keep {
        remember(key, text.clone());
    }
    Ok(text)
}

pub(super) fn size_text(bytes: u64) -> String {
    match bytes {
        b if b >= 1_048_576 => format!(", {:.1} MB", b as f64 / 1_048_576.0),
        b => format!(", {} KB", b.div_ceil(1024)),
    }
}

/// The part of `text` from `offset`, ending at a line break where one is near, with a note on
/// how to go on.
pub(super) fn page(text: &str, offset: usize, id: &str) -> String {
    let total = text.chars().count();
    if offset >= total && total > 0 {
        return format!("[Nothing more: {id} has {total} characters.]");
    }
    let mut taken: String = text.chars().skip(offset).take(PAGE_CHARS).collect();
    let mut count = taken.chars().count();
    if offset + count < total {
        // Cut at the last line break in the last quarter, if there is one.
        if let Some(cut) = taken.rfind('\n') {
            let kept = taken[..cut + 1].chars().count();
            if kept >= PAGE_CHARS * 3 / 4 {
                taken.truncate(cut + 1);
                count = kept;
            }
        }
    }
    let end = offset + count;
    let mut out = String::new();
    if offset > 0 {
        out.push_str(&format!("[Continued from character {offset} of {total}.]\n\n"));
    }
    out.push_str(&taken);
    if end < total {
        out.push_str(&format!("\n\n[Characters {offset}–{end} of {total}. Continue with read(id: \"{id}\", offset: {end}).]"));
    }
    out
}

/// A text that is kept: its key, when it was made, and the file that was saved where the text
/// only says so.
struct Kept {
    key: String,
    at: Instant,
    text: Arc<String>,
    file: Option<Saved>,
}

static CACHE: Mutex<Vec<Kept>> = Mutex::new(Vec::new());

/// The read in progress and its key among the kept texts: a file's text and the note of where
/// the file itself was saved are two things.
fn keyed(key: &str) -> (Option<Arc<Handover>>, String) {
    let handover = HANDOVER.try_with(Clone::clone).ok();
    let original = handover.as_ref().is_some_and(|handover| handover.wanted && handover.open());
    (handover, if original { format!("{key}|original") } else { key.to_string() })
}

fn cached(key: &str) -> Option<Arc<String>> {
    let (handover, key) = keyed(key);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    // A note of a file that is not there any more (a day has passed) is of no use.
    cache.retain(|kept| kept.at.elapsed() < CACHE_FOR && kept.file.as_ref().is_none_or(|file| file.path.exists()));
    let kept = cache.iter().find(|kept| kept.key == key)?;
    if let Some(handover) = handover {
        handover.set(kept.file.clone());
    }
    Some(kept.text.clone())
}

fn remember(key: String, text: Arc<String>) {
    let (handover, key) = keyed(&key);
    let file = handover.and_then(|handover| handover.saved());
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache.retain(|kept| kept.key != key);
    if cache.len() >= CACHE_ENTRIES {
        cache.remove(0);
    }
    cache.push(Kept { key, at: Instant::now(), text, file });
}

#[cfg(test)]
mod tests;
