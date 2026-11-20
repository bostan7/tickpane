//! Signing in to Google the way Google's guide for installed apps asks: the
//! system browser opens Google's consent page, Google sends the browser back
//! to a listener on this PC (`http://127.0.0.1:<random port>`), and the code
//! it brings is exchanged for a lasting sign-in. PKCE (S256) ties the code to
//! this app's request, and a random `state` ties the answer to this sign-in.
//!
//! The listener takes one request at a time, from this PC only, for at most
//! five minutes; it reads at most 8 KB of each request, for at most five
//! seconds, and answers only `GET /?…`. It stops after one answer it can use,
//! a failure, a cancel or the five minutes.

use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use uuid::Uuid;

use crate::diagnostics;

use super::http::{self, Body, GoogleFailure, Method, Request, Transport, CLIENT_REFUSED};
use super::{sentence, GoogleAuth, GrantedScopes, OAuthClient, SignInEntry, CALENDAR_EVENTS_SCOPE, CALENDAR_LIST_SCOPE, CALENDAR_WRITE_SCOPE, TASKS_SCOPE};

/// A sign-in waits this long for the browser.
const SIGN_IN_LIMIT: Duration = Duration::from_secs(5 * 60);
/// One request to the listener is read for at most this long.
const READ_LIMIT: Duration = Duration::from_secs(5);
/// And at most this much of it.
const MAX_HEAD: usize = 8 * 1024;
/// The access token lasts this long when Google does not say.
const DEFAULT_LASTS: Duration = Duration::from_secs(3_600);

pub const TICK_FIRST: &str = "Tick Google Tasks, Google Calendar or both first.";
pub const CLIENT_FIRST: &str = "Paste your OAuth client ID and secret first (Settings → Google).";
pub const DENIED: &str = "You did not allow Tickpane in the browser.";
pub const NOT_THIS_SIGN_IN: &str = "This answer did not belong to the sign-in Tickpane is waiting for, so it was ignored. You can close this tab.";
pub const TOO_SLOW: &str = "The sign-in took longer than 5 minutes, so it was stopped. Try again.";
pub const NO_REFRESH: &str = "Google gave no lasting sign-in. Try again.";
pub const NOTHING_ALLOWED: &str = "You did not allow Tasks or Calendar, so nothing changed.";
const NO_CODE: &str = "Google's answer held no sign-in. Try again.";
const CODE_REFUSED: &str = "Google did not accept the answer from the browser. Try again.";
const UNREACHABLE: &str = "Could not reach Google. Check your connection and try again.";
const SIGNED_IN_PAGE: &str = "Tickpane is signed in to Google. You can close this tab.";
const TRY_AGAIN_PAGE: &str = "You can close this tab and try again from Tickpane.";

/// A PKCE code verifier: 64 characters from two random UUIDs.
pub fn verifier() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

/// The S256 code challenge of a verifier: base64url of its SHA-256, without padding.
pub fn challenge(verifier: &str) -> String {
    base64url(&Sha256::digest(verifier.as_bytes()))
}

/// Base64 with the URL-safe alphabet and no padding (RFC 4648, section 5).
pub fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity((bytes.len() * 4).div_ceil(3));
    for chunk in bytes.chunks(3) {
        let at = |index: usize| u32::from(chunk.get(index).copied().unwrap_or(0));
        let triple = (at(0) << 16) | (at(1) << 8) | at(2);
        for index in 0..=chunk.len() {
            out.push(ALPHABET[((triple >> (18 - 6 * index)) & 63) as usize] as char);
        }
    }
    out
}

/// Google's consent page for this sign-in, with nothing else in its query.
/// `prompt=consent` has Google ask every time, so that it always gives a
/// lasting sign-in (a refresh token), also where an earlier one was never
/// revoked (a sign-out that could not reach Google).
pub fn consent_url(auth: &str, client_id: &str, redirect_uri: &str, scopes: &[&str], challenge: &str, state: &str) -> String {
    let value = http::query_value;
    format!(
        "{auth}?client_id={}&redirect_uri={}&response_type=code&scope={}&code_challenge={}&code_challenge_method=S256&state={}&prompt=consent",
        value(client_id),
        value(redirect_uri),
        value(&scopes.join(" ")),
        value(challenge),
        value(state)
    )
}

/// What the token endpoint answers.
#[derive(Deserialize)]
struct TokenAnswer {
    access_token: Option<String>,
    expires_in: Option<u64>,
    refresh_token: Option<String>,
    scope: Option<String>,
}

/// A fresh access token.
pub(crate) struct Fresh {
    pub token: String,
    pub lasts: Duration,
}

