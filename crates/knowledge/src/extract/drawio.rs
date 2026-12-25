//! draw.io diagrams (Confluence's draw.io macro keeps them as attachments of the page): XML whose
//! pages are often deflated and base64-encoded. What a model can use is the text of the shapes and
//! which shape connects to which.

use std::collections::{HashMap, HashSet};
use std::io::Read;

use base64::Engine;
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

pub(super) fn is_drawio(ext: &str, mime: &str, bytes: &[u8]) -> bool {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]);
    let head = head.trim_start_matches('\u{feff}').trim_start();
    ext == "drawio" || mime == "application/vnd.jgraph.mxfile" || head.starts_with("<mxfile") || head.starts_with("<mxGraphModel")
}

#[derive(Default)]
struct Page {
    name: String,
    /// Shapes in the order they are drawn: id and text.
    shapes: Vec<(String, String)>,
    edges: Vec<Edge>,
    edge_ids: HashSet<String>,
    /// Text placed on a connector (a shape whose parent is the connector), by the connector's id.
    edge_labels: HashMap<String, String>,
    /// The shapes that are such text: they are shown with their connector, not as shapes.
    label_ids: HashSet<String>,
}

/// A connector between two shapes.
struct Edge {
    id: String,
    source: String,
    target: String,
    /// Its own text.
    text: String,
}

pub(super) fn to_text(bytes: &[u8]) -> Result<String, String> {
    let xml = String::from_utf8_lossy(bytes);
    let mut pages = Vec::new();
    parse(&xml, &mut pages, false)?;
    let mut text = String::new();
    for (i, page) in pages.iter().enumerate() {
        let name = if page.name.is_empty() { format!("Page {}", i + 1) } else { page.name.clone() };
        text.push_str(&format!("## {name}\n"));
        let texts: HashMap<&str, &str> = page.shapes.iter().filter(|(_, t)| !t.is_empty()).map(|(id, t)| (id.as_str(), t.as_str())).collect();
        let label = |id: &str| texts.get(id).copied();
        let shapes: Vec<&str> =
            page.shapes.iter().filter(|(id, t)| !t.is_empty() && !page.label_ids.contains(id)).map(|(_, t)| t.as_str()).collect();
        if !shapes.is_empty() {
            text.push_str("Shapes:\n");
            for shape in shapes {
                text.push_str(&format!("- {shape}\n"));
            }
        }
        let edges: Vec<String> = page
            .edges
            .iter()
            .filter_map(|edge| {
                let (from, to) = (label(&edge.source), label(&edge.target));
                let text = Some(edge.text.as_str()).filter(|t| !t.is_empty()).or(page.edge_labels.get(&edge.id).map(String::as_str));
                (from.is_some() || to.is_some()).then(|| {
                    let line = format!("{} → {}", from.unwrap_or("?"), to.unwrap_or("?"));
                    match text {
                        Some(t) => format!("{line} ({t})"),
                        None => line,
                    }
                })
            })
            .collect();
        if !edges.is_empty() {
            text.push_str("Connections:\n");
            for edge in edges {
                text.push_str(&format!("- {edge}\n"));
            }
        }
        text.push('\n');
    }
    Ok(text)
}

/// Pages and cells of `xml` (an mxfile, or one page's mxGraphModel) into `pages`. `unpacked`: the
/// xml is a deflated page's model, which holds no deflated pages again (a file that says otherwise
/// would recurse until the stack overflows, which no `catch_unwind` stops).
fn parse(xml: &str, pages: &mut Vec<Page>, unpacked: bool) -> Result<(), String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    // Labels of <UserObject label=…> / <object label=…> that wrap the cell after them.
    let mut objects: Vec<(String, String)> = Vec::new();
    // Right inside <diagram>, before any element: where a deflated page's text is.
    let mut in_diagram = false;
    loop {
        let event = reader.read_event().map_err(|e| format!("cannot read the draw.io XML ({e})"))?;
        let opening = matches!(event, Event::Start(_));
        if opening || matches!(event, Event::Empty(_)) {
            in_diagram = false;
        }
        match event {
            Event::Start(e) | Event::Empty(e) if is(&e, "diagram") => {
                pages.push(Page { name: attr(&e, "name"), ..Default::default() });
                in_diagram = opening;
            }
            Event::End(e) if e.name().as_ref() == "diagram" => in_diagram = false,
            // A deflated page.
            Event::Text(t) if in_diagram && !unpacked => {
                let packed = t.xml10_content().trim().to_string();
                if !packed.is_empty() {
                    let model = unpack(&packed)?;
                    let mut inner = vec![Page::default()];
                    parse(&model, &mut inner, true)?;
                    if let (Some(page), Some(cells)) = (pages.last_mut(), inner.pop()) {
                        page.shapes.extend(cells.shapes);
                        page.edges.extend(cells.edges);
                        page.edge_ids.extend(cells.edge_ids);
                        page.edge_labels.extend(cells.edge_labels);
                        page.label_ids.extend(cells.label_ids);
                    }
                }
            }
            Event::Start(e) if is(&e, "UserObject") || is(&e, "object") => {
                objects.push((attr(&e, "id"), label_text(&attr(&e, "label"))));
            }
            Event::End(e) if matches!(e.name().as_ref(), "UserObject" | "object") => {
                objects.pop();
            }
            Event::Start(e) | Event::Empty(e) if is(&e, "mxCell") => {
                if pages.is_empty() {
                    pages.push(Page::default());
                }
                let Some(page) = pages.last_mut() else { continue };
                let wrapper = objects.last();
                let id = Some(attr(&e, "id")).filter(|id| !id.is_empty()).or_else(|| wrapper.map(|w| w.0.clone())).unwrap_or_default();
                let own = label_text(&attr(&e, "value"));
                let text = if own.is_empty() { wrapper.map(|w| w.1.clone()).unwrap_or_default() } else { own };
                if attr(&e, "edge") == "1" {
                    page.edge_ids.insert(id.clone());
                    page.edges.push(Edge { id, source: attr(&e, "source"), target: attr(&e, "target"), text });
                } else if attr(&e, "vertex") == "1" {
                    let parent = attr(&e, "parent");
                    if !text.is_empty() && page.edge_ids.contains(&parent) {
                        page.edge_labels.insert(parent, text.clone());
                        page.label_ids.insert(id.clone());
                    }
                    page.shapes.push((id, text));
                }
            }
            Event::Eof => return Ok(()),
            _ => {}
        }
    }
}

