use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

fn scratch() -> PathBuf {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("tachyon-requests-test-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn clients_are_told_apart_by_user_agent() {
    assert_eq!(client_of("claude-cli/2.1.3 (external, cli)"), "claude_code");
    assert_eq!(client_of("opencode/1.0.2 ai-sdk/anthropic/2.0"), "opencode");
    assert_eq!(client_of("curl/8.0"), "other");
    assert_eq!(client_of(""), "other");
}

#[test]
fn only_the_first_end_counts() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = seen.clone();
    let observer: Observer = Arc::new(move |r: &Record| sink.lock().unwrap().push(r.state));
    let track = Track::new(Record::new("abcd1234", "claude-cli/2", "claude-opus-5-5", true), Some(observer));
    track.update(|r| r.model = Some("CLAUDE_OPUS_5_5".into()));
    track.finish(State::Done, |r| r.output_chars = 10);
    track.finish(State::Disconnected, |_| {});
    track.update(|r| r.output_chars = 99);
    assert_eq!(*seen.lock().unwrap(), [State::Running, State::Running, State::Done]);
    let record = track.snapshot();
    assert_eq!(record.output_chars, 10);
    assert!(record.duration_ms.is_some());
}

#[test]
fn ended_requests_are_kept_per_day_and_running_ones_shown() {
    let dir = scratch();
    let log = RequestLog::new(dir.clone());
    let mut first = Record::new("aaaa0001", "", "m", false);
    first.started = "2026-10-29T09:00:00.000+09:00".into();
    first.state = State::Done;
    log.observe(&first);
    let mut second = Record::new("aaaa0002", "", "m", false);
    second.started = "2026-10-30T09:00:00.000+09:00".into();
    log.observe(&second); // running
    let mut third = second.clone();
    third.id = "aaaa0003".into();
    third.started = "2026-10-30T10:00:00.000+09:00".into();
    third.state = State::Error;
    log.observe(&third);

    assert_eq!(log.days(), ["2026-10-30", "2026-10-29"]);
    let ids: Vec<String> = log.day("2026-10-30").into_iter().map(|r| r.id).collect();
    assert_eq!(ids, ["aaaa0003", "aaaa0002"]);
    second.state = State::Done;
    log.observe(&second);
    let states: Vec<State> = log.day("2026-10-30").into_iter().map(|r| r.state).collect();
    assert_eq!(states, [State::Error, State::Done]);
    assert_eq!(log.day("2026-10-29")[0], first);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn old_days_are_pruned() {
    let dir = scratch();
    std::fs::create_dir_all(&dir).unwrap();
    let today = chrono::Local::now().date_naive();
    for age in [0, 6, 7, 30] {
        let day = (today - chrono::Duration::days(age)).format("%Y-%m-%d");
        std::fs::write(dir.join(format!("{day}.jsonl")), "").unwrap();
    }
    std::fs::write(dir.join("notes.txt"), "").unwrap();
    let log = RequestLog::new(dir.clone());
    assert_eq!(log.prune(), 2);
    assert_eq!(log.days().len(), 2);
    assert!(dir.join("notes.txt").exists());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn dumps_are_found_by_request_id() {
    let dir = scratch();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("20261030-100102_abcd1234_prompt.txt"), "the prompt").unwrap();
    std::fs::write(dir.join("20261030-100110_abcd1234_output.txt"), "the output").unwrap();
    std::fs::write(dir.join("20261030-100110_ffff0000_output.txt"), "another").unwrap();
    assert_eq!(find_dumps(&dir, "abcd1234"), (Some("the prompt".into()), Some("the output".into())));
    assert_eq!(find_dumps(&dir, "00000000"), (None, None));
    let _ = std::fs::remove_dir_all(dir);
}
