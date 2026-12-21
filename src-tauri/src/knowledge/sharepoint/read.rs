//! Reading SharePoint: a file's text, what is in a folder, a library or a site, a page (page.rs).
//!
//! Files and folders are asked for through the shares API (`/_api/v2.0/shares/u!<address>`),
//! which takes any address of a thing, also a sharing link and a OneDrive address, with the main
//! address's session, and gives a download link that needs no session. What it does not know (a
//! site, a folder that is not in a library) is asked of the site's own API.

use base64::Engine;
use serde_json::Value;

use super::{day, page, quoted, Failure, Place, SharePoint, AGENT};
use crate::config;
use crate::knowledge::extract::{body_of, convert, MAX_DOWNLOAD};
use crate::knowledge::http;
use crate::knowledge::read::size_text;
use crate::net::ThroughProxy;

/// Entries listed for a folder.
const MAX_LISTED: usize = 1000;

/// What an id or a link names.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::knowledge) enum Target {
    /// A file, a folder, a library, a page or a site.
    Place(Place),
    /// An item of a list: the list's folder and the item's number.
    ListItem { list: Place, id: u64 },
    /// A sharing link, which only SharePoint can resolve.
    Share(String),
    /// An Office file as the browser shows it (…/_layouts/15/Doc.aspx?sourcedoc={id}): the site's
    /// address and the file's id.
    Document { web: String, id: String },
}

/// What `id` names on SharePoint: `sharepoint:<path>`, or a link to SharePoint's address or
/// OneDrive's (None: it is something else's id).
pub(in crate::knowledge) fn parse_id(id: &str, cfg: &config::SharePoint) -> Option<Target> {
    let id = id.trim();
    let rest = match id.get(..11) {
        Some(prefix) if prefix.eq_ignore_ascii_case("sharepoint:") => id[11..].trim(),
        _ if id.starts_with("https://") || id.starts_with("http://") => return link_target(cfg, &url::Url::parse(id).ok()?),
        _ => return None,
    };
    if rest.starts_with("https://") || rest.starts_with("http://") {
        return link_target(cfg, &url::Url::parse(rest).ok()?);
    }
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    if crate::knowledge::dotted(path) {
        return None; // no path of SharePoint's: it would lead out of the place it names
    }
    let place = Place::of(cfg, path);
    let number = query.split('&').find_map(|pair| pair.split_once('=').filter(|(key, _)| key.eq_ignore_ascii_case("id"))?.1.parse().ok());
    Some(list_item(&place, number).unwrap_or(Target::Place(place)))
}

/// An item of a list, as the search names it: "/sites/a/Lists/b/12_.000" (the item's own name in
/// its list), or the list's form page with the item's number, "/sites/a/Lists/b/DispForm.aspx?ID=12".
fn list_item(place: &Place, number: Option<u64>) -> Option<Target> {
    let named = place.name().strip_suffix("_.000").and_then(|number| number.parse().ok());
    let id = named.or(number.filter(|_| place.name().eq_ignore_ascii_case("DispForm.aspx")))?;
    Some(Target::ListItem { list: place.parent(), id })
}

