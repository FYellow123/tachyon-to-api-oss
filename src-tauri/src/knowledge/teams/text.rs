//! A Teams message's HTML as plain text, a line for each of its lines (privacy.rs goes by lines).

use crate::knowledge::search::unescape_html;

/// What a reply quotes is left out: the quoted message is in the chat itself, and is judged there.
pub(super) fn plain(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let mut quotes = 0usize;
    let mut link: Option<(String, usize)> = None; // an <a>'s address, and where its text starts
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        if quotes == 0 {
            out.push_str(&unescape_html(&rest[..start]).replace(['\n', '\r'], " "));
        }
        rest = &rest[start..];
        // A lone "<" is text.
        if !rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!') {
            if quotes == 0 {
                out.push('<');
            }
            rest = &rest[1..];
            continue;
        }
        let end = tag_end(rest);
        let tag = &rest[1..end];
        rest = rest.get(end + 1..).unwrap_or_default();
        let closing = tag.starts_with('/');
        let name = tag.trim_start_matches('/').split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or_default().to_ascii_lowercase();
        match name.as_str() {
            "blockquote" if closing => quotes = quotes.saturating_sub(1),
            "blockquote" if !tag.ends_with('/') => quotes += 1,
            _ if quotes > 0 => {}
            "br" | "p" | "div" | "li" | "tr" | "pre" | "h1" | "h2" | "h3" => out.push('\n'),
            "td" | "th" if closing => out.push(' '),
            "img" => {
                // An emoji is a picture with itself as its alternative text (another has a word there).
                let alt = attribute(tag, "alt").unwrap_or_default();
                if !alt.is_ascii() && !alt.contains(char::is_alphanumeric) {
                    out.push_str(&alt);
                }
            }
            "a" if closing => {
                if let Some((address, from)) = link.take()
                    && !out.get(from..).unwrap_or_default().contains("://")
                {
                    out.push_str(&format!(" ({address})"));
                }
            }
            "a" => link = attribute(tag, "href").filter(|address| address.starts_with("http")).map(|address| (address, out.len())),
            _ => {}
        }
    }
    if quotes == 0 {
        out.push_str(&unescape_html(rest).replace(['\n', '\r'], " "));
    }
    let lines = out.lines().map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "));
    lines.filter(|line| !line.is_empty()).collect::<Vec<_>>().join("\n")
}

/// Where the tag at the start of `html` ends (its ">", not one inside an attribute).
fn tag_end(html: &str) -> usize {
    let mut quote = None;
    for (i, c) in html.char_indices() {
        match (quote, c) {
            (None, '>') => return i,
            (None, '"' | '\'') => quote = Some(c),
            (Some(open), _) if open == c => quote = None,
            _ => {}
        }
    }
    html.len()
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let start = tag.find(&format!(" {name}=\""))? + name.len() + 3;
    let value = &tag[start..];
    Some(unescape_html(&value[..value.find('"')?]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_becomes_lines() {
        assert_eq!(plain("<p>a &lt;b&gt;&nbsp; c</p><p>&nbsp;</p><div>d<br>e</div>"), "a <b> c\nd\ne");
        assert_eq!(plain("<blockquote itemid=\"1\"><p>引用 > 元</p></blockquote><p>返信</p>"), "返信");
        assert_eq!(plain("<span title=\"x > y\">値</span> 1 < 2"), "値 1 < 2");
        assert_eq!(plain("見て<img alt=\"😀\" src=\"x\"><img alt=\"picture\"><img alt=\"画像\">"), "見て😀");
        assert_eq!(plain("<a href=\"https://example.com/a?b=1&amp;c=2\" x>資料</a>"), "資料 (https://example.com/a?b=1&c=2)");
        assert_eq!(plain("<a href=\"https://example.com/\">https://example.com/</a>"), "https://example.com/");
        assert_eq!(plain("plain\ntext <"), "plain text <");
        assert_eq!(plain("<p>cut <a href=\"https://x"), "cut");
    }
}
