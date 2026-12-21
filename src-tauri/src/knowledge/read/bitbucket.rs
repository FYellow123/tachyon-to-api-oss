//! Bitbucket in `read`: a file or folder on any branch, tag or commit (`?at=`), a repository's
//! branches and tags, its commits (on a branch, touching a path), one commit and one pull request
//! with their changes, the pull requests of a repository, what one branch has that another has
//! not, and the repositories of a project or of all. Bitbucket's code search covers the default
//! branches only: this is how the model gets at history, other branches and pull requests.
//!
//! Ids: `bitbucket:P/repo/path[?at=REF]`, `bitbucket-branches:P/repo`, `bitbucket-tags:P/repo`,
//! `bitbucket-commits:P/repo[/path][?at=REF]`, `bitbucket-commit:P/repo/ID`, `bitbucket-pr:P/repo/N`,
//! `bitbucket-prs:P/repo[?state=…&q=…]`, `bitbucket-compare:P/repo?from=A&to=B`,
//! `bitbucket-repos:[P]` (also `bitbucket:P`); and the web links of the same pages.

use serde_json::Value;

use super::fetch::download;
use crate::config;
use crate::knowledge::extract::{convert, is_plain_text, numbered};
use crate::knowledge::search::{clip, get_json, squash};
use crate::knowledge::{encode, encode_path, originals, Service};

/// Files listed for a folder, branches for a repository.
const MAX_FILES: usize = 1000;
const MAX_BRANCHES: usize = 1000;
const MAX_REPOS: usize = 1000;
const MAX_PULL_REQUESTS: usize = 100;
/// Commits listed for a branch or a pull request.
const MAX_COMMITS: usize = 300;
/// Changed files listed for a commit or a pull request.
const MAX_CHANGES: usize = 1000;
/// Requests for one list (Bitbucket may give fewer per page than asked).
const MAX_PAGES: usize = 20;
const COMMIT_MESSAGE_CHARS: usize = 1000;
const BRANCH_METADATA: &str = "com.atlassian.bitbucket.server.bitbucket-branch:latest-commit-metadata";

#[derive(Debug, Clone, PartialEq)]
pub(super) enum What {
    /// A file, or a folder (its files). `at`: a branch, tag or commit (None: the default branch).
    Path { path: String, at: Option<String> },
    Branches,
    Tags,
    /// Newest first, from `at` (None: the default branch); only those touching `path` when given.
    Commits { path: String, at: Option<String> },
    Commit(String),
    PullRequest(u64),
    /// Newest first; `state` OPEN, MERGED, DECLINED or ALL; `filter`: words in the title or description.
    PullRequests { state: String, filter: Option<String> },
    /// What `from` has that `to` has not: commits, changed files, diff.
    Compare { from: String, to: String },
    /// The repositories of the project (the empty project: of all projects).
    Repos,
}

/// `kind:rest` of an id (kind in lower case): the project, the repository and what in it. The
/// repository is empty for `Repos`, and so is the project for all of them.
pub(super) fn parse_id(kind: &str, rest: &str) -> Option<(String, String, What)> {
    let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
    let pairs: Vec<(String, String)> = query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), decode(v.trim())))
        .filter(|(_, v)| !v.is_empty())
        .collect();
    let get = |name: &str| pairs.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    let mut parts = rest.trim().trim_matches('/').splitn(3, '/');
    let project = parts.next().unwrap_or_default().to_string();
    let repo = parts.next().unwrap_or_default().to_string();
    let tail = parts.next().unwrap_or_default().trim_matches('/').to_string();
    if kind == "bitbucket-repos" {
        return repo.is_empty().then_some((project, String::new(), What::Repos));
    }
    // bitbucket:PROJECT, the project alone: its repositories.
    if kind == "bitbucket" && repo.is_empty() && !project.is_empty() {
        return Some((project, String::new(), What::Repos));
    }
    if project.is_empty() || repo.is_empty() {
        return None;
    }
    let what = match kind {
        "bitbucket" => What::Path { path: tail, at: get("at") },
        "bitbucket-branches" if tail.is_empty() => What::Branches,
        "bitbucket-tags" if tail.is_empty() => What::Tags,
        "bitbucket-commits" => What::Commits { path: tail, at: get("at") },
        "bitbucket-commit" if is_commit(&tail) => What::Commit(tail),
        "bitbucket-pr" => What::PullRequest(tail.trim_start_matches('#').parse().ok()?),
        "bitbucket-prs" if tail.is_empty() => What::PullRequests { state: pr_state(get("state").as_deref())?, filter: get("q") },
        "bitbucket-compare" if tail.is_empty() => What::Compare { from: get("from")?, to: get("to")? },
        _ => return None,
    };
    Some((project, repo, what))
}

