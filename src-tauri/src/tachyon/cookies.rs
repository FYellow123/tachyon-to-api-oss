//! The session cookies, kept in memory only.

use reqwest::header::{HeaderMap, SET_COOKIE};

/// The session cookies, kept in memory and rolled forward from Set-Cookie.
#[derive(Default)]
pub(super) struct CookieJar {
    cookies: Vec<(String, String)>,
}

impl CookieJar {
    pub(super) fn header(&self) -> String {
        self.cookies.iter().map(|(name, value)| format!("{name}={value}")).collect::<Vec<_>>().join("; ")
    }

    pub(super) fn replace(&mut self, header: &str) {
        self.cookies = header
            .split(';')
            .filter_map(|part| {
                let (name, value) = part.trim().split_once('=')?;
                (!name.is_empty()).then(|| (name.to_string(), value.to_string()))
            })
            .collect();
    }

    pub(super) fn update(&mut self, headers: &HeaderMap) {
        for raw in headers.get_all(SET_COOKIE).iter().filter_map(|v| v.to_str().ok()) {
            let Some((name, value, expired)) = parse_set_cookie(raw) else { continue };
            let existing = self.cookies.iter().position(|(n, _)| *n == name);
            match (existing, expired) {
                (Some(i), true) => {
                    self.cookies.remove(i);
                }
                (Some(i), false) => self.cookies[i].1 = value,
                (None, false) => self.cookies.push((name, value)),
                (None, true) => {}
            }
        }
    }
}

/// (name, value, expired) of a Set-Cookie header.
fn parse_set_cookie(raw: &str) -> Option<(String, String, bool)> {
    match cookie::Cookie::parse(raw) {
        Ok(cookie) => {
            let now = cookie::time::OffsetDateTime::now_utc();
            let expired = cookie.value().is_empty()
                || cookie.max_age().is_some_and(|age| age.is_zero() || age.is_negative())
                || cookie.expires_datetime().is_some_and(|at| at <= now);
            Some((cookie.name().to_string(), cookie.value().to_string(), expired))
        }
        Err(_) => {
            let first = raw.split(';').next()?;
            let (name, value) = first.trim().split_once('=')?;
            let name = name.trim();
            (!name.is_empty()).then(|| (name.to_string(), value.to_string(), value.is_empty()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::HeaderValue;

    fn header_map(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in pairs {
            headers.append(*name, HeaderValue::from_str(value).unwrap());
        }
        headers
    }

    #[test]
    fn cookie_jar_rolls_and_expires() {
        let mut jar = CookieJar::default();
        jar.replace("a=1; b=2");
        jar.update(&header_map(&[
            ("set-cookie", "a=9; Path=/; HttpOnly"),
            ("set-cookie", "b=; Max-Age=0"),
            ("set-cookie", "c=3; Expires=Thu, 01 Jan 1970 00:00:00 GMT"),
            ("set-cookie", "d=4; Max-Age=3600"),
        ]));
        assert_eq!(jar.header(), "a=9; d=4");
    }
}