/// A link as people copy it: the thing's own address, a sharing link, the browser's address of an
/// open Office file, of a folder in a library's view or in OneDrive, or of a list item.
fn link_target(cfg: &config::SharePoint, link: &url::Url) -> Option<Target> {
    let place = Place::of_link(cfg, link)?;
    let param = |name: &str| link.query_pairs().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.into_owned());
    // /:x:/r/sites/a/Shared Documents/b.xlsx carries the path; /:x:/s/a/Eabc… is a token.
    if let Some(rest) = place.path.strip_prefix("/:") {
        let mut parts = rest.splitn(3, '/');
        let (_, how, below) = (parts.next()?, parts.next()?, parts.next().unwrap_or_default());
        return Some(match how {
            "r" => Target::Place(Place::of(cfg, below)),
            _ => Target::Share(link.as_str().split('#').next().unwrap_or_default().to_string()),
        });
    }
    let lower = place.path.to_ascii_lowercase();
    if let Some(at) = lower.find("/_layouts/") {
        return match param("sourcedoc") {
            Some(id) if lower.ends_with("/doc.aspx") => {
                let web = Place { host: place.host.clone(), path: place.path[..at].to_string() };
                Some(Target::Document { web: web.url(), id: id.trim_matches(['{', '}']).to_string() })
            }
            // OneDrive's folder view: …/_layouts/15/onedrive.aspx?id=/personal/…
            _ => param("id").filter(|path| path.starts_with('/')).map(|path| Target::Place(Place::of(cfg, &path))),
        };
    }
    if lower.ends_with(".aspx") {
        // A library's view of one of its folders.
        if let Some(path) = param("id").or_else(|| param("RootFolder")).filter(|path| path.starts_with('/')) {
            return Some(Target::Place(Place::of(cfg, &path)));
        }
    }
    let number = param("ID").and_then(|id| id.parse().ok());
    Some(list_item(&place, number).unwrap_or(Target::Place(place)))
}

/// "u!" and the address in URL-safe base64: how the shares API is given an address.
fn share_id(link: &str) -> String {
    format!("u!{}", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(link))
}

impl SharePoint {
    /// What `target` holds, as text. The bool: the text may be kept for reading on (a file's or a
    /// page's; a listing is asked for anew every time).
    pub(in crate::knowledge) async fn read(&self, cfg: &config::SharePoint, target: &Target) -> Result<(String, bool), String> {
        match target {
            Target::ListItem { list, id } => Ok((page::list_item(self, cfg, list, *id).await?, true)),
            Target::Share(link) => self.drive_item(cfg, link, None).await,
            Target::Document { web, id } => {
                let file = self.json(cfg, &format!("{web}/_api/web/GetFileById({})?$select=ServerRelativeUrl", quoted(id))).await?;
                let path = file["ServerRelativeUrl"].as_str().ok_or("SharePoint did not say where the file is")?;
                self.place(cfg, &Place::of(cfg, path)).await
            }
            Target::Place(place) => self.place(cfg, place).await,
        }
    }

    async fn place(&self, cfg: &config::SharePoint, place: &Place) -> Result<(String, bool), String> {
        let lower = place.path.to_ascii_lowercase();
        if !lower.ends_with(".aspx") {
            return self.drive_item(cfg, &place.url(), Some(place)).await;
        }
        // A library's view (…/Forms/AllItems.aspx) stands for the library.
        match lower.rfind("/forms/") {
            Some(at) if !lower[at + 7..].contains('/') => {
                let library = Place { host: place.host.clone(), path: place.path[..at].to_string() };
                self.drive_item(cfg, &library.url(), Some(&library)).await
            }
            _ => Ok((page::read(self, cfg, place).await?, true)),
        }
    }