/// OPEN, MERGED, DECLINED or ALL (the default).
fn pr_state(state: Option<&str>) -> Option<String> {
    let state = state.unwrap_or("all").to_ascii_uppercase();
    ["OPEN", "MERGED", "DECLINED", "ALL"].contains(&state.as_str()).then_some(state)
}

/// A web link's path below Bitbucket's address (no query): /projects, /projects/P,
/// /projects/P/repos/r/browse/path, …/branches, …/commits, …/commits/ID, …/pull-requests[/N[/…]],
/// …/compare/commits; /users/<name>/repos/r/… for personal repositories (project ~NAME). `?at=`
/// (files), `?until=` (commits), `?state=` (pull requests) and `sourceBranch` / `targetBranch`
/// (compare) come from `link`'s query.
pub(super) fn parse_link(path: &str, link: &url::Url) -> Option<(String, String, What)> {
    let path = path.trim_end_matches('/');
    if path == "/projects" || path == "/repos" {
        return Some((String::new(), String::new(), What::Repos));
    }
    let (project, rest) = if let Some(rest) = path.strip_prefix("/projects/") {
        let (project, rest) = rest.split_once('/').unwrap_or((rest, ""));
        (decode(project), rest)
    } else {
        let rest = path.strip_prefix("/users/")?;
        let (user, rest) = rest.split_once('/').unwrap_or((rest, ""));
        (format!("~{}", decode(user).to_uppercase()), rest)
    };
    let Some(rest) = rest.strip_prefix("repos/").filter(|r| !r.is_empty()) else {
        // The project's (or the user's) page: its repositories.
        return matches!(rest, "" | "repos").then_some((project, String::new(), What::Repos));
    };
    let (repo, rest) = rest.split_once('/').unwrap_or((rest, ""));
    let rest = rest.trim_matches('/');
    let (section, tail) = rest.split_once('/').unwrap_or((rest, ""));
    let tail = decode(tail.trim_matches('/'));
    let query = |name: &str| link.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned()).filter(|v| !v.is_empty());
    let what = match section {
        "" | "browse" => What::Path { path: tail, at: query("at") },
        "branches" => What::Branches,
        "commits" if tail.is_empty() => What::Commits { path: String::new(), at: query("until") },
        "commits" => What::Commit(tail.split('/').next().filter(|id| is_commit(id))?.to_string()),
        "pull-requests" if tail.is_empty() => What::PullRequests { state: pr_state(query("state").as_deref())?, filter: None },
        "pull-requests" => What::PullRequest(tail.split('/').next()?.parse().ok()?),
        "compare" => What::Compare { from: query("sourceBranch")?, to: query("targetBranch")? },
        _ => return None,
    };
    Some((project, decode(repo), what))
}

fn decode(text: &str) -> String {
    percent_encoding::percent_decode_str(text).decode_utf8_lossy().to_string()
}

fn is_commit(id: &str) -> bool {
    (4..=40).contains(&id.len()) && id.chars().all(|c| c.is_ascii_hexdigit())
}

/// One repository on one Bitbucket.
struct Repo<'a> {
    settings: &'a config::SourceSettings,
    /// "P/repo", as ids and titles write it.
    name: String,
    /// The REST address of the repository.
    api: String,
    /// The web address of the repository.
    web: String,
}

impl Repo<'_> {
    async fn get(&self, rest: &str) -> Result<Value, String> {
        get_json(Service::Bitbucket, self.settings, &format!("{}/{rest}", self.api)).await
    }

    /// Up to `max` values of a paged list (`rest` without start / limit); true: there are more.
    async fn list(&self, rest: &str, max: usize) -> Result<(Vec<Value>, bool), String> {
        let joint = if rest.contains('?') { '&' } else { '?' };
        let mut values: Vec<Value> = Vec::new();
        let mut start = 0;
        for _ in 0..MAX_PAGES {
            let page = self.get(&format!("{rest}{joint}start={start}&limit={}", max - values.len())).await?;
            values.extend(page["values"].as_array().into_iter().flatten().cloned());
            let last = page["isLastPage"] != false;
            if values.len() >= max || last {
                values.truncate(max);
                return Ok((values, !last));
            }
            match page["nextPageStart"].as_u64() {
                Some(next) if next > start => start = next,
                _ => return Ok((values, true)),
            }
        }
        Ok((values, true))
    }
}