/// Exchanges the refresh token for an access token.
pub(crate) async fn refresh(transport: &dyn Transport, token_url: &str, client: &OAuthClient, refresh_token: &str) -> Result<Fresh, GoogleFailure> {
    let form = [("client_id", client.id.as_str()), ("client_secret", client.secret.as_str()), ("refresh_token", refresh_token), ("grant_type", "refresh_token")];
    let reply = transport.send(Request { method: Method::Post, url: token_url.to_string(), bearer: None, body: Body::Form(&form), if_match: None }).await.map_err(GoogleFailure::Network)?;
    if (200..300).contains(&reply.status) {
        let answer: TokenAnswer = serde_json::from_str(&reply.body).map_err(|error| GoogleFailure::Unreadable(error.to_string()))?;
        let token = answer.access_token.filter(|token| !token.is_empty()).ok_or_else(|| GoogleFailure::Unreadable("no access token".to_string()))?;
        return Ok(Fresh { token, lasts: answer.expires_in.map_or(DEFAULT_LASTS, Duration::from_secs) });
    }
    let error = http::oauth_error(&reply.body);
    Err(match error.as_str() {
        "invalid_grant" => GoogleFailure::SignedOut,
        "invalid_client" | "unauthorized_client" => GoogleFailure::Client,
        _ if reply.status == 429 => GoogleFailure::RateLimited { seconds: reply.retry_after.as_deref().and_then(|value| value.trim().parse().ok()).unwrap_or(1) },
        _ => {
            let (_, message) = http::google_error(&reply.body);
            GoogleFailure::Status { status: reply.status, reason: error, message }
        }
    })
}

/// Ends a sign-in at Google. A token Google no longer knows (400) counts as done.
pub(crate) async fn revoke(transport: &dyn Transport, revoke_url: &str, refresh_token: &str) -> Result<(), GoogleFailure> {
    let form = [("token", refresh_token)];
    let reply = transport.send(Request { method: Method::Post, url: revoke_url.to_string(), bearer: None, body: Body::Form(&form), if_match: None }).await.map_err(GoogleFailure::Network)?;
    match reply.status {
        200..=299 | 400 => Ok(()),
        status => {
            let (reason, message) = http::google_error(&reply.body);
            Err(GoogleFailure::Status { status, reason, message })
        }
    }
}

/// How a sign-in ended.
pub enum Outcome {
    Done(SignedIn),
    /// The sentence says why, for the user.
    Failed(String),
    /// The user stopped it.
    Cancelled,
    /// Another sign-in took its place; nobody is waiting for this one.
    Superseded,
}

/// A sign-in that went through. Deliberately without `Debug`: it holds the secret.
pub struct SignedIn {
    /// The sign-in entry's text: Google Tasks' secret.
    pub secret: String,
    pub granted: GrantedScopes,
}

/// How a sign-in ended, for the pages (`google-sign-in`). Mirrored by
/// `GoogleSignIn` in src/lib/backend.ts.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GoogleSignIn {
    pub state: SignInState,
    pub message: Option<String>,
    pub tasks_allowed: bool,
    pub calendar_allowed: bool,
    /// Adding and changing events on the user's own calendars was allowed.
    pub calendar_write_allowed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SignInState {
    Done,
    Failed,
    Cancelled,
}

/// A sign-in waiting for the browser. Dropping it ends it.
pub struct SignIn {
    auth: Arc<GoogleAuth>,
    id: u64,
    cancel: Arc<Notify>,
    listener: TcpListener,
    url: String,
    state: String,
    verifier: String,
    redirect_uri: String,
    client: OAuthClient,
    asked: GrantedScopes,
    limit: Duration,
}

impl SignIn {
    /// Starts a sign-in for Tasks, Calendar or both: the listener waits, and
    /// `url` is the consent page to open. `calendar_write` also asks to add
    /// and change events on the user's own calendars, only together with
    /// Calendar. A sign-in already waiting is cancelled. The error is a
    /// message for the user.
    pub async fn start(auth: Arc<GoogleAuth>, tasks: bool, calendar: bool, calendar_write: bool) -> Result<SignIn, String> {
        SignIn::start_within(auth, tasks, calendar, calendar_write, SIGN_IN_LIMIT).await
    }

    async fn start_within(auth: Arc<GoogleAuth>, tasks: bool, calendar: bool, calendar_write: bool, limit: Duration) -> Result<SignIn, String> {
        if !tasks && !calendar {
            return Err(TICK_FIRST.to_string());
        }
        // A test run without a stand-in for Google opens and binds nothing.
        let auth_url = match auth.urls() {
            Ok(urls) => urls.auth.clone(),
            Err(GoogleFailure::NoMock) => return Err(sentence(&format!("Could not reach Google: {}", http::NO_MOCK))),
            Err(_) => return Err(UNREACHABLE.to_string()),
        };
        let client = auth.client()?.ok_or(CLIENT_FIRST)?;
        let listener =
            TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.map_err(|error| format!("Tickpane could not get ready for the browser's answer ({error})."))?;
        let port = listener.local_addr().map_err(|error| format!("Tickpane could not get ready for the browser's answer ({error})."))?.port();
        let redirect_uri = format!("http://127.0.0.1:{port}");
        let verifier = verifier();
        let state = Uuid::new_v4().to_string();
        let asked = GrantedScopes { tasks, calendar, calendar_write: calendar && calendar_write };
        let url = consent_url(&auth_url, &client.id, &redirect_uri, &scopes_of(asked), &challenge(&verifier), &state);
        let (id, cancel) = auth.begin_sign_in();
        diagnostics::info(
            "google",
            &format!("sign-in started (tasks {}, calendar {}, calendar writes {})", yes_no(tasks), yes_no(calendar), yes_no(asked.calendar_write)),
        );
        Ok(SignIn { auth, id, cancel, listener, url, state, verifier, redirect_uri, client, asked, limit })
    }

    /// The consent page, to open again if the browser lost it.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// What the user ticked before signing in.
    pub fn asked(&self) -> GrantedScopes {
        self.asked
    }