fn is(e: &BytesStart<'_>, name: &str) -> bool {
    e.name().as_ref() == name
}

fn attr(e: &BytesStart<'_>, name: &str) -> String {
    e.attributes()
        .flatten()
        .find(|a| a.key.as_ref() == name)
        .and_then(|a| a.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok().map(|v| v.into_owned()))
        .unwrap_or_default()
}

/// A label's text: labels are often HTML (`<div>a<br>b</div>`).
fn label_text(label: &str) -> String {
    if !label.contains('<') && !label.contains('&') {
        return label.split_whitespace().collect::<Vec<_>>().join(" ");
    }
    let spaced = label.replace("<br>", " ").replace("<br/>", " ").replace("<br />", " ").replace("</div>", " </div>");
    let text = dom_query::Document::from(spaced.as_str()).root().text().to_string();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A compressed page: base64 of raw deflate of the URL-encoded XML.
fn unpack(packed: &str) -> Result<String, String> {
    let bytes = base64::engine::general_purpose::STANDARD.decode(packed).map_err(|e| format!("a draw.io page is not base64 ({e})"))?;
    let mut inflated = Vec::new();
    flate2::read::DeflateDecoder::new(bytes.as_slice())
        .take(64 * 1024 * 1024)
        .read_to_end(&mut inflated)
        .map_err(|e| format!("cannot unpack a draw.io page ({e})"))?;
    let text = String::from_utf8_lossy(&inflated);
    Ok(percent_encoding::percent_decode_str(&text).decode_utf8_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const MODEL: &str = r#"<mxGraphModel><root><mxCell id="0"/><mxCell id="1" parent="0"/>
<mxCell id="a" value="&lt;div&gt;TEM320&lt;br&gt;カード捕捉&lt;/div&gt;" style="html=1" vertex="1" parent="1"><mxGeometry/></mxCell>
<UserObject label="DirectIO 3090" id="b"><mxCell style="rounded=1" vertex="1" parent="1"><mxGeometry/></mxCell></UserObject>
<mxCell id="e" edge="1" source="a" target="b" parent="1"><mxGeometry/></mxCell>
<mxCell id="l" value="X2" vertex="1" parent="e"><mxGeometry/></mxCell>
</root></mxGraphModel>"#;

    #[test]
    fn shapes_and_connections_are_read() {
        let file = format!(r#"<mxfile host="Confluence"><diagram name="概要" id="p1">{MODEL}</diagram></mxfile>"#);
        let text = to_text(file.as_bytes()).unwrap();
        assert_eq!(text, "## 概要\nShapes:\n- TEM320 カード捕捉\n- DirectIO 3090\nConnections:\n- TEM320 カード捕捉 → DirectIO 3090 (X2)\n\n");
    }

    #[test]
    fn a_shape_with_a_connectors_text_stays_a_shape() {
        // The same text as the connector's label, in a box of its own.
        let model = MODEL.replace("</root>", r#"<mxCell id="c" value="X2" vertex="1" parent="1"><mxGeometry/></mxCell></root>"#);
        let text = to_text(format!(r#"<mxfile><diagram name="p">{model}</diagram></mxfile>"#).as_bytes()).unwrap();
        assert!(text.contains("- DirectIO 3090\n- X2\nConnections:\n"), "{text}");
        assert!(text.contains("→ DirectIO 3090 (X2)"), "{text}");
    }

    #[test]
    fn deflated_pages_are_unpacked() {
        let encoded: String = percent_encoding::utf8_percent_encode(MODEL, percent_encoding::NON_ALPHANUMERIC).to_string();
        let mut deflater = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        deflater.write_all(encoded.as_bytes()).unwrap();
        let packed = base64::engine::general_purpose::STANDARD.encode(deflater.finish().unwrap());
        let file = format!(r#"<mxfile><diagram id="x" name="Page-1">{packed}</diagram></mxfile>"#);
        let text = to_text(file.as_bytes()).unwrap();
        assert!(text.starts_with("## Page-1\nShapes:\n- TEM320 カード捕捉\n"), "{text}");
        assert!(text.contains("→ DirectIO 3090 (X2)"), "{text}");
        assert!(is_drawio("", "application/vnd.jgraph.mxfile", b""));
        assert!(is_drawio("", "", b"  <mxfile>"));
    }
}