pub(super) async fn fetch(settings: &config::SourceSettings, project: &str, repo: &str, what: &What) -> Result<String, String> {
    let repo = Repo {
        settings,
        name: format!("{project}/{repo}"),
        api: format!("{}/rest/api/1.0/projects/{}/repos/{}", settings.url, encode(project), encode(repo)),
        web: format!("{}/projects/{project}/repos/{repo}", settings.url),
    };
    let (result, refs) = match what {
        What::Path { path, at } => (file_or_folder(&repo, path, at.as_deref()).await, at.iter().cloned().collect::<Vec<_>>()),
        What::Commits { path, at } => (commits(&repo, path, at.as_deref()).await, at.iter().cloned().collect()),
        What::Compare { from, to } => (compare(&repo, from, to).await, vec![from.clone(), to.clone()]),
        What::Branches => return branches(&repo).await,
        What::Tags => return tags(&repo).await,
        What::Commit(id) => return commit(&repo, id).await,
        What::PullRequest(number) => return pull_request(&repo, *number).await,
        What::PullRequests { state, filter } => return pull_requests(&repo, state, filter.as_deref()).await,
        What::Repos => return repositories(settings, project).await,
    };
    // A branch that is not there is a plain 404 too: models guess names such as "develop".
    match result {
        Err(error) if error.starts_with("not found") && !refs.is_empty() => {
            let refs = refs.iter().map(|r| format!("{r:?}")).collect::<Vec<_>>().join(" or ");
            Err(format!(
                "{error}: no such path, or no branch, tag or commit {refs} (the branches: bitbucket-branches:{}, the tags: bitbucket-tags:{})",
                repo.name, repo.name
            ))
        }
        result => result,
    }
}

/// What raw/ answers for a folder: `git ls-tree` lines ("040000 tree <id>\tname"), not a 404.
fn is_tree_listing(bytes: &[u8]) -> bool {
    let line = bytes.split(|b| *b == b'\n').next().unwrap_or_default();
    let Some((entry, _name)) = std::str::from_utf8(line).ok().and_then(|line| line.split_once('\t')) else {
        return false;
    };
    match entry.split(' ').collect::<Vec<_>>().as_slice() {
        [mode, kind, id] => {
            mode.len() == 6
                && mode.bytes().all(|b| (b'0'..=b'7').contains(&b))
                && matches!(*kind, "blob" | "tree" | "commit")
                && id.len() == 40
                && id.bytes().all(|b| b.is_ascii_hexdigit())
        }
        _ => false,
    }
}

