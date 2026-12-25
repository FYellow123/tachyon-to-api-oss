//! What SharePoint keeps as list items, read through the site's own API: a page (its text is a
//! field of its item in the site's page library) and an item of any list (its fields).

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use super::{day, quoted, Place, SharePoint};
use app_shared::knowledge as config;
use crate::extract::html_to_markdown;

/// A page as Markdown: a modern page's canvas, or a wiki page's text.
pub(super) async fn read(sharepoint: &SharePoint, cfg: &config::SharePoint, place: &Place) -> Result<String, String> {
    let site = sharepoint.site_of(cfg, &place.parent()).await?;
    let api = format!("{site}/_api/web/GetFileByServerRelativePath(decodedurl={})/ListItemAllFields", quoted(&place.path));
    let item = sharepoint.json(cfg, &api).await?;
    let field = |name: &str| item[name].as_str().map(str::trim).filter(|text| !text.is_empty());
    let title = field("Title").unwrap_or(place.name());
    let mut text = format!("# {title}\nSharePoint page · modified {}\nLink: {}\n\n", day(&item["Modified"]), place.url());
    let body = match (field("CanvasContent1"), field("WikiField")) {
        (Some(canvas), _) => html_to_markdown(&canvas_html(canvas)),
        (None, Some(wiki)) => html_to_markdown(wiki),
        (None, None) => String::new(),
    };
    // The description is the start of the page's own text: told only when there is no text.
    match (body.trim().is_empty(), field("Description")) {
        (false, _) => text.push_str(&body),
        (true, Some(description)) => text.push_str(&format!("{description}\n")),
        (true, None) => text.push_str("(This page has no text of its own: it is made of parts that show other things, such as lists or files.)\n"),
    }
    Ok(text)
}

/// A modern page's canvas without what is not its text: each web part carries its component's
/// id as the text of an element of its own.
fn canvas_html(canvas: &str) -> String {
    static COMPONENT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?is)<div[^>]*\bdata-sp-componentid\b[^>]*>.*?</div>"#).expect("component pattern"));
    COMPONENT.replace_all(canvas, "").into_owned()
}

/// A list item's fields, as SharePoint shows them (names and persons, not their numbers), under
/// the names the list's own page gives them.
pub(super) async fn list_item(sharepoint: &SharePoint, cfg: &config::SharePoint, list: &Place, id: u64) -> Result<String, String> {
    let site = sharepoint.site_of(cfg, list).await?;
    let at = quoted(&list.path);
    let item = sharepoint.json(cfg, &format!("{site}/_api/web/GetList(@list)/items({id})/FieldValuesAsText?@list={at}")).await?;
    let fields = item.as_object().ok_or("SharePoint sent no fields")?;
    // What the list calls its fields: a field is kept under a name made of codes, cut at 32
    // characters ("質問・指摘事項" is "_x8cea__x554f__x30fb__x6307__x64"). Without the names (the
    // user may not read the list's make-up), the fields go by what the codes say.
    let named = format!("{site}/_api/web/GetList(@list)/fields?$select=Title,InternalName&$filter=Hidden%20eq%20false&@list={at}");
    let listed = sharepoint.json(cfg, &named).await.unwrap_or_default();
    let titles: HashMap<String, &str> =
        listed["value"].as_array().into_iter().flatten().filter_map(|f| Some((field_name(f["InternalName"].as_str()?), f["Title"].as_str()?))).collect();
    let title = fields.get("Title").and_then(Value::as_str).filter(|t| !t.is_empty()).unwrap_or("(no title)");
    let mut text = format!("# {title}\nItem {id} of the list {}\nLink: {}/DispForm.aspx?ID={id}\n\n", list.name(), list.url());
    for (name, value) in fields {
        let value = value.as_str().map(str::trim).unwrap_or_default();
        let name = field_name(name);
        if value.is_empty() || name == "Title" || internal(&name) {
            continue;
        }
        let name = match titles.get(&name) {
            Some(title) => title.to_string(),
            None if titles.is_empty() => name,
            None => continue, // not a field the list shows
        };
        match value.contains('\n') {
            true => text.push_str(&format!("\n## {name}\n{value}\n\n")),
            false => text.push_str(&format!("{name}: {value}\n")),
        }
    }
    Ok(text)
}

