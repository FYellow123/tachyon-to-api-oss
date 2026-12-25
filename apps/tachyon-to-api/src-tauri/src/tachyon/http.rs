//! Requests to Tachyon with the session cookies: connection retries, logging in again when the
//! session is rejected, and the few plain API calls (who am I, workspace GETs).

use std::sync::atomic::Ordering;
use std::time::Instant;

use reqwest::header::{COOKIE, ORIGIN, REFERER};
use reqwest::{Method, RequestBuilder, Response};
use serde_json::Value;

use crate::problem::Problem;

use app_shared::error_chain;

use super::{error_text, ErrorKind, LoginError, TachyonClient, TachyonError, CONNECT_RETRIES, CONNECT_RETRY_FOR, CONNECT_RETRY_STEP};

impl TachyonClient {
    pub(super) fn cookie_header(&self) -> String {
        self.inner.cookies.lock().expect("cookie lock").header()
    }

    fn base(&self, path: &str) -> String {
        format!("{}{path}", self.inner.settings.base_url)
    }

    pub(super) fn ws(&self, path: &str) -> String {
        self.base(&format!("/api/v2/workspaces/{}{path}", self.inner.settings.workspace))
    }

    fn request(&self, method: Method, url: &str, cookie: &str) -> RequestBuilder {
        let base = &self.inner.settings.base_url;
        self.inner
            .http
            .request(method, url)
            .header(COOKIE, cookie)
            .header(ORIGIN, base)
            .header(REFERER, format!("{base}/chats/new"))
    }

    /// Send with the current cookie; on an auth failure log in again once and retry.
    /// `login: false`: without a working session it fails instead of logging in (a login may
    /// wait minutes for the user in its window).
    async fn authed_with(&self, build: impl Fn(&str) -> RequestBuilder, login: bool) -> Result<Response, TachyonError> {
        for attempt in 0..2 {
            let mut cookie = self.cookie_header();
            if !cookie.is_empty() {
                let response = self.send_retrying(|| build(&cookie)).await?;
                self.inner.cookies.lock().expect("cookie lock").update(response.headers());
                let status = response.status();
                if status.as_u16() != 401 && !status.is_redirection() {
                    return Ok(response);
                }
                // A rejection can still roll the session cookies (Tachyon did when it redirected
                // /api/chats to /login). Compare against those, or refresh_login skips the login.
                cookie = self.cookie_header();
            }
            if !login {
                return Err(TachyonError::auth_expired(Problem::new("tachyon.no_login")));
            }
            if attempt == 0 {
                self.refresh_login(&cookie).await?;
            }
        }
        Err(TachyonError::auth_expired(Problem::new("tachyon.still_rejected")))
    }

    /// Retry failures that happen before the request reaches Tachyon (e.g. the corporate
    /// proxy's intermittent 407), so a retry can never run a request twice.
    pub(super) async fn send_retrying(&self, build: impl Fn() -> RequestBuilder) -> Result<Response, TachyonError> {
        let retry_for = self.inner.retry_delay * CONNECT_RETRY_FOR;
        let started = Instant::now();
        let mut attempt = 0;
        loop {
            let sent = Instant::now();
            match crate::net::traced(build().send().await, sent) {
                Ok(response) => return Ok(response),
                Err(e) if e.is_connect() => {
                    attempt += 1;
                    if attempt >= CONNECT_RETRIES && started.elapsed() >= retry_for {
                        let problem = Problem::new("tachyon.unreachable").because_chain(&e);
                        return Err(TachyonError {
                            status: 502,
                            message: format!("cannot reach Tachyon ({})", error_chain(&e)),
                            kind: Some(ErrorKind::Unreachable),
                            problem: Some(problem),
                        });
                    }
                    log::warn!("cannot reach Tachyon ({}); retrying", error_chain(&e));
                    tokio::time::sleep(self.inner.retry_delay * attempt.min(CONNECT_RETRY_STEP)).await;
                }
                Err(e) => return Err(TachyonError::of(502, Problem::new("tachyon.request").because_chain(&e))),
            }
        }
    }

    async fn refresh_login(&self, rejected_cookie: &str) -> Result<(), TachyonError> {
        let _guard = self.inner.login_lock.lock().await;
        if self.is_signed_out() {
            return Err(TachyonError::signed_out());
        }
        if self.cookie_header() != rejected_cookie {
            return Ok(()); // refreshed meanwhile by another request
        }
        log::info!("Tachyon cookie missing or expired; logging in");
        self.log_in().await
    }