async fn file_or_folder(repo: &Repo<'_>, path: &str, at: Option<&str>) -> Result<String, String> {
    let at_query = at.map(|at| format!("at={}", encode(at)));
    let after = |joint: char| at_query.as_ref().map(|q| format!("{joint}{q}")).unwrap_or_default();
    let link = format!("{}/browse/{path}{}", repo.web, after('?'));
    let (on, id_at) = match at {
        Some(at) => (format!(" (at {at})"), format!("?at={at}")),
        None => (String::new(), String::new()),
    };
    if !path.is_empty() {
        // No such file, or a folder's tree: list the folder.
        let url = format!("{}/raw/{}{}", repo.api, encode_path(path), after('?'));
        let file = download(Service::Bitbucket, repo.settings, &url).await?.filter(|(bytes, _)| !is_tree_listing(bytes));
        if let Some((bytes, mime)) = file {
            let name = path.rsplit('/').next().unwrap_or(path).to_string();
            // The file itself, when that is asked for: the note of it is no code.
            let code = is_plain_text(&name, mime.as_deref(), &bytes) && !originals::wanted();
            let text = convert(name, mime, bytes).await?;
            let text = if code { numbered(&text) } else { text };
            return Ok(format!("# {}: {path}{on}\nLink: {link}\n\n{text}", repo.name));
        }
    }
    let files = if path.is_empty() { "files".to_string() } else { format!("files/{}", encode_path(path)) };
    let listing = repo.get(&format!("{files}?limit={MAX_FILES}{}", after('&'))).await?;
    let files: Vec<&str> = listing["values"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let mut text = format!("# {}/{path}{on} — {} file(s)\nLink: {link}\n\n", repo.name, files.len());
    for file in &files {
        let full = if path.is_empty() { file.to_string() } else { format!("{}/{file}", path.trim_matches('/')) };
        text.push_str(&format!("- bitbucket:{}/{full}{id_at}\n", repo.name));
    }
    if listing["isLastPage"] == false {
        text.push_str(&format!("\n(Only the first {MAX_FILES} files are listed: read a subfolder for the rest.)\n"));
    }
    Ok(text)
}

async fn branches(repo: &Repo<'_>) -> Result<String, String> {
    let (list, more) = repo.list("branches?orderBy=MODIFICATION&details=true", MAX_BRANCHES).await?;
    let name = &repo.name;
    let mut text = format!(
        "# {name} — {} branch(es), most recently changed first\nLink: {}/branches\n\
         Files of a branch: bitbucket:{name}/<path>?at=<branch>. Its commits: bitbucket-commits:{name}[/<path>]?at=<branch>.\n\n",
        list.len(),
        repo.web
    );
    for branch in &list {
        text.push_str(&format!("- {}", branch["displayId"].as_str().unwrap_or_default()));
        if branch["isDefault"] == true {
            text.push_str(" (default)");
        }
        let latest = &branch["metadata"][BRANCH_METADATA];
        if latest.is_object() {
            let message = latest["message"].as_str().unwrap_or_default().lines().next().unwrap_or_default();
            text.push_str(&format!(" — {} {}: {}", when(&latest["authorTimestamp"]), person(&latest["author"]), clip(message, 120)));
        } else if let Some(id) = branch["latestCommit"].as_str() {
            text.push_str(&format!(" — latest commit {}", short(id)));
        }
        text.push('\n');
    }
    if more {
        text.push_str(&format!("\n(Only the {MAX_BRANCHES} most recently changed branches are listed.)\n"));
    }
    Ok(text)
}

async fn commits(repo: &Repo<'_>, path: &str, at: Option<&str>) -> Result<String, String> {
    let mut rest = "commits?merges=include".to_string();
    if let Some(at) = at {
        rest.push_str(&format!("&until={}", encode(at)));
    }
    if !path.is_empty() {
        rest.push_str(&format!("&path={}", encode(path)));
    }
    let (list, more) = repo.list(&rest, MAX_COMMITS).await?;
    let name = &repo.name;
    let link = match at {
        Some(at) => format!("{}/commits?until={}", repo.web, encode(at)),
        None => format!("{}/commits", repo.web),
    };
    let mut text = format!(
        "# {name} — {} commit(s) on {}{}, newest first\nLink: {link}\nEach commit's changes: read its bitbucket-commit id.\n\n",
        list.len(),
        at.unwrap_or("the default branch"),
        if path.is_empty() { String::new() } else { format!(" that touch {path}") },
    );
    for c in &list {
        text.push_str(&commit_entry(name, c));
    }
    if more {
        let older = list.last().and_then(|c| c["parents"][0]["id"].as_str());
        text.push_str(&format!("\n(Only the newest {MAX_COMMITS} are listed."));
        if let Some(older) = older {
            let path = if path.is_empty() { String::new() } else { format!("/{path}") };
            text.push_str(&format!(" Older ones: read bitbucket-commits:{name}{path}?at={older}."));
        }
        text.push_str(")\n");
    }
    Ok(text)
}

async fn commit(repo: &Repo<'_>, id: &str) -> Result<String, String> {
    let c = repo.get(&format!("commits/{}", encode(id))).await?;
    let id = c["id"].as_str().unwrap_or(id).to_string();
    let name = &repo.name;
    let mut text = format!("# {name} commit {id}\n");
    text.push_str(&format!("Author: {} {}\n", person(&c["author"]), when(&c["authorTimestamp"])));
    if c["committer"]["name"] != c["author"]["name"] {
        text.push_str(&format!("Committer: {} {}\n", person(&c["committer"]), when(&c["committerTimestamp"])));
    }
    let parents: Vec<String> = c["parents"].as_array().into_iter().flatten().filter_map(|p| p["id"].as_str()).map(|p| format!("bitbucket-commit:{name}/{p}")).collect();
    if !parents.is_empty() {
        text.push_str(&format!("Parents: {}\n", parents.join(", ")));
    }
    // Which pull requests brought it in: a plus, not every Bitbucket answers it.
    if let Ok((prs, _)) = repo.list(&format!("commits/{}/pull-requests", encode(&id)), 25).await {
        for pr in &prs {
            text.push_str(&format!("Pull request: {}\n", pr_entry(name, pr)));
        }
    }
    text.push_str(&format!("Link: {}/commits/{id}\n", repo.web));
    text.push_str(&format!("\n## Message\n{}\n", c["message"].as_str().unwrap_or_default().trim_end()));
    let (changes, more) = repo.list(&format!("commits/{}/changes", encode(&id)), MAX_CHANGES).await?;
    text.push_str(&changes_text(&changes, more));
    let diff = repo.get(&format!("commits/{}/diff?contextLines=3&withComments=false", encode(&id))).await?;
    text.push_str(&format!("\n## Diff\n{}", diff_text(&diff)));
    Ok(text)
}

async fn pull_request(repo: &Repo<'_>, number: u64) -> Result<String, String> {
    let pr = repo.get(&format!("pull-requests/{number}")).await?;
    let name = &repo.name;
    let mut text = format!("# {name} pull request #{number}: {}\n", pr["title"].as_str().unwrap_or_default());
    text.push_str(&format!("State: {} · Author: {}\n", pr["state"].as_str().unwrap_or_default(), person(&pr["author"]["user"])));
    text.push_str(&format!("Created: {} · Updated: {}", when(&pr["createdDate"]), when(&pr["updatedDate"])));
    if pr["closedDate"].is_u64() {
        text.push_str(&format!(" · Closed: {}", when(&pr["closedDate"])));
    }
    text.push('\n');
    text.push_str(&format!(
        "Branches: {} → {}\n",
        pr["fromRef"]["displayId"].as_str().unwrap_or_default(),
        pr["toRef"]["displayId"].as_str().unwrap_or_default()
    ));
    let reviewers: Vec<String> = pr["reviewers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| format!("{} ({})", person(&r["user"]), r["status"].as_str().unwrap_or("UNAPPROVED")))
        .collect();
    if !reviewers.is_empty() {
        text.push_str(&format!("Reviewers: {}\n", reviewers.join(", ")));
    }
    if let Some(merge) = pr["properties"]["mergeCommit"]["id"].as_str() {
        text.push_str(&format!("Merge commit: bitbucket-commit:{name}/{merge}\n"));
    }
    text.push_str(&format!("Link: {}/pull-requests/{number}\n", repo.web));
    let description = pr["description"].as_str().unwrap_or_default().trim();
    if !description.is_empty() {
        text.push_str(&format!("\n## Description\n{description}\n"));
    }
    let (commits, more) = repo.list(&format!("pull-requests/{number}/commits"), MAX_COMMITS).await?;
    text.push_str(&format!("\n## Commits ({}{})\n", commits.len(), if more { "+" } else { "" }));
    for c in &commits {
        text.push_str(&commit_entry(name, c));
    }
    let (changes, more) = repo.list(&format!("pull-requests/{number}/changes"), MAX_CHANGES).await?;
    text.push_str(&changes_text(&changes, more));
    let diff = repo.get(&format!("pull-requests/{number}/diff?contextLines=3&withComments=false")).await?;
    text.push_str(&format!("\n## Diff\n{}", diff_text(&diff)));
    Ok(text)
}

/// The repositories of a project, or of every project the user may see (`project` empty).
async fn repositories(settings: &config::SourceSettings, project: &str) -> Result<String, String> {
    let rest = if project.is_empty() { "repos".to_string() } else { format!("projects/{}/repos", encode(project)) };
    let api = Repo { settings, name: String::new(), api: format!("{}/rest/api/1.0", settings.url), web: String::new() };
    let (list, more) = api.list(&rest, MAX_REPOS).await?;
    let mut text = if project.is_empty() {
        format!("# Bitbucket — {} repositories\nLink: {}/repos\n", list.len(), settings.url)
    } else {
        format!("# Bitbucket project {project} — {} repositories\nLink: {}/projects/{project}\n", list.len(), settings.url)
    };
    text.push_str("A repository's files: bitbucket:<PROJECT>/<repo>, its branches: bitbucket-branches:…, pull requests: bitbucket-prs:….\n");
    let mut last = "";
    for r in &list {
        let key = r["project"]["key"].as_str().unwrap_or_default();
        if key != last {
            text.push_str(&format!("\n## {key} — {}\n", r["project"]["name"].as_str().unwrap_or_default()));
            last = key;
        }
        let slug = r["slug"].as_str().unwrap_or_default();
        let name = r["name"].as_str().unwrap_or_default();
        let description = r["description"].as_str().map(|d| format!(": {}", clip(&squash(d), 120))).unwrap_or_default();
        let archived = if r["archived"] == true { " (archived)" } else { "" };
        let shown = if name == slug { String::new() } else { format!(" ({name})") };
        text.push_str(&format!("- bitbucket:{key}/{slug}{shown}{archived}{description}\n"));
    }
    if more {
        text.push_str(&format!("\n(Only the first {MAX_REPOS} are listed: read one project, bitbucket-repos:<PROJECT>.)\n"));
    }
    Ok(text)
}

async fn tags(repo: &Repo<'_>) -> Result<String, String> {
    let (list, more) = repo.list("tags?orderBy=MODIFICATION", MAX_BRANCHES).await?;
    let name = &repo.name;
    let mut text = format!(
        "# {name} — {} tag(s), newest first\nFiles at a tag: bitbucket:{name}/<path>?at=<tag>. Commits up to it: bitbucket-commits:{name}?at=<tag>.\n\n",
        list.len()
    );
    for tag in &list {
        let commit = tag["latestCommit"].as_str().unwrap_or_default();
        text.push_str(&format!("- {} — bitbucket-commit:{name}/{commit}\n", tag["displayId"].as_str().unwrap_or_default()));
    }
    if more {
        text.push_str(&format!("\n(Only the {MAX_BRANCHES} newest tags are listed.)\n"));
    }
    Ok(text)
}

async fn pull_requests(repo: &Repo<'_>, state: &str, filter: Option<&str>) -> Result<String, String> {
    let mut rest = format!("pull-requests?state={state}&order=NEWEST");
    if let Some(filter) = filter {
        rest.push_str(&format!("&filterText={}", encode(filter)));
    }
    let (list, more) = repo.list(&rest, MAX_PULL_REQUESTS).await?;
    let name = &repo.name;
    let which = match filter {
        Some(filter) => format!(" with {filter:?} in the title or description"),
        None => String::new(),
    };
    let mut text = format!(
        "# {name} — {} pull request(s) ({}){which}, newest first\nLink: {}/pull-requests?state={state}\nEach one in full (description, commits, diff): read its bitbucket-pr id.\n\n",
        list.len(),
        state.to_ascii_lowercase(),
        repo.web
    );
    for pr in &list {
        let number = pr["id"].as_u64().unwrap_or_default();
        text.push_str(&format!(
            "- #{number} {} — {} · {} · {} → {} · updated {} · bitbucket-pr:{name}/{number}\n",
            pr["title"].as_str().unwrap_or_default(),
            pr["state"].as_str().unwrap_or_default(),
            person(&pr["author"]["user"]),
            pr["fromRef"]["displayId"].as_str().unwrap_or_default(),
            pr["toRef"]["displayId"].as_str().unwrap_or_default(),
            when(&pr["updatedDate"]).get(..10).unwrap_or_default()
        ));
    }
    if more {
        text.push_str(&format!("\n(Only the newest {MAX_PULL_REQUESTS} are listed: narrow them with ?q=<words> or ?state=open.)\n"));
    }
    Ok(text)
}

async fn compare(repo: &Repo<'_>, from: &str, to: &str) -> Result<String, String> {
    let refs = format!("from={}&to={}", encode(from), encode(to));
    let (commits, more) = repo.list(&format!("compare/commits?{refs}"), MAX_COMMITS).await?;
    let name = &repo.name;
    let mut text = format!(
        "# {name} — what {from} has that {to} has not: {}{} commit(s)\nLink: {}/compare/commits?sourceBranch={}&targetBranch={}\n\n## Commits\n",
        commits.len(),
        if more { "+" } else { "" },
        repo.web,
        encode(from),
        encode(to)
    );
    for c in &commits {
        text.push_str(&commit_entry(name, c));
    }
    let (changes, more) = repo.list(&format!("compare/changes?{refs}"), MAX_CHANGES).await?;
    text.push_str(&changes_text(&changes, more));
    let diff = repo.get(&format!("compare/diff?{refs}&contextLines=3")).await?;
    text.push_str(&format!("\n## Diff\n{}", diff_text(&diff)));
    Ok(text)
}

/// "- 2026-11-10 14:22 Name · bitbucket-commit:P/r/ID" and the message below it, indented.
fn commit_entry(name: &str, c: &Value) -> String {
    let id = c["id"].as_str().unwrap_or_default();
    let merge = if c["parents"].as_array().is_some_and(|p| p.len() > 1) { " (merge)" } else { "" };
    let mut entry = format!("- {} {} · bitbucket-commit:{name}/{id}{merge}\n", when(&c["authorTimestamp"]), person(&c["author"]));
    for line in clip(c["message"].as_str().unwrap_or_default().trim(), COMMIT_MESSAGE_CHARS).lines() {
        entry.push_str(&format!("  {line}\n"));
    }
    entry
}

fn pr_entry(name: &str, pr: &Value) -> String {
    let number = pr["id"].as_u64().unwrap_or_default();
    format!("#{number} {} ({}) — bitbucket-pr:{name}/{number}", pr["title"].as_str().unwrap_or_default(), pr["state"].as_str().unwrap_or_default())
}

fn changes_text(changes: &[Value], more: bool) -> String {
    let mut text = format!("\n## Changed files ({}{})\n", changes.len(), if more { "+" } else { "" });
    for change in changes {
        let path = change["path"]["toString"].as_str().unwrap_or_default();
        let kind = change["type"].as_str().unwrap_or("MODIFY");
        match change["srcPath"]["toString"].as_str() {
            Some(from) if from != path => text.push_str(&format!("- {kind} {from} → {path}\n")),
            _ => text.push_str(&format!("- {kind} {path}\n")),
        }
    }
    text
}

/// Bitbucket's diff (JSON: files, hunks, segments of lines) as a unified diff.
fn diff_text(diff: &Value) -> String {
    let mut text = String::new();
    for file in diff["diffs"].as_array().into_iter().flatten() {
        let side = |side: &str, prefix: &str| file[side]["toString"].as_str().map(|p| format!("{prefix}{p}")).unwrap_or_else(|| "/dev/null".into());
        text.push_str(&format!("--- {}\n+++ {}\n", side("source", "a/"), side("destination", "b/")));
        if file["binary"] == true {
            text.push_str("(binary file)\n");
        }
        for hunk in file["hunks"].as_array().into_iter().flatten() {
            let n = |key: &str| hunk[key].as_u64().unwrap_or_default();
            text.push_str(&format!("@@ -{},{} +{},{} @@\n", n("sourceLine"), n("sourceSpan"), n("destinationLine"), n("destinationSpan")));
            for segment in hunk["segments"].as_array().into_iter().flatten() {
                let mark = match segment["type"].as_str() {
                    Some("ADDED") => '+',
                    Some("REMOVED") => '-',
                    _ => ' ',
                };
                for line in segment["lines"].as_array().into_iter().flatten() {
                    text.push(mark);
                    text.push_str(line["line"].as_str().unwrap_or_default());
                    text.push('\n');
                }
            }
        }
        if file["truncated"] == true || file["hunks"].as_array().into_iter().flatten().any(|h| h["truncated"] == true) {
            text.push_str("(Bitbucket cut this file's diff short.)\n");
        }
        text.push('\n');
    }
    if diff["truncated"] == true {
        text.push_str("(Bitbucket cut the diff short: read the single commits, or the files at a commit, for the rest.)\n");
    }
    if text.is_empty() {
        text.push_str("(no changes)\n");
    }
    text
}

fn person(user: &Value) -> String {
    user["displayName"].as_str().or(user["name"].as_str()).unwrap_or_default().to_string()
}

/// Bitbucket's milliseconds as local "YYYY-MM-DD HH:MM".
fn when(ms: &Value) -> String {
    ms.as_i64()
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

fn short(id: &str) -> &str {
    id.get(..11).unwrap_or(id)
}