    /// Waits for the browser's answer, exchanges its code and saves the sign-in.
    pub async fn finish(self) -> Outcome {
        let answer = tokio::select! {
            answer = receive(&self.listener, &self.state) => answer,
            _ = tokio::time::sleep(self.limit) => {
                diagnostics::warn("google", "sign-in failed (too slow)");
                return Outcome::Failed(TOO_SLOW.to_string());
            }
            _ = self.cancel.notified() => {
                return if self.auth.is_waiting(self.id) {
                    diagnostics::info("google", "sign-in cancelled");
                    Outcome::Cancelled
                } else {
                    diagnostics::info("google", "sign-in superseded by another");
                    Outcome::Superseded
                };
            }
        };
        let (callback, mut stream) = answer;
        let outcome = match callback {
            Callback::Failed(message) => Outcome::Failed(message),
            Callback::Code(code) => self.exchange(&code).await,
            // `receive` turns these away and waits on; never here.
            Callback::Stray => Outcome::Failed(NOT_THIS_SIGN_IN.to_string()),
        };
        match &outcome {
            Outcome::Done(signed) => diagnostics::info(
                "google",
                &format!(
                    "sign-in done (tasks {}, calendar {}, calendar writes {} granted)",
                    yes_no(signed.granted.tasks),
                    yes_no(signed.granted.calendar),
                    yes_no(signed.granted.calendar_write)
                ),
            ),
            Outcome::Failed(message) => diagnostics::warn("google", &format!("sign-in failed ({})", failure_kind(message))),
            Outcome::Cancelled | Outcome::Superseded => {}
        }
        match &outcome {
            Outcome::Done(_) => respond(&mut stream, 200, "OK", &page(&[SIGNED_IN_PAGE])).await,
            Outcome::Failed(message) => respond(&mut stream, 400, "Bad Request", &page(&[message, TRY_AGAIN_PAGE])).await,
            Outcome::Cancelled | Outcome::Superseded => {}
        }
        outcome
    }

    /// Exchanges the code for a lasting sign-in, keeps it and revokes the one it replaces.
    async fn exchange(&self, code: &str) -> Outcome {
        let token_url = match self.auth.urls() {
            Ok(urls) => urls.token.clone(),
            Err(_) => return Outcome::Failed(UNREACHABLE.to_string()),
        };
        let form = [
            ("code", code),
            ("client_id", self.client.id.as_str()),
            ("client_secret", self.client.secret.as_str()),
            ("redirect_uri", self.redirect_uri.as_str()),
            ("grant_type", "authorization_code"),
            ("code_verifier", self.verifier.as_str()),
        ];
        let request = Request { method: Method::Post, url: token_url, bearer: None, body: Body::Form(&form), if_match: None };
        let reply = match self.auth.transport().send(request).await {
            Ok(reply) => reply,
            Err(_) => return Outcome::Failed(UNREACHABLE.to_string()),
        };
        if !(200..300).contains(&reply.status) {
            let error = http::oauth_error(&reply.body);
            return Outcome::Failed(match error.as_str() {
                "invalid_client" | "unauthorized_client" => {
                    self.auth.client_refused();
                    CLIENT_REFUSED.to_string()
                }
                "invalid_grant" => CODE_REFUSED.to_string(),
                "" if reply.status >= 500 => format!("Google had a problem signing you in (it answered {}). Try again.", reply.status),
                other => format!("Google did not sign you in ({}).", tidy(other)),
            });
        }
        let Ok(answer) = serde_json::from_str::<TokenAnswer>(&reply.body) else {
            return Outcome::Failed(NO_REFRESH.to_string());
        };
        let Some(refresh_token) = answer.refresh_token.filter(|token| !token.is_empty()) else {
            return Outcome::Failed(NO_REFRESH.to_string());
        };
        let scope = answer.scope.unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
        let granted = GrantedScopes::of(&scope);
        if !granted.any() {
            // Nothing usable: the sign-in Google made is ended again, and nothing here changes.
            let revoke_url = self.auth.urls().map(|urls| urls.revoke.clone());
            if let Ok(revoke_url) = revoke_url {
                if revoke(self.auth.transport(), &revoke_url, &refresh_token).await.is_err() {
                    eprintln!("google: a sign-in that allowed nothing could not be revoked");
                }
            }
            return Outcome::Failed(NOTHING_ALLOWED.to_string());
        }
        let entry = SignInEntry { v: 1, refresh_token, client_id: self.client.id.clone(), scope };
        let secret = entry.text();
        let access = answer.access_token.filter(|token| !token.is_empty()).map(|token| (token, answer.expires_in.map_or(DEFAULT_LASTS, Duration::from_secs)));
        let previous = match self.auth.adopt(entry, access) {
            Ok(previous) => previous,
            Err(message) => return Outcome::Failed(message),
        };
        if let Some(previous) = previous {
            if let Err(error) = self.auth.revoke(&previous.text()).await {
                eprintln!("google: the sign-in this one replaces could not be revoked ({})", error.describe(crate::source::SourceKind::GoogleTasks));
            }
        }
        Outcome::Done(SignedIn { secret, granted })
    }
}

/// The permissions a sign-in asks for: Tasks, the two read-only ones of
/// Calendar, and with Calendar the one to write events on the user's own
/// calendars.
fn scopes_of(asked: GrantedScopes) -> Vec<&'static str> {
    let mut scopes = Vec::new();
    if asked.tasks {
        scopes.push(TASKS_SCOPE);
    }
    if asked.calendar {
        scopes.extend([CALENDAR_LIST_SCOPE, CALENDAR_EVENTS_SCOPE]);
        if asked.calendar_write {
            scopes.push(CALENDAR_WRITE_SCOPE);
        }
    }
    scopes
}