    /// The file or folder at `link` (`place`: where that is, when the link says it).
    async fn drive_item(&self, cfg: &config::SharePoint, link: &str, place: Option<&Place>) -> Result<(String, bool), String> {
        let api = format!("{}/_api/v2.0/shares/{}/driveItem", cfg.url, share_id(link));
        let item = match (self.json(cfg, &api).await, place) {
            (Ok(item), _) => item,
            // Not in a library: a site, or a folder of another kind.
            (Err(e), Some(place)) if e.absent() => return self.other(cfg, place).await,
            (Err(e), _) => return Err(e.into()),
        };
        let is_folder = item["folder"].is_object();
        // Where a sharing link leads: a folder's address is its own (a file's may be the viewer's).
        let shared = || item["webUrl"].as_str().and_then(|link| url::Url::parse(link).ok()).and_then(|link| Place::of_link(cfg, &link));
        let place = place.cloned().or_else(|| shared().filter(|_| is_folder));
        if is_folder {
            let children = self.json(cfg, &format!("{api}/children?$top={MAX_LISTED}&$select=name,size,folder,file,lastModifiedDateTime")).await?;
            return Ok((folder(&item, &children, place.as_ref()), false));
        }
        let name = item["name"].as_str().unwrap_or("file").to_string();
        let size = item["size"].as_u64().unwrap_or(0);
        if size > MAX_DOWNLOAD as u64 {
            return Err(format!("{name} is too big to read ({} MB)", size / 1_048_576));
        }
        // The download link carries its own permission; without one, the file's address and the session.
        let (bytes, mime) = match (item["@content.downloadUrl"].as_str(), &place) {
            (Some(download), _) => download_free(download).await?,
            (None, Some(place)) => {
                let response = self.send(cfg, || http().get(place.url())).await?;
                if !response.status().is_success() {
                    return Err(Failure::Status(response.status().as_u16(), String::new()).into());
                }
                body_of("SharePoint", response).await?
            }
            (None, None) => return Err(format!("SharePoint gave no download link for {name}")),
        };
        let text = convert(name.clone(), mime, bytes).await?;
        let (modified, by) = (day(&item["lastModifiedDateTime"]), item["lastModifiedBy"]["user"]["displayName"].as_str().unwrap_or_default());
        let by = if by.is_empty() { String::new() } else { format!(" by {by}") };
        let (path, link) = match &place {
            Some(place) => (place.id(), place.url()),
            None => (format!("shared file {name}"), item["webUrl"].as_str().unwrap_or_default().to_string()),
        };
        Ok((format!("# {name}\nPath: {path}{} · modified {modified}{by}\nLink: {link}\n\n{text}", size_text(size)), true))
    }

    /// What is at `place` when it is nothing of a library: a site (its libraries and the sites
    /// under it), or a folder the site's own API lists.
    async fn other(&self, cfg: &config::SharePoint, place: &Place) -> Result<(String, bool), String> {
        let address = self.site_of(cfg, place).await?;
        if !address.eq_ignore_ascii_case(&place.url()) {
            let select = "Name,Exists,Folders/Name,Folders/ItemCount,Files/Name,Files/Length,Files/TimeLastModified";
            let api = format!("{address}/_api/web/GetFolderByServerRelativePath(decodedurl={})?$expand=Folders,Files&$select={select}", quoted(&place.path));
            let listed = self.json(cfg, &api).await?;
            // A folder that is not there is answered too, as an empty one that does not exist.
            if listed["Exists"] == false {
                return Err(Failure::Status(404, String::new()).into());
            }
            return Ok((plain_folder(&listed, place), false));
        }
        let web = self.json(cfg, &format!("{address}/_api/web?$select=Title,Description")).await?;
        let mut text = format!("# {}\nSharePoint site", web["Title"].as_str().unwrap_or(place.name()));
        if let Some(description) = web["Description"].as_str().filter(|d| !d.trim().is_empty()) {
            text.push_str(&format!(" · {}", description.trim()));
        }
        text.push_str(&format!("\nLink: {}\n", place.url()));
        if let Ok(drives) = self.json(cfg, &format!("{address}/_api/v2.0/drives?$select=name,webUrl")).await {
            text.push_str("\n## Libraries\n");
            for drive in drives["value"].as_array().into_iter().flatten() {
                let library = drive["webUrl"].as_str().and_then(|link| url::Url::parse(link).ok()).and_then(|link| Place::of_link(cfg, &link));
                if let Some(library) = library {
                    text.push_str(&format!("- [library] {} — {}\n", library.id(), drive["name"].as_str().unwrap_or_default()));
                }
            }
        }
        text.push_str(&format!("- [pages] {}\n", place.child("SitePages").id()));
        if let Ok(webs) = self.json(cfg, &format!("{address}/_api/web/webs?$select=Title,ServerRelativeUrl")).await {
            let webs = webs["value"].as_array().map(Vec::as_slice).unwrap_or_default();
            if !webs.is_empty() {
                text.push_str("\n## Sites under it\n");
            }
            for sub in webs {
                let below = Place::of(cfg, sub["ServerRelativeUrl"].as_str().unwrap_or_default());
                text.push_str(&format!("- [site] {} — {}\n", below.id(), sub["Title"].as_str().unwrap_or_default()));
            }
        }
        Ok((text, false))
    }
}

