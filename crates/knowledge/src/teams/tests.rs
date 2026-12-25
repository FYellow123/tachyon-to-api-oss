use super::store::tests::log_of;
use super::value::tests::{object, text, written};
use super::value::Js;
use super::*;

const TEAM: &str = "19:team@thread.tacv2";
const CHANNEL: &str = "19:dev@thread.tacv2";
const DIRECT: &str = "19:a_b@unq.gbl.spaces";
const GROUP: &str = "19:lunch@thread.v2";

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_be_bytes).collect()
}

/// The key of a record of object store `store` in `database`.
fn record(database: u8, store: u8, name: &str) -> Vec<u8> {
    [&[0, database, store, 1][..], name.as_bytes()].concat()
}

/// The records that name a database and its one object store (1).
fn named(id: u8, database: &str, store: &str) -> [(Vec<u8>, Option<Vec<u8>>); 2] {
    let database = [vec![0, 0, 0, 0, 201, 1], utf16("x"), vec![database.len() as u8], utf16(database)].concat();
    [(database, Some(vec![id])), (vec![0, id, 0, 0, 50, 1, 0], Some(utf16(store)))]
}

struct Said<'a> {
    chat: &'a str,
    id: i64,
    thread: i64,
    who: &'a str,
    html: &'a str,
}

fn message(said: &Said<'_>, version: i64, more: &[(&str, Js)]) -> Js {
    let mut fields = vec![
        ("conversationId", text(said.chat)),
        ("id", text(&said.id.to_string())),
        ("parentMessageId", text(&said.thread.to_string())),
        ("version", text(&version.to_string())),
        ("messageType", text("RichText/Html")),
        ("imDisplayName", text(said.who)),
        ("originalArrivalTime", Js::Number(said.id as f64)),
        ("isSentByCurrentUser", Js::Bool(said.who == "Me")),
        ("content", text(said.html)),
    ];
    fields.extend(more.iter().cloned());
    object(&fields)
}

fn chain(messages: &[Js]) -> Vec<u8> {
    let map = Js::Object(messages.iter().enumerate().map(|(i, m)| (format!("key{i}"), m.clone())).collect());
    written(&object(&[("conversationId", messages[0].get("conversationId").clone()), ("messageMap", map)]), 16)
}

fn chat(id: &str, thread: &[(&str, Js)], title: &str) -> Vec<u8> {
    let title = object(&[("longTitle", text(title))]);
    written(&object(&[("id", text(id)), ("version", Js::Number(1.0)), ("threadProperties", object(thread)), ("chatTitle", title)]), 15)
}

const T: i64 = 1_796_000_000_000; // 2026-11-29
const MINUTE: i64 = 60_000;

/// A folder like the Teams app's, with a channel, a one-to-one chat and a group chat.
struct Fake(PathBuf);

