use super::*;

fn answered() -> Option<Problem> {
    Some(Problem::new("knowledge.answered").arg("service", "Backlog").arg("status", 404))
}

#[test]
fn a_login_that_cannot_succeed_is_given_up() {
    let start = Instant::now();
    let at = |seconds| start + Duration::from_secs(seconds);
    let mut trouble = Trouble::default();
    assert!(trouble.seen("Backlog", answered(), at(0)).is_none());
    assert!(trouble.seen("Backlog", answered(), at(5)).is_none());
    assert_eq!(trouble.seen("Backlog", answered(), at(10)).unwrap().to_string(), "Backlog answered 404");

    // Cookies that change fast: many checks in a moment are not enough.
    let mut trouble = Trouble::default();
    assert!((0..9).all(|second| trouble.seen("Backlog", answered(), at(second)).is_none()));
    // Neither are two slow ones.
    let mut trouble = Trouble::default();
    assert!((0..2).all(|check| trouble.seen("Backlog", answered(), at(check * 60)).is_none()));
}

#[test]
fn a_user_who_is_still_logging_in_is_waited_for() {
    let start = Instant::now();
    let at = |seconds| start + Duration::from_secs(seconds);
    let mut trouble = Trouble::default();
    assert!((0..60).all(|check| trouble.seen("Backlog", None, at(check * 5)).is_none()));
    // An error that went away starts over.
    assert!(trouble.seen("Backlog", answered(), at(300)).is_none());
    assert!(trouble.seen("Backlog", answered(), at(305)).is_none());
    assert!(trouble.seen("Backlog", None, at(310)).is_none());
    assert!(trouble.seen("Backlog", answered(), at(315)).is_none());
}

#[test]
fn only_a_window_back_from_the_login_site_counts_as_logged_in() {
    let base = url::Url::parse("https://x.backlog.com/").unwrap();
    let on = |url: &str| not_recognized("Backlog", Some(&url::Url::parse(url).unwrap()), &base).is_some();
    assert!(on("https://x.backlog.com/dashboard"));
    assert!(!on("https://apps.nulab.com/signin"));
    assert!(!on("about:blank"));
    assert!(not_recognized("Backlog", None, &base).is_none(), "nothing is shown yet");
}

#[test]
fn a_window_that_left_the_login_page_may_be_logged_in() {
    let base = url::Url::parse("https://x.com/wiki/").unwrap();
    let left = |url: &str| left_login(Service::Confluence, Some(&url::Url::parse(url).unwrap()), &base);
    assert!(!left("https://x.com/wiki/login.action"));
    assert!(!left("https://x.com/wiki/login.action?os_destination=%2F"));
    assert!(left("https://x.com/wiki/index.action"));
    assert!(!left("https://sso.example.com/"));
    assert!(!left("about:blank"));
    assert!(!left_login(Service::Confluence, None, &base));
}