fn yes_no(value: bool) -> &'static str {
    if value {
        "yes"
    } else {
        "no"
    }
}

/// Which way a sign-in failed, in a word for the log: never the sentence,
/// which may carry Google's own error text.
fn failure_kind(message: &str) -> &'static str {
    if message == TOO_SLOW {
        "too slow"
    } else if message == UNREACHABLE {
        "unreachable"
    } else if message == CLIENT_REFUSED {
        "client refused"
    } else if message == CODE_REFUSED {
        "code refused"
    } else if message == NO_REFRESH {
        "no lasting sign-in"
    } else if message == NOTHING_ALLOWED {
        "nothing allowed"
    } else if message == NOT_THIS_SIGN_IN {
        "not this sign-in"
    } else {
        "other"
    }
}

impl Drop for SignIn {
    fn drop(&mut self) {
        self.auth.end_sign_in(self.id);
    }
}

/// What the browser brought.
#[derive(Debug, PartialEq)]
enum Callback {
    Code(String),
    /// Why it cannot be used, for the user.
    Failed(String),
    /// Not this sign-in's answer (no state, or another one): it is turned
    /// away and the wait goes on, so that a stray request or a page that
    /// guesses the port cannot end the sign-in.
    Stray,
}

/// Waits for the one request that answers the sign-in, answering anything
/// else with 404. Returns what it brought and the connection to answer on.
async fn receive(listener: &TcpListener, state: &str) -> (Callback, TcpStream) {
    loop {
        let mut stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(error) => {
                eprintln!("google: the sign-in listener could not take a connection ({error})");
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };
        let Ok(head) = tokio::time::timeout(READ_LIMIT, read_head(&mut stream)).await else {
            continue;
        };
        if head.is_empty() {
            continue;
        }
        match query_of(&head).map(|query| callback_of(&query, state)) {
            Some(Callback::Stray) => respond(&mut stream, 400, "Bad Request", &page(&[NOT_THIS_SIGN_IN])).await,
            Some(callback) => return (callback, stream),
            None => respond(&mut stream, 404, "Not Found", &page(&["Not found."])).await,
        }
    }
}

/// Reads a request's head: up to the blank line, the end of the connection, or `MAX_HEAD` bytes.
async fn read_head(stream: &mut TcpStream) -> Vec<u8> {
    let mut head = Vec::new();
    let mut buffer = [0u8; 1024];
    while head.len() < MAX_HEAD {
        let room = (MAX_HEAD - head.len()).min(buffer.len());
        match stream.read(&mut buffer[..room]).await {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                head.extend_from_slice(&buffer[..read]);
                if head.windows(4).any(|window| window == b"\r\n\r\n") || head.windows(2).any(|window| window == b"\n\n") {
                    break;
                }
            }
        }
    }
    head
}

/// The query of a `GET /?…` request; `None` for anything else.
fn query_of(head: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(head).ok()?;
    let line = text.split_once('\n')?.0.trim_end_matches('\r');
    let mut parts = line.split(' ');
    let (method, target, version) = (parts.next()?, parts.next()?, parts.next()?);
    if method != "GET" || !version.starts_with("HTTP/") || parts.next().is_some() {
        return None;
    }
    target.strip_prefix("/?").map(str::to_string)
}

/// What a query from the browser means for the sign-in waiting with `state`.
fn callback_of(query: &str, state: &str) -> Callback {
    let pairs: Vec<(String, String)> = query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            (http::decode(name), http::decode(value))
        })
        .collect();
    let get = |name: &str| pairs.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str());
    // The state first: Google sends it back with an error too.
    if get("state") != Some(state) {
        return Callback::Stray;
    }
    if let Some(error) = get("error") {
        return Callback::Failed(if error == "access_denied" { DENIED.to_string() } else { format!("Google did not sign you in ({}).", tidy(error)) });
    }
    match get("code").filter(|code| !code.is_empty()) {
        Some(code) => Callback::Code(code.to_string()),
        None => Callback::Failed(NO_CODE.to_string()),
    }
}