/// A download link's bytes and content type. It carries its own permission: no session is sent,
/// and where it leads is followed.
async fn download_free(link: &str) -> Result<(Vec<u8>, Option<String>), String> {
    let mut link = url::Url::parse(link).map_err(|e| format!("bad download link ({e})"))?;
    for _ in 0..4 {
        let response = http().get(link.clone()).header(reqwest::header::USER_AGENT, AGENT).send_through_proxy().await.map_err(|e| super::unreached(e).to_string())?;
        let status = response.status();
        if status.is_redirection() {
            let next = response.headers().get("location").and_then(|v| v.to_str().ok()).and_then(|to| link.join(to).ok());
            link = next.ok_or("SharePoint sent the download nowhere")?;
            continue;
        }
        if !status.is_success() {
            return Err(format!("SharePoint answered {} to the download", status.as_u16()));
        }
        return body_of("SharePoint", response).await;
    }
    Err("too many redirects".into())
}

/// A library folder's listing: folders first, each entry with its id.
fn folder(item: &Value, children: &Value, place: Option<&Place>) -> String {
    let entries = children["value"].as_array().map(Vec::as_slice).unwrap_or_default();
    let (folders, files): (Vec<&Value>, Vec<&Value>) = entries.iter().partition(|entry| entry["folder"].is_object());
    // A library itself is called "root": its place has its name.
    let name = place.map(Place::name).or(item["name"].as_str()).unwrap_or_default();
    let mut text = format!("# {name} — {} folder(s), {} file(s)\n", folders.len(), files.len());
    if let Some(place) = place {
        text.push_str(&format!("Path: {}\nLink: {}\n", place.id(), place.url()));
    }
    text.push('\n');
    // Without the folder's place (a sharing link's), the names alone.
    let id = |name: &str| place.map_or_else(|| name.to_string(), |place| place.child(name).id());
    for entry in folders {
        let count = entry["folder"]["childCount"].as_u64().map(|n| format!(" ({n} inside)")).unwrap_or_default();
        text.push_str(&format!("- [folder] {}{count}\n", id(entry["name"].as_str().unwrap_or_default())));
    }
    for entry in files {
        let size = entry["size"].as_u64().map(size_text).unwrap_or_default();
        text.push_str(&format!("- {}{size} · {}\n", id(entry["name"].as_str().unwrap_or_default()), day(&entry["lastModifiedDateTime"])));
    }
    if children["@odata.nextLink"].is_string() {
        text.push_str(&format!("\n(Only the first {MAX_LISTED} are listed: search for a name with path:\"{}\" to find the others.)\n", place.map(Place::url).unwrap_or_default()));
    }
    text
}

/// The same for a folder that is in no library (the site's own API: `Folders` and `Files`).
fn plain_folder(listed: &Value, place: &Place) -> String {
    let list = |key: &str| listed[key].as_array().map(Vec::as_slice).unwrap_or_default();
    // "Forms" holds a library's views.
    let folders: Vec<&Value> = list("Folders").iter().filter(|f| f["Name"] != "Forms").collect();
    let files = list("Files");
    let mut text = format!("# {} — {} folder(s), {} file(s)\nPath: {}\nLink: {}\n\n", place.name(), folders.len(), files.len(), place.id(), place.url());
    for entry in folders.iter().take(MAX_LISTED) {
        let count = entry["ItemCount"].as_u64().map(|n| format!(" ({n} inside)")).unwrap_or_default();
        text.push_str(&format!("- [folder] {}{count}\n", place.child(entry["Name"].as_str().unwrap_or_default()).id()));
    }
    for entry in files.iter().take(MAX_LISTED) {
        let size = entry["Length"].as_str().and_then(|n| n.parse().ok()).or(entry["Length"].as_u64()).map(size_text).unwrap_or_default();
        text.push_str(&format!("- {}{size} · {}\n", place.child(entry["Name"].as_str().unwrap_or_default()).id(), day(&entry["TimeLastModified"])));
    }
    text
}