/// SharePoint's own bookkeeping, which every item has and which says nothing of it (`name`: as
/// field_name gives it).
fn internal(name: &str) -> bool {
    const OWN: &[&str] = &[
        "ContentTypeId", "ContentType", "FileSystemObjectType", "ServerRedirectedEmbedUri", "ServerRedirectedEmbedUrl",
        "ComplianceAssetId", "GUID", "UniqueId", "FileRef", "FileDirRef", "FileLeafRef", "FSObjType", "ItemChildCount",
        "FolderChildCount", "ScopeId", "SortBehavior", "SyncClientId", "ProgId", "MetaInfo", "Order", "WorkflowVersion",
        "WorkflowInstanceID", "InstanceID", "owshiddenversion", "Restricted", "NoExecute", "ContentVersion", "AccessPolicy",
        "AppAuthor", "AppEditor", "SMTotalSize", "SMLastModifiedDate", "SMTotalFileStreamSize", "SMTotalFileCount", "BSN",
        "PermMask", "PrincipalCount", "Last Modified", "Created Date", "File Type", "HTML File Type", "ParentVersionString", "ParentLeafName", "DocConcurrencyNumber", "StreamHash",
        "OriginatorId", "ParentUniqueId", "LinkTitle", "LinkTitleNoMenu", "LinkTitle2", "LinkFilename", "LinkFilenameNoMenu",
        "LinkFilename2", "Edit", "DocIcon", "SelectTitle", "EncodedAbsUrl", "BaseName", "ServerUrl", "Attachments", "ID",
        "AuthorId", "EditorId", "ItemType", "ColorTag", "ComplianceTag", "IsCheckedoutToLocal", "CheckoutUser", "VirusStatus",
        "CheckedOutTitle", "CheckedOutUserId", "UIVersion", "TemplateUrl", "xd_ProgID", "xd_Signature", "FolderChildCount",
        "A2ODMountCount", "Combine", "RepairDocument", "File Size", "SelectFilename", "FileSizeDisplay",
    ];
    name.starts_with("odata.") || name.starts_with('_') || name.starts_with("teamsConversationMetadata") || OWN.contains(&name)
}

/// A field's name as it was written: SharePoint keeps "日付" as "_x65e5__x4ed8_", and the API puts
/// "OData_" before a name that starts with "_" (those coded ones, and SharePoint's own "_Level"…)
/// and codes the "_" of a code once more ("Last_x005f_x0020_x005f_Modified" is "Last Modified").
fn field_name(name: &str) -> String {
    static CODED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"_x([0-9A-Fa-f]{4})_").expect("coded character pattern"));
    let decoded = |name: &str| {
        CODED
            .replace_all(name, |c: &regex::Captures<'_>| {
                u32::from_str_radix(&c[1], 16).ok().and_then(char::from_u32).map(String::from).unwrap_or_else(|| c[0].to_string())
            })
            .into_owned()
    };
    decoded(&decoded(name.strip_prefix("OData_").unwrap_or(name)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_names_and_canvas_are_tidied() {
        assert_eq!(field_name("OData__x65e5__x4ed8_"), "日付");
        assert_eq!(field_name("Due_x0020_Date"), "Due Date");
        assert_eq!(field_name("Last_x005f_x0020_x005f_Modified"), "Last Modified");
        let own = |name: &str| internal(&field_name(name));
        assert!(own("OData__UIVersionString") && own("FileRef") && own("Last_x0020_Modified") && own("odata.metadata"));
        assert!(!own("Status") && !own("OData__x65e5__x4ed8_"));
        let canvas = r#"<div><div data-sp-canvascontrol=""><div data-sp-webpart=""><div data-sp-componentid="">6410b3b6</div><div data-sp-htmlproperties=""><div data-sp-prop-name="title">お知らせ</div></div></div></div></div>"#;
        let text = html_to_markdown(&canvas_html(canvas));
        assert!(text.contains("お知らせ") && !text.contains("6410b3b6"), "{text}");
    }
}
