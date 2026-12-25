use super::*;
use crate::testing::{temp_dir, FakeTachyon};
use base64::engine::general_purpose::STANDARD;
use serde_json::json;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nfake";

fn image_block(data: &[u8], mime: &str) -> Value {
    json!({"type": "image", "source": {"type": "base64", "media_type": mime, "data": STANDARD.encode(data)}})
}

#[test]
fn source_from_blocks() {
    let Some(Source::Inline { name, mime, data }) = source_from_block(&image_block(PNG, "image/png")) else { panic!("not inline") };
    assert_eq!((mime.as_str(), &data[..]), ("image/png", PNG));
    assert!(name.starts_with("image-") && name.ends_with(".png"), "{name}");
    let pdf = source_from_block(&json!({"type": "document", "title": "spec.pdf",
        "source": {"type": "base64", "media_type": "application/pdf", "data": "JVBERg=="}}));
    assert_eq!(pdf, Some(Source::Inline { name: "spec.pdf".into(), mime: "application/pdf".into(), data: b"%PDF"[..].into() }));
    assert_eq!(source_from_block(&image_block(PNG, "image/bmp")), None);
    assert_eq!(source_from_block(&json!({"type": "image", "source": {"type": "file", "file_id": "f"}})), None);
    let url = source_from_block(&json!({"type": "image", "source": {"type": "url", "url": "https://h/a%20cat.png?x=1"}}));
    assert_eq!(url, Some(Source::Url { name: "a cat.png".into(), url: "https://h/a%20cat.png?x=1".into() }));
    let bare = source_from_block(&json!({"type": "document", "source": {"type": "url", "url": "https://h/"}}));
    assert_eq!(bare, Some(Source::Url { name: "document-url".into(), url: "https://h/".into() }));
}

#[test]
fn safe_names() {
    assert_eq!(safe_name("  a\u{0}b\u{200B}.png "), "ab.png");
    assert_eq!(safe_name("\u{7}"), "file");
    assert_eq!(safe_name("が.txt".nfd().collect::<String>().as_str()), "が.txt");
}

#[test]
fn paths_expand_and_resolve() {
    let cwd = if cfg!(windows) { "C:\\proj" } else { "/proj" };
    assert_eq!(resolve_path("\"a.pdf\"", Some(cwd)).unwrap(), Path::new(cwd).join("a.pdf"));
    assert!(resolve_path("a.pdf", None).unwrap_err().contains("working directory"));
    let home = std::env::home_dir().unwrap();
    assert_eq!(resolve_path("~/x.pdf", None).unwrap(), PathBuf::from(format!("{}/x.pdf", home.display())));
    assert_eq!(expand_vars("$TACHYON_NO_SUCH_VAR/x"), "$TACHYON_NO_SUCH_VAR/x");
}

#[tokio::test]
async fn load_validates_path_type_and_size() {
    let dir = temp_dir("load");
    std::fs::write(dir.join("plan.docx"), b"PK..").unwrap();
    let http = crate::net::builder().build().unwrap();
    let cwd = dir.to_str();
    let s = load(&Source::path("plan.docx"), cwd, &http).await.unwrap();
    assert!(s.mime.ends_with("wordprocessingml.document"));
    assert_eq!((s.name.as_str(), &s.data[..]), ("plan.docx", &b"PK.."[..]));
    let err = |path: PathBuf| {
        let http = http.clone();
        async move { load(&Source::path(path.to_str().unwrap()), None, &http).await.unwrap_err() }
    };
    assert!(err(dir.join("a.exe")).await.contains("unsupported"));
    assert!(err(dir.join("missing.pdf")).await.contains("not found"));
    assert!(load(&Source::path("relative.pdf"), None, &http).await.unwrap_err().contains("working directory"));
    let big = Source::Inline { name: "big.png".into(), mime: "image/png".into(), data: vec![b'0'; MAX_IMAGE_BYTES + 1].into() };
    assert!(load(&big, None, &http).await.unwrap_err().contains("limit"));
}

#[tokio::test]
async fn url_source_is_downloaded() {
    let fake = FakeTachyon::start().await;
    let base = fake.uri();
    let block = json!({"type": "image", "source": {"type": "url", "url": format!("{base}/cat.png")}});
    let src = source_from_block(&block).unwrap();
    assert_eq!(src, Source::Url { name: "cat.png".into(), url: format!("{base}/cat.png") });
    let http = crate::net::builder().no_proxy().build().unwrap();
    let loaded = load(&src, None, &http).await.unwrap();
    // served as application/octet-stream: the type comes from the extension
    assert_eq!((loaded.mime.as_str(), &loaded.data[..]), ("image/png", crate::testing::CAT));
    let missing = Source::Url { name: "x.png".into(), url: format!("{base}/missing.png") };
    assert!(load(&missing, None, &http).await.unwrap_err().contains("HTTP 404"));
}