    /// Call with login_lock held.
    async fn log_in(&self) -> Result<(), TachyonError> {
        let login = if self.is_signed_out() { self.inner.auth.login_in_window() } else { self.inner.auth.login() };
        self.take(login.await)
    }

    /// Keep a login's cookies. A login the user declined logs out: nothing asks them again.
    fn take(&self, login: Result<String, LoginError>) -> Result<(), TachyonError> {
        match login {
            Ok(header) => {
                self.inner.cookies.lock().expect("cookie lock").replace(&header);
                Ok(())
            }
            Err(LoginError::Declined) => {
                self.inner.signed_out.store(true, Ordering::SeqCst);
                Err(TachyonError::signed_out())
            }
            Err(LoginError::Failed(e)) => Err(TachyonError::auth_expired(e)),
        }
    }

    /// Log in if that takes nobody's input, else stay logged out: for a start after the user
    /// closed the login window in an earlier run.
    pub async fn login_silently(&self) -> Result<(), TachyonError> {
        let _guard = self.inner.login_lock.lock().await;
        let login = self.inner.auth.login_silently().await;
        // Whatever kept it from working, the user is not asked.
        self.take(login.map_err(|_| LoginError::Declined))
    }

    pub(super) async fn call(&self, method: Method, url: &str, body: Option<&Value>) -> Result<Response, TachyonError> {
        self.call_with(method, url, body, true).await
    }

    /// Builds a request (with its JSON body, if any) for the session cookie it is given.
    fn builder<'a>(&'a self, method: Method, url: &'a str, body: Option<&'a Value>) -> impl Fn(&str) -> RequestBuilder + 'a {
        move |cookie| {
            let request = self.request(method.clone(), url, cookie);
            match body {
                Some(body) => request.json(body),
                None => request,
            }
        }
    }

    pub(super) async fn call_with(&self, method: Method, url: &str, body: Option<&Value>, login: bool) -> Result<Response, TachyonError> {
        let response = self.authed_with(self.builder(method, url, body), login).await?;
        let status = response.status().as_u16();
        if status >= 400 {
            let body = response.text().await.unwrap_or_default();
            return Err(TachyonError::new(status, error_text(&body)));
        }
        Ok(response)
    }

    pub(super) async fn call_json(&self, method: Method, url: &str, body: Option<&Value>) -> Result<Value, TachyonError> {
        self.call_json_with(method, url, body, true).await
    }

    pub(super) async fn call_json_with(&self, method: Method, url: &str, body: Option<&Value>, login: bool) -> Result<Value, TachyonError> {
        let response = self.call_with(method, url, body, login).await?;
        response
            .json()
            .await
            .map_err(|e| TachyonError::of(502, Problem::new("tachyon.bad_json").because_chain(&e)))
    }

    pub async fn me(&self) -> Result<Value, TachyonError> {
        self.call_json(Method::GET, &self.ws("/users/me"), None).await
    }

    /// Log in again now, even if the session still works or the user logged out.
    pub async fn login_again(&self) -> Result<(), TachyonError> {
        let cookie = self.cookie_header();
        let _guard = self.inner.login_lock.lock().await;
        if self.is_signed_out() || self.cookie_header() == cookie {
            self.log_in().await?;
        } // else: refreshed meanwhile by another request
        self.inner.signed_out.store(false, Ordering::SeqCst);
        Ok(())
    }

    /// GET a workspace API path (with its query), e.g. "/credits/me/usage-summary".
    pub async fn workspace_get(&self, path: &str) -> Result<Value, TachyonError> {
        self.call_json(Method::GET, &self.ws(path), None).await
    }

    /// Debug builds: any call to the workspace API as it is, for experiments against the real
    /// service (server/debug.rs). Returns (status, body) for an error status too.
    #[cfg(debug_assertions)]
    pub async fn workspace_raw(&self, method: Method, path: &str, body: Option<&Value>) -> Result<(u16, String), TachyonError> {
        let url = self.ws(path);
        let response = self.authed_with(self.builder(method, &url, body), true).await?;
        let status = response.status().as_u16();
        Ok((status, response.text().await.unwrap_or_default()))
    }
}
