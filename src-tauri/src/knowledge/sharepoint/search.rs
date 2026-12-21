//! SharePoint's own search: everything the user can see, by what is written in it. The query is
//! SharePoint's (KQL): plain words, or with filters such as filetype:xlsx, author:"…", path:"…".

use serde_json::Value;

use super::{day, quoted, Place, SharePoint};
use crate::config;
use crate::knowledge::search::{clip, showing, squash};

const EXCERPT_CHARS: usize = 300;
/// What is asked of each result.
const PROPERTIES: &str =
    "Title,Path,DefaultEncodingURL,FileExtension,LastModifiedTime,ModifiedBy,HitHighlightedSummary,SiteTitle,contentclass,IsContainer";

impl SharePoint {
    /// The search's section of the answer.
    pub(in crate::knowledge) async fn search(&self, cfg: &config::SharePoint, query: &str, limit: u64) -> Result<String, String> {
        // Near-duplicates are kept: documents made from one template count as such, and are not.
        let url = format!(
            "{}/_api/search/query?querytext={}&rowlimit={limit}&trimduplicates=false&selectproperties={}",
            cfg.url,
            quoted(query),
            quoted(PROPERTIES)
        );
        let body = self.json(cfg, &url).await?;
        let found = &body["PrimaryQueryResult"]["RelevantResults"];
        let rows = found["Table"]["Rows"].as_array().map(Vec::as_slice).unwrap_or_default();
        let total = found["TotalRows"].as_u64().unwrap_or(rows.len() as u64);
        let mut text = format!("## SharePoint — {total} result(s){}\n", showing(total, rows.len()));
        for (i, row) in rows.iter().enumerate() {
            text.push_str(&format!("{}. {}", i + 1, entry(cfg, row)));
        }
        Ok(text)
    }
}

/// One result: what it is and its name, where and when, its id, and the words around the match.
fn entry(cfg: &config::SharePoint, row: &Value) -> String {
    let cell = |key: &str| row["Cells"].as_array().into_iter().flatten().find(|c| c["Key"] == key).and_then(|c| c["Value"].as_str()).unwrap_or_default();
    // The encoded address where there is one: a path may hold `#` and `%` of its own.
    let link = [cell("DefaultEncodingURL"), cell("Path")].into_iter().find(|link| !link.is_empty()).unwrap_or_default();
    let link = url::Url::parse(link).ok();
    let place = link.as_ref().and_then(|link| Place::of_link(cfg, link));
    let kind = kind(cell("contentclass"), cell("FileExtension"), cell("IsContainer") == "true");
    // A file is known by its name; a page, a site or a list item by its title (an item without
    // one is given its form page's name).
    let title = Some(cell("Title")).filter(|title| !title.eq_ignore_ascii_case("DispForm.aspx")).unwrap_or_default();
    let titled = ["page", "site", "list item", "list", "library"].contains(&kind);
    let name = match &place {
        _ if kind == "list item" && title.is_empty() => "(no title)".to_string(),
        Some(place) if !titled || title.is_empty() => place.name().to_string(),
        _ => title.to_string(),
    };
    let mut text = format!("[{kind}] {name}");
    let (site, modified, by) = (cell("SiteTitle"), day(&Value::from(cell("LastModifiedTime"))), cell("ModifiedBy"));
    for (i, part) in [site, &modified, by].into_iter().filter(|part| !part.is_empty()).enumerate() {
        text.push_str(if i == 0 { " — " } else { " · " });
        text.push_str(part);
    }
    text.push('\n');
    // A list item is the list's form page with the item's number.
    let item = link.as_ref().and_then(|link| link.query()).filter(|_| kind == "list item").map(|query| format!("?{query}")).unwrap_or_default();
    match (&place, &link) {
        (Some(place), _) => text.push_str(&format!("   id: {}{item}\n", place.id())),
        (None, Some(link)) => text.push_str(&format!("   {link}\n")), // elsewhere: nothing `read` reaches
        (None, None) => {}
    }
    let excerpt = clip(&squash(&plain(cell("HitHighlightedSummary"))), EXCERPT_CHARS);
    if !excerpt.is_empty() {
        text.push_str(&format!("   {excerpt}\n"));
    }
    text
}

/// What a result is, from its content class ("STS_ListItem_DocumentLibrary"…), in a word.
fn kind<'a>(class: &str, extension: &'a str, container: bool) -> &'a str {
    let class = class.to_ascii_lowercase();
    match class.as_str() {
        "sts_site" | "sts_web" => "site",
        "sts_onenotepart" => "onenote",
        "sts_listitem_webpagelibrary" | "sts_listitem_publishingpages" => "page",
        _ if class.starts_with("sts_list_") => if class.contains("library") { "library" } else { "list" },
        _ if container => "folder",
        "sts_listitem_documentlibrary" | "sts_listitem_mysitedocumentlibrary" if !extension.is_empty() => extension,
        _ if class.starts_with("sts_listitem_") && !class.contains("library") => "list item",
        _ if !extension.is_empty() => extension,
        _ => "item",
    }
}

/// The summary without its marks: `<c0>` around the words that matched, `<ddd/>` where text is
/// left out.
fn plain(summary: &str) -> String {
    summary.replace("<c0>", "").replace("</c0>", "").replace("<ddd/>", "…")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_come_from_the_content_class() {
        assert_eq!(kind("STS_ListItem_DocumentLibrary", "xlsx", false), "xlsx");
        assert_eq!(kind("STS_ListItem_MySiteDocumentLibrary", "pptx", false), "pptx");
        assert_eq!(kind("STS_ListItem_DocumentLibrary", "", true), "folder");
        assert_eq!(kind("STS_ListItem_WebPageLibrary", "aspx", false), "page");
        assert_eq!(kind("STS_Site", "aspx", true), "site");
        assert_eq!(kind("STS_List_DocumentLibrary", "aspx", true), "library");
        assert_eq!(kind("STS_List_Announcements", "aspx", true), "list");
        assert_eq!(kind("STS_ListItem_GenericList", "aspx", false), "list item");
        assert_eq!(kind("STS_OneNotePart", "onepart", false), "onenote");
        assert_eq!(plain("a <c0>設計書</c0> b<ddd/>c"), "a 設計書 b…c");
    }
}