impl Fake {
    fn new(name: &str) -> Fake {
        let profile = std::env::temp_dir().join(format!("tta-teams-{name}-{}", std::process::id()));
        let folder = profile.join("https_teams.microsoft.com_0.indexeddb.leveldb");
        std::fs::create_dir_all(&folder).unwrap();
        let said = |chat, minute: i64, thread: i64, who, html| Said { chat, id: T + minute * MINUTE, thread: T + thread * MINUTE, who, html };
        let post = said(CHANNEL, 0, 0, "Sato", "<p>決済の結合試験で<b>タイムアウト</b>が出ます</p>");
        let reply = said(CHANNEL, 5, 0, "Suzuki", "<p>原因はログ設定でした</p><p>子供の通院のため早退します</p>");
        let other = said(CHANNEL, 9, 9, "Sato", "<p>別件の決済資料です</p>");
        let gone = said(CHANNEL, 10, 10, "Sato", "<p>消した決済の話</p>");
        let ask = said(DIRECT, 20, 20, "Me", "<p>決済端末のパスワードは？</p>");
        let answer = said(DIRECT, 21, 21, "Tanaka", "<p>hogehoge1</p>");
        let private = said(DIRECT, 300, 300, "Tanaka", "<p>決済して新しい家賃を払った</p>");
        let lunch = said(GROUP, 30, 30, "Tanaka", "<p>決済端末の近くの店はどう</p>");
        let subject = object(&[("subject", text("P10 障害")), ("files", text(r#"[{"fileName":"trace.zip"}]"#))]);
        let deleted = object(&[("deletetime", Js::Number(1.0))]);
        let old = Said { html: "<p>決済の古い文</p>", ..post };
        let mut records: Vec<(Vec<u8>, Option<Vec<u8>>)> = Vec::new();
        records.extend(named(1, "Teams:replychain-manager:x:en-us", "replychains"));
        records.extend(named(2, "Teams:conversation-manager:x:en-us", "conversations"));
        records.extend(named(3, "Teams:replychain-manager:x:ja-jp", "replychains"));
        records.extend(named(4, "Teams:other:x:en-us", "replychains"));
        records.push((record(1, 1, "gone"), Some(chain(&[message(&other, 1, &[])]))));
        records.push((record(1, 1, "post"), Some(chain(&[message(&post, 5, &[("properties", subject)]), message(&reply, 1, &[])]))));
        records.push((record(1, 1, "other"), Some(chain(&[message(&other, 1, &[])]))));
        records.push((record(1, 1, "deleted"), Some(chain(&[message(&gone, 2, &[("properties", deleted)])]))));
        records.push((record(1, 1, "direct"), Some(chain(&[message(&ask, 1, &[]), message(&answer, 1, &[]), message(&private, 1, &[])]))));
        records.push((record(1, 1, "group"), Some(chain(&[message(&lunch, 1, &[])]))));
        records.push((record(1, 1, "broken"), Some(vec![1, 2, 3])));
        // The client in another language keeps older states of the same messages.
        records.push((record(3, 1, "post"), Some(chain(&[message(&old, 4, &[]), message(&gone, 1, &[])]))));
        // Not the messages' database.
        let elsewhere = said(CHANNEL, 50, 50, "Sato", "<p>決済の別データ</p>");
        records.push((record(4, 1, "x"), Some(chain(&[message(&elsewhere, 1, &[])]))));
        records.push((record(2, 1, "team"), Some(chat(TEAM, &[("topic", text("開発部"))], ""))));
        records.push((record(2, 1, "channel"), Some(chat(CHANNEL, &[("topicThreadTopic", text("X20")), ("spaceId", text(TEAM))], ""))));
        records.push((record(2, 1, "direct"), Some(chat(DIRECT, &[], ""))));
        records.push((record(2, 1, "group"), Some(chat(GROUP, &[("topic", text("ランチ部"))], ""))));
        std::fs::write(folder.join("000001.log"), log_of(1, &records)).unwrap();
        Fake(profile)
    }

    fn teams(&self) -> Teams {
        Teams::at(Some(self.0.clone()))
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn on() -> config::Teams {
    config::Teams { enabled: true, ..config::Teams::default() }
}

#[tokio::test]
async fn messages_are_found_without_what_is_private() {
    let fake = Fake::new("search");
    let teams = fake.teams();
    assert!(teams.found());
    let text = teams.search(&on(), "決済", 10).await.unwrap();
    // The newest first; the edited post as it is now; the deleted one, the old state of the post
    // and the other database's message are not there.
    assert!(text.starts_with("## Teams messages — 4 match(es)\n1. Tanaka — group chat · "), "{text}");
    assert!(text.contains("2. Me — Tanaka (one-to-one chat) · "), "{text}");
    assert!(text.contains("4. Sato — 開発部 > X20 (channel) · "), "{text}");
    assert!(text.contains("【P10 障害】\n   id: teams:19:dev@thread.tacv2/1796000000000 · https://teams.microsoft.com/l/message/19%3Adev%40thread.tacv2/1796000000000\n   決済の結合試験で"), "{text}");
    for absent in ["消した", "古い文", "別データ", "家賃", "ランチ"] {
        assert!(!text.contains(absent), "{absent}: {text}");
    }
    assert!(text.contains("(1 more match but are not shown: they look personal.)"), "{text}");
    // The group's name is private: a chat without a name (above), judged as strictly as a
    // one-to-one chat, and not found by its name.
    assert!(teams.search(&on(), "in:ランチ", 10).await.unwrap().contains("— 0 match(es)"));

    // A chat left out is not searched, and reading it says no more than for one that is not there.
    let without = config::Teams { excluded: vec![CHANNEL.into(), GROUP.into()], ..on() };
    let text = teams.search(&without, "決済", 10).await.unwrap();
    assert!(text.starts_with("## Teams messages — 1 match(es)") && !text.contains("X20"), "{text}");
    let refused = teams.read(&without, &parse_id("teams:19:dev@thread.tacv2/1796000000000").unwrap()).await.unwrap_err();
    assert_eq!(refused, teams.read(&without, &parse_id("teams:19:none@thread.v2").unwrap()).await.unwrap_err());
}

#[tokio::test]
async fn filters_narrow_the_search() {
    let fake = Fake::new("filters");
    let teams = fake.teams();
    let count = async |query: &str| {
        let text = teams.search(&on(), query, 10).await.unwrap();
        text.split(" — ").nth(1).and_then(|rest| rest.split(' ').next()).unwrap().parse::<usize>().unwrap()
    };
    assert_eq!(count("決済 from:sato").await, 2);
    assert_eq!(count("from:suzuki").await, 1);
    assert_eq!(count("決済 in:\"開発部 > x20\"").await, 2);
    assert_eq!(count("決済 after:2030-01-01").await, 0);
    assert_eq!(count("決済 before:2030/01/01").await, 4);
    assert_eq!(count("ﾀｲﾑｱｳﾄ 決済").await, 1); // whatever width it is written in
    assert_eq!(count("trace.zip").await, 1);
    let partly = teams.search(&on(), "タイムアウト 存在しない語", 10).await.unwrap();
    assert!(partly.contains("(None has every word; these have 1 of 2.)"), "{partly}");
    assert_eq!(count("存在しない語 甲乙 丙丁 タイムアウト").await, 0);
    assert!(teams.search(&on(), "決済 after:soon", 10).await.unwrap_err().contains("takes a day"));
    assert!(teams.search(&on(), "from:", 10).await.is_err());
}

#[tokio::test]
async fn a_message_is_read_with_what_is_around_it() {
    let fake = Fake::new("read");
    let teams = fake.teams();
    let read = async |id: &str| teams.read(&on(), &parse_id(id).unwrap()).await;
    // A channel's post with its replies, and not the next post; the reply without its private line.
    let thread = read("https://teams.microsoft.com/l/message/19:dev@thread.tacv2/1796000000000?tenantId=x").await.unwrap();
    assert!(thread.starts_with("# Teams: 開発部 > X20 (channel)\n"), "{thread}");
    assert!(thread.contains("▶ [") && thread.contains("Sato: 【P10 障害】\n決済の結合試験でタイムアウトが出ます\n[file: trace.zip]\n"), "{thread}");
    assert!(thread.contains("Suzuki:\n原因はログ設定でした\n[private lines left out]\n"), "{thread}");
    assert!(!thread.contains("別件") && !thread.contains("通院"), "{thread}");
    // A chat: the password that came alone is blanked, the private message counted.
    let direct = read("teams:19:a_b@unq.gbl.spaces").await.unwrap();
    assert!(direct.contains("Tanaka:\n[secret]\n"), "{direct}");
    assert!(!direct.contains("家賃") && direct.contains("(1 message(s) here are not shown"), "{direct}");
    // The hidden message itself is not there.
    let hidden = T + 300 * MINUTE;
    assert!(read(&format!("teams:{DIRECT}/{hidden}")).await.is_err());
}

#[tokio::test]
async fn the_window_lists_every_chat() {
    let fake = Fake::new("list");
    let teams = fake.teams();
    let cfg = config::Teams { excluded: vec!["kind:one_to_one".into()], ..on() };
    assert_eq!(teams.count(&cfg), None); // not read yet
    let list = teams.list(&cfg, false).await.unwrap();
    let seen: Vec<_> = list.chats.iter().map(|c| (c.name.as_str(), c.kind)).collect();
    // The user sees the names as they are, the private one too.
    assert_eq!(seen, [("Tanaka", Kind::OneToOne), ("ランチ部", Kind::Group), ("開発部 > X20", Kind::Channel)]);
    assert_eq!(list.chats[1].last, T + 30 * MINUTE);
    let team = Team { id: format!("team:{TEAM}"), name: "開発部".into(), channel: "X20".into() };
    assert_eq!(list.chats[2].team.as_ref(), Some(&team));
    assert_eq!(list.excluded, [DIRECT, "kind:one_to_one"]);
    assert_eq!(teams.count(&cfg), Some((3, 1)));
    // The list stays after the messages were let go; switched off, nothing does.
    *teams.kept() = None;
    assert_eq!(teams.list(&cfg, false).await.unwrap(), list);
    assert!(teams.kept().is_none());
    teams.forget();
    assert_eq!(teams.count(&cfg), None);
    // A team left out is not searched, but for the channel taken back in.
    let without = config::Teams { excluded: vec![team.id.clone()], ..on() };
    assert!(teams.search(&without, "in:x20", 10).await.unwrap().contains("— 0 match(es)"));
    let but_one = config::Teams { included: vec![CHANNEL.into()], ..without };
    assert!(teams.search(&but_one, "in:x20", 10).await.unwrap().contains("— 3 match(es)"));

    let none = Teams::at(Some(std::env::temp_dir().join("tta-teams-none")));
    assert!(!none.found() && none.list(&cfg, false).await.is_err());
    assert!(Teams::at(None).search(&cfg, "x", 1).await.is_err());
}

/// macOS refuses the folder until the user allows it: the app says so, and sees when it is allowed.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_refusal_of_the_system_is_told_apart() {
    use std::os::unix::fs::PermissionsExt;
    let fake = Fake::new("blocked");
    let teams = fake.teams();
    let allow = |mode| std::fs::set_permissions(&fake.0, std::fs::Permissions::from_mode(mode)).unwrap();
    allow(0o000);
    assert!(teams.found() && !teams.blocked()); // not tried yet
    let refused = teams.list(&on(), true).await.unwrap_err();
    let blocked = teams.blocked() && teams.still_blocked();
    allow(0o700);
    assert!(refused.contains("Files & Folders") && blocked, "{refused}");
    assert!(!teams.still_blocked() && !teams.blocked());
    assert_eq!(teams.list(&on(), true).await.unwrap().chats.len(), 3);
}

#[test]
fn ids_and_links_are_understood() {
    let target = |chat: &str, message: Option<&str>| Some(Target { chat: chat.into(), message: message.map(Into::into) });
    assert_eq!(parse_id(" teams:19:a@thread.v2/17 "), target("19:a@thread.v2", Some("17")));
    assert_eq!(parse_id("Teams:19:a@thread.v2"), target("19:a@thread.v2", None));
    assert_eq!(parse_id("https://teams.microsoft.com/l/message/19%3Aa%40thread.v2/17?context=%7B%7D"), target("19:a@thread.v2", Some("17")));
    for other in ["teams:", "https://teams.microsoft.com/l/channel/x", "https://example.com/l/message/a/1", "jira:A-1", "smb:x", "決済端末です"] {
        assert_eq!(parse_id(other), None, "{other}");
    }
}

#[test]
fn excerpts_start_near_the_first_word() {
    let long = format!("{}決済 エラー{}", "あ".repeat(300), "い".repeat(400));
    let part = excerpt(&long, &["エラー".into()]);
    assert!(part.starts_with('…') && part.ends_with('…') && part.contains("決済 エラー"), "{part}");
    assert_eq!(excerpt("short\ntext", &["none".into()]), "short text");
}

/// What the Teams app on this computer keeps: how much, how long it takes. Numbers only.
/// `cargo test --release real_teams -- --ignored --nocapture`
#[tokio::test]
#[ignore = "reads the messages of the Teams app on this computer"]
async fn real_teams_messages_are_read() {
    let teams = Teams::default();
    let started = Instant::now();
    let chats = teams.chats().await.unwrap();
    println!("read in {} ms", started.elapsed().as_millis());
    for kind in [Kind::Channel, Kind::Group, Kind::Meeting, Kind::OneToOne] {
        let of: Vec<_> = chats.iter().filter(|c| c.kind == kind).collect();
        let messages: Vec<_> = of.iter().flat_map(|c| &c.messages).collect();
        let hidden = messages.iter().filter(|m| m.said.hidden).count();
        let cut = messages.iter().filter(|m| m.said.text.contains(privacy::LEFT_OUT)).count();
        let unnamed = of.iter().filter(|c| c.name.is_empty()).count();
        let private = of.iter().filter(|c| c.private_name).count();
        println!("{kind:?}: {} chats ({unnamed} without a name, {private} with a private one), {} messages, {hidden} hidden, {cut} without their private lines", of.len(), messages.len());
    }
    for query in ["設計書", "エラー ログ", "決済 タイムアウト"] {
        let started = Instant::now();
        let text = teams.search(&on(), query, 10).await.unwrap();
        println!("{query}: {} in {} ms", text.lines().next().unwrap_or_default(), started.elapsed().as_millis());
    }
}