/// An error code from Google, kept to the characters such codes have.
fn tidy(code: &str) -> String {
    let kept: String = code.chars().filter(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.')).take(64).collect();
    if kept.is_empty() {
        "no reason given".to_string()
    } else {
        kept
    }
}

/// A small page for the browser: no outside resources, every text escaped.
fn page(lines: &[&str]) -> String {
    let paragraphs: String = lines.iter().map(|line| format!("<p>{}</p>", escape(line))).collect();
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><title>Tickpane</title></head>\
         <body style=\"font-family:system-ui,sans-serif;margin:3em auto;max-width:36em;padding:0 1em;line-height:1.5\">{paragraphs}</body></html>"
    )
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

/// Answers the browser and closes the connection. A browser that has gone is no matter.
async fn respond(stream: &mut TcpStream, status: u16, reason: &str, body: &str) {
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\
         X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; style-src 'unsafe-inline'\r\n\r\n",
        body.len()
    );
    let write = async {
        stream.write_all(head.as_bytes()).await?;
        stream.write_all(body.as_bytes()).await?;
        stream.shutdown().await
    };
    let _ = tokio::time::timeout(READ_LIMIT, write).await;
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpStream as StdStream;

    use serde_json::json;

    use super::*;
    use crate::credentials::MemoryStore;
    use crate::google::http::script::{self, Script};
    use crate::google::http::Reply;
    use crate::google::sign_in_entry;
    use crate::google::testing::{self, CLIENT_ID, CLIENT_SECRET};

    fn run<T>(future: impl std::future::Future<Output = T>) -> T {
        tauri::async_runtime::block_on(future)
    }

    #[test]
    fn pkce_gives_rfc_7636_s_example_challenge() {
        assert_eq!(challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        let made = verifier();
        assert_eq!(made.len(), 64);
        assert!(made.chars().all(|character| character.is_ascii_hexdigit()));
        assert_ne!(verifier(), made);
        // RFC 4648's test vectors, in the URL-safe alphabet without padding.
        for (bytes, text) in [("", ""), ("f", "Zg"), ("fo", "Zm8"), ("foo", "Zm9v"), ("foob", "Zm9vYg"), ("fooba", "Zm9vYmE"), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64url(bytes.as_bytes()), text);
        }
        assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
    }

    #[test]
    fn the_consent_url_asks_for_exactly_what_was_ticked() {
        let url = consent_url("https://accounts.google.com/o/oauth2/v2/auth", CLIENT_ID, "http://127.0.0.1:50123", &[TASKS_SCOPE, CALENDAR_LIST_SCOPE], "abc-_", "s1");
        assert_eq!(
            url,
            "https://accounts.google.com/o/oauth2/v2/auth?client_id=test-client.apps.googleusercontent.com&redirect_uri=http%3A%2F%2F127.0.0.1%3A50123\
             &response_type=code&scope=https%3A%2F%2Fwww.googleapis.com%2Fauth%2Ftasks%20https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fcalendar.calendarlist.readonly\
             &code_challenge=abc-_&code_challenge_method=S256&state=s1&prompt=consent"
        );
    }

    #[test]
    fn the_write_permission_is_asked_for_only_with_calendar() {
        let auth = testing::auth(&testing::store(None), &Arc::new(Script::new()));
        let scope_of = |tasks: bool, calendar: bool, calendar_write: bool| {
            let pending = run(SignIn::start(auth.clone(), tasks, calendar, calendar_write)).unwrap();
            (parameter(pending.url(), "scope"), pending.asked())
        };
        let (scope, asked) = scope_of(true, true, true);
        assert_eq!(scope, format!("{TASKS_SCOPE} {CALENDAR_LIST_SCOPE} {CALENDAR_EVENTS_SCOPE} {CALENDAR_WRITE_SCOPE}"));
        assert_eq!(asked, GrantedScopes { tasks: true, calendar: true, calendar_write: true });
        let (scope, asked) = scope_of(false, true, true);
        assert_eq!(scope, format!("{CALENDAR_LIST_SCOPE} {CALENDAR_EVENTS_SCOPE} {CALENDAR_WRITE_SCOPE}"));
        assert!(asked.calendar_write);
        // Calendar ticked, writes not: only the two read-only permissions.
        let (scope, asked) = scope_of(true, true, false);
        assert_eq!(scope, format!("{TASKS_SCOPE} {CALENDAR_LIST_SCOPE} {CALENDAR_EVENTS_SCOPE}"));
        assert!(!asked.calendar_write);
        // Writes ticked without Calendar: not asked for.
        let (scope, asked) = scope_of(true, false, true);
        assert_eq!(scope, TASKS_SCOPE);
        assert_eq!(asked, GrantedScopes { tasks: true, calendar: false, calendar_write: false });
        // The consent page asks for it, encoded like the others.
        let scopes = scopes_of(GrantedScopes { tasks: false, calendar: true, calendar_write: true });
        let url = consent_url("https://accounts.google.com/o/oauth2/v2/auth", CLIENT_ID, "http://127.0.0.1:1", &scopes, "c", "s");
        assert!(
            url.contains(
                "&scope=https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fcalendar.calendarlist.readonly%20https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fcalendar.events.readonly\
                 %20https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fcalendar.events.owned&"
            ),
            "{url}"
        );
        assert!(!auth.status().signing_in);
    }

    #[test]
    fn a_sign_in_with_the_write_permission_keeps_it_and_one_without_it_has_none() {
        let full = format!("{CALENDAR_LIST_SCOPE} {CALENDAR_EVENTS_SCOPE} {CALENDAR_WRITE_SCOPE}");
        let read_only = format!("{CALENDAR_LIST_SCOPE} {CALENDAR_EVENTS_SCOPE}");
        // The second: granular consent, the write box left unticked in Google's page.
        for (granted, write) in [(full, true), (read_only, false)] {
            let script = Arc::new(Script::new().on(Method::Post, "/token", vec![token_answer(&granted)]));
            let auth = testing::auth(&testing::store(None), &script);
            let pending = run(SignIn::start(auth.clone(), false, true, true)).unwrap();
            let url = pending.url().to_string();
            let (state, port) = (parameter(&url, "state"), port_of(&url));
            let browser = std::thread::spawn(move || browser(port, &format!("GET /?state={state}&code=c HTTP/1.1\r\n\r\n")));
            let Outcome::Done(done) = run(pending.finish()) else { panic!("not signed in") };
            assert!(browser.join().unwrap().contains(SIGNED_IN_PAGE));
            assert_eq!(done.granted, GrantedScopes { tasks: false, calendar: true, calendar_write: write });
            let status = auth.status();
            assert!(status.calendar_allowed && !status.tasks_allowed);
            assert_eq!(status.calendar_write_allowed, write);
        }
    }

    #[test]
    fn only_a_get_of_the_root_with_a_query_counts() {
        assert_eq!(query_of(b"GET /?state=a&code=b HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").as_deref(), Some("state=a&code=b"));
        assert_eq!(query_of(b"GET /?x HTTP/1.0\n\n").as_deref(), Some("x"));
        for odd in [
            &b"GET /favicon.ico HTTP/1.1\r\n\r\n"[..],
            b"POST /?code=b HTTP/1.1\r\n\r\n",
            b"GET / HTTP/1.1\r\n\r\n",
            b"GET /?a HTTP/1.1 extra\r\n\r\n",
            b"GET /?a\r\n\r\n",
            b"GET /?a HTTP/1.1",
            b"\xff\xfe",
        ] {
            assert_eq!(query_of(odd), None, "{:?}", String::from_utf8_lossy(odd));
        }
    }

    #[test]
    fn what_the_browser_brings_is_read_in_order_error_state_code() {
        assert_eq!(callback_of("state=s1&code=4%2F0Ab&scope=x", "s1"), Callback::Code("4/0Ab".into()));
        assert_eq!(callback_of("error=access_denied&state=s1", "s1"), Callback::Failed(DENIED.into()));
        assert_eq!(callback_of("error=server_error&state=s1", "s1"), Callback::Failed("Google did not sign you in (server_error).".into()));
        assert_eq!(callback_of("state=s1&error=%3Cscript%3E", "s1"), Callback::Failed("Google did not sign you in (script).".into()));
        // Without this sign-in's state nothing counts, an error neither: it is turned away.
        assert_eq!(callback_of("state=s2&code=c", "s1"), Callback::Stray);
        assert_eq!(callback_of("code=c", "s1"), Callback::Stray);
        assert_eq!(callback_of("error=access_denied", "s1"), Callback::Stray);
        assert_eq!(callback_of("error=x&state=s2", "s1"), Callback::Stray);
        assert_eq!(callback_of("state=s1", "s1"), Callback::Failed(NO_CODE.into()));
    }

    #[test]
    fn the_page_for_the_browser_escapes_every_text() {
        let shown = page(&["<b>\"Tom\" & 'Ann'</b>"]);
        assert!(shown.contains("<p>&lt;b&gt;&quot;Tom&quot; &amp; &#39;Ann&#39;&lt;/b&gt;</p>"), "{shown}");
        assert!(!shown.contains("http"), "no outside resources: {shown}");
    }

    // ------------------------------------------------------------ the flow, in this process

    /// Plays the browser: sends `request` to the listener and returns the whole answer.
    fn browser(port: u16, request: &str) -> String {
        let mut stream = StdStream::connect(("127.0.0.1", port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut answer = String::new();
        let _ = stream.read_to_string(&mut answer);
        answer
    }

    fn parameter(url: &str, name: &str) -> String {
        let query = url.split_once('?').unwrap().1;
        query.split('&').find_map(|pair| pair.strip_prefix(&format!("{name}="))).map(http::decode).unwrap()
    }

    fn port_of(url: &str) -> u16 {
        parameter(url, "redirect_uri").rsplit(':').next().unwrap().parse().unwrap()
    }

    fn token_answer(scope: &str) -> Reply {
        script::ok(json!({ "access_token": "access-new", "expires_in": 3599, "refresh_token": "refresh-new", "scope": scope, "token_type": "Bearer" }))
    }

    /// Starts a sign-in, plays the browser with `query` (the state is added
    /// when it has `{state}`), and returns the outcome and the browser's page.
    fn sign_in_with(auth: &Arc<GoogleAuth>, tasks: bool, calendar: bool, query: &str) -> (Outcome, String) {
        let pending = run(SignIn::start(auth.clone(), tasks, calendar, false)).unwrap();
        let url = pending.url().to_string();
        let request = format!("GET /?{} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n", query.replace("{state}", &parameter(&url, "state")));
        let port = port_of(&url);
        let browser = std::thread::spawn(move || {
            // Another tab's request first: not the answer, and not the end of the wait.
            let favicon = super::tests::browser(port, "GET /favicon.ico HTTP/1.1\r\n\r\n");
            assert!(favicon.starts_with("HTTP/1.1 404"), "{favicon}");
            super::tests::browser(port, &request)
        });
        let outcome = run(pending.finish());
        (outcome, browser.join().unwrap())
    }

    #[test]
    fn a_sign_in_exchanges_the_code_with_the_verifier_and_keeps_what_google_granted() {
        let script = Arc::new(
            Script::new()
                .on(Method::Post, "/token", vec![token_answer(&format!("{TASKS_SCOPE} {CALENDAR_LIST_SCOPE} {CALENDAR_EVENTS_SCOPE}"))])
                .on(Method::Post, "/revoke", vec![script::ok(json!({}))]),
        );
        // Signed in before, with another refresh token: it is revoked once the new one is kept.
        let store = testing::store(Some(("refresh-old", TASKS_SCOPE)));
        let auth = testing::auth(&store, &script);
        let pending = run(SignIn::start(auth.clone(), true, true, false)).unwrap();
        assert!(auth.status().signing_in);
        let url = pending.url().to_string();
        assert!(url.starts_with("http://google.test/o/oauth2/v2/auth?client_id=test-client.apps.googleusercontent.com&redirect_uri=http%3A%2F%2F127.0.0.1%3A"));
        assert_eq!(parameter(&url, "response_type"), "code");
        assert_eq!(parameter(&url, "code_challenge_method"), "S256");
        assert_eq!(parameter(&url, "scope"), format!("{TASKS_SCOPE} {CALENDAR_LIST_SCOPE} {CALENDAR_EVENTS_SCOPE}"));
        let names: Vec<&str> = url.split_once('?').unwrap().1.split('&').map(|pair| pair.split('=').next().unwrap()).collect();
        assert_eq!(names, ["client_id", "redirect_uri", "response_type", "scope", "code_challenge", "code_challenge_method", "state", "prompt"]);
        assert_eq!(parameter(&url, "prompt"), "consent");

        let (state, port) = (parameter(&url, "state"), port_of(&url));
        let browser = std::thread::spawn(move || browser(port, &format!("GET /?state={state}&code=4%2F0AbCd&scope=x HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")));
        let outcome = run(pending.finish());
        let page = browser.join().unwrap();
        assert!(page.starts_with("HTTP/1.1 200 OK\r\n"), "{page}");
        for header in ["Content-Type: text/html; charset=utf-8", "Cache-Control: no-store", "Connection: close"] {
            assert!(page.contains(header), "{header}: {page}");
        }
        assert!(page.contains(SIGNED_IN_PAGE));
        let Outcome::Done(done) = outcome else { panic!("not signed in") };
        assert_eq!(done.granted, GrantedScopes { tasks: true, calendar: true, calendar_write: false });

        let sent = script.sent();
        assert_eq!(sent[0].path, "/token");
        let form = |name| sent[0].form(name).unwrap().to_string();
        assert_eq!(form("code"), "4/0AbCd");
        assert_eq!(form("grant_type"), "authorization_code");
        assert_eq!((form("client_id"), form("client_secret")), (CLIENT_ID.to_string(), CLIENT_SECRET.to_string()));
        assert_eq!(form("redirect_uri"), format!("http://127.0.0.1:{port}"));
        assert_eq!(challenge(&form("code_verifier")), parameter(&url, "code_challenge"));
        // The old sign-in is revoked; the new one is the entry, and its access token is in memory.
        assert_eq!((sent[1].path.as_str(), sent[1].form("token")), ("/revoke", Some("refresh-old")));
        assert_eq!(store.secret(sign_in_entry(true)), Some(done.secret.clone()));
        assert!(done.secret.contains(r#""refreshToken":"refresh-new""#));
        assert_eq!(run(auth.access_token(&done.secret)).unwrap(), "access-new");
        let status = auth.status();
        assert!(status.signed_in && status.tasks_allowed && status.calendar_allowed && !status.signing_in);
        assert_eq!(script.sent().len(), 2);
    }

    #[test]
    fn a_denial_another_sign_in_s_answer_or_a_refusal_fails_and_changes_nothing() {
        let script = Arc::new(Script::new().on(Method::Post, "/token", vec![token_answer(TASKS_SCOPE)]));
        let store = testing::store(None);
        let auth = testing::auth(&store, &script);

        let (outcome, page) = sign_in_with(&auth, true, false, "error=access_denied&state={state}");
        assert!(matches!(outcome, Outcome::Failed(message) if message == DENIED));
        assert!(page.starts_with("HTTP/1.1 400") && page.contains(DENIED) && page.contains(TRY_AGAIN_PAGE), "{page}");

        // Another sign-in's answer, or a page guessing the port, is turned away and the wait goes on:
        // the real answer after it still ends the sign-in.
        let pending = run(SignIn::start(auth.clone(), true, false, false)).unwrap();
        let url = pending.url().to_string();
        let (port, state) = (port_of(&url), parameter(&url, "state"));
        let browser = std::thread::spawn(move || {
            let stray = super::tests::browser(port, "GET /?error=access_denied&state=someone-else HTTP/1.1\r\n\r\n");
            let real = super::tests::browser(port, &format!("GET /?error=access_denied&state={state} HTTP/1.1\r\n\r\n"));
            (stray, real)
        });
        let outcome = run(pending.finish());
        let (stray, real) = browser.join().unwrap();
        assert!(stray.starts_with("HTTP/1.1 400") && stray.contains("did not belong to the sign-in"), "{stray}");
        assert!(matches!(outcome, Outcome::Failed(message) if message == DENIED));
        assert!(real.contains(DENIED), "{real}");

        // Nothing was exchanged or saved.
        assert!(script.sent().is_empty());
        assert!(store.secret(sign_in_entry(true)).is_none());
        assert!(!auth.status().signing_in);
    }

    #[test]
    fn google_s_answers_that_cannot_be_kept_fail_with_their_reason() {
        let cases: Vec<(Reply, &str)> = vec![
            (script::oauth(401, "invalid_client"), CLIENT_REFUSED),
            (script::oauth(400, "invalid_grant"), CODE_REFUSED),
            (script::ok(json!({ "access_token": "a", "expires_in": 3599, "scope": TASKS_SCOPE })), NO_REFRESH),
            (token_answer(CALENDAR_EVENTS_SCOPE), NOTHING_ALLOWED),
        ];
        for (reply, expected) in cases {
            let script = Arc::new(Script::new().on(Method::Post, "/token", vec![reply]).on(Method::Post, "/revoke", vec![script::ok(json!({}))]));
            let store = testing::store(None);
            let auth = testing::auth(&store, &script);
            let (outcome, page) = sign_in_with(&auth, true, true, "state={state}&code=c");
            assert!(matches!(&outcome, Outcome::Failed(message) if message == expected), "{expected}");
            assert!(page.contains(&escape(expected)), "{page}");
            assert!(store.secret(sign_in_entry(true)).is_none(), "{expected}");
            if expected == NOTHING_ALLOWED {
                // What Google made for nothing is ended again.
                assert_eq!(script.sent()[1].form("token"), Some("refresh-new"));
            }
            if expected == CLIENT_REFUSED {
                assert_eq!(auth.status().problem.as_deref(), Some(CLIENT_REFUSED));
            }
        }
    }

    #[test]
    fn a_sign_in_needs_a_tick_and_a_client_and_can_be_cancelled_replaced_or_run_out_of_time() {
        let script = Arc::new(Script::new());
        let auth = testing::auth(&Arc::new(MemoryStore::default()), &script);
        assert_eq!(run(SignIn::start(auth.clone(), false, false, false)).err().as_deref(), Some(TICK_FIRST));
        // The write permission alone is not something to sign in for.
        assert_eq!(run(SignIn::start(auth.clone(), false, false, true)).err().as_deref(), Some(TICK_FIRST));
        assert_eq!(run(SignIn::start(auth.clone(), true, false, false)).err().as_deref(), Some(CLIENT_FIRST));

        let auth = testing::auth(&testing::store(None), &script);
        // Cancelled by the user.
        let pending = run(SignIn::start(auth.clone(), true, false, false)).unwrap();
        auth.cancel_sign_in();
        assert!(matches!(run(pending.finish()), Outcome::Cancelled));
        assert!(!auth.status().signing_in);

        // Replaced by another sign-in: the first ends quietly, the second waits on.
        let first = run(SignIn::start(auth.clone(), true, false, false)).unwrap();
        let second = run(SignIn::start(auth.clone(), false, true, false)).unwrap();
        assert!(matches!(run(first.finish()), Outcome::Superseded));
        assert!(auth.status().signing_in);
        drop(second);
        assert!(!auth.status().signing_in);

        // Out of time.
        let pending = run(SignIn::start_within(auth.clone(), true, false, false, Duration::from_millis(100))).unwrap();
        assert!(matches!(run(pending.finish()), Outcome::Failed(message) if message == TOO_SLOW));
        assert!(script.sent().is_empty());

        // A test run without a stand-in for Google binds and opens nothing.
        let none = Arc::new(GoogleAuth::with_transport(testing::store(None), true, Err(http::NO_MOCK.to_string()), script.clone(), script::QUICK));
        assert_eq!(run(SignIn::start(none.clone(), true, false, false)).err().as_deref(), Some("Could not reach Google: this test run has no mock address for Google."));
        assert!(!none.status().signing_in);
    }

    #[test]
    fn a_silent_connection_or_an_oversized_request_does_not_end_the_wait() {
        let script = Arc::new(Script::new().on(Method::Post, "/token", vec![token_answer(TASKS_SCOPE)]));
        let auth = testing::auth(&testing::store(None), &script);
        let pending = run(SignIn::start(auth.clone(), true, false, false)).unwrap();
        let url = pending.url().to_string();
        let (state, port) = (parameter(&url, "state"), port_of(&url));
        let browser = std::thread::spawn(move || {
            // A request head over 8 KB without its end: not a GET of the root with a query.
            let long = format!("GET /x{} HTTP/1.1\r\n", "a".repeat(9_000));
            let mut stream = StdStream::connect(("127.0.0.1", port)).unwrap();
            let _ = stream.write_all(long.as_bytes());
            drop(stream);
            // A connection that closes at once.
            drop(StdStream::connect(("127.0.0.1", port)).unwrap());
            browser(port, &format!("GET /?state={state}&code=c HTTP/1.1\r\n\r\n"))
        });
        assert!(matches!(run(pending.finish()), Outcome::Done(_)));
        assert!(browser.join().unwrap().contains(SIGNED_IN_PAGE));
    }

    #[test]
    fn refreshing_tells_a_refused_token_from_a_refused_client() {
        let client = OAuthClient { id: CLIENT_ID.into(), secret: CLIENT_SECRET.into() };
        let answer = |reply: Reply| {
            let script = Script::new().on(Method::Post, "/token", vec![reply]);
            run(refresh(&script, "http://google.test/token", &client, "r")).map(|fresh| fresh.token)
        };
        assert_eq!(answer(script::access("a")).unwrap(), "a");
        assert_eq!(answer(script::oauth(400, "invalid_grant")).unwrap_err(), GoogleFailure::SignedOut);
        assert_eq!(answer(script::oauth(401, "invalid_client")).unwrap_err(), GoogleFailure::Client);
        assert_eq!(answer(script::oauth(400, "unauthorized_client")).unwrap_err(), GoogleFailure::Client);
        assert!(matches!(answer(script::oauth(503, "temporarily_unavailable")).unwrap_err(), GoogleFailure::Status { status: 503, .. }));
        let lost = Script::new().on_results(Method::Post, "/token", vec![Err("no connection".into())]);
        assert_eq!(run(refresh(&lost, "http://google.test/token", &client, "r")).map(|fresh| fresh.token).unwrap_err(), GoogleFailure::Network("no connection".into()));
    }
}
