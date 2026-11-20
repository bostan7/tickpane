//! Signing in to Microsoft the way the identity platform's guide for native
//! apps asks: the system browser opens Microsoft's consent page, Microsoft
//! sends the browser back to a listener on this PC
//! (`http://localhost:<random port>`, `loopback.rs`), and the code it brings
//! is exchanged for a lasting sign-in. PKCE (S256) ties the code to this
//! app's request, a random `state` ties the answer to this sign-in, and the
//! app registration is a public client: no secret is ever sent.
//!
//! The id_token Microsoft gives (for `openid`) is read for one thing, its
//! `tid`, which tells a personal account from a work or school one; nothing
//! else of it is read or kept, and it is never logged, shown or saved.

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::Notify;
use uuid::Uuid;

use super::http::{self, Body, MicrosoftFailure, Method, Reply, Request, Transport, MICROSOFT_CLIENT_REFUSED, MICROSOFT_PUBLIC_CLIENT, NO_MOCK};
use super::{sentence, Account, AppRegistration, ClientRefusal, GrantedScopes, MicrosoftAuth, SignInEntry};
use crate::diagnostics;
pub use crate::google::oauth::SignInState;
use crate::google::oauth::{challenge, verifier};
use crate::loopback::{self, Callback, Listener};

/// A sign-in waits this long for the browser.
const SIGN_IN_LIMIT: Duration = Duration::from_secs(5 * 60);
/// The access token lasts this long when Microsoft does not say.
const DEFAULT_LASTS: Duration = Duration::from_secs(3_600);
/// The numbered error of a token request that needs a client secret: the
/// app registration's redirect is set up for the web.
const SECRET_WANTED: &str = "AADSTS7000218";

pub const TICK_FIRST: &str = "Tick Microsoft To Do, Outlook Calendar or both first.";
pub const CLIENT_FIRST: &str = "Paste your Application (client) ID first (Settings → Microsoft).";
pub const TOO_SLOW: &str = "The sign-in took longer than 5 minutes, so it was stopped. Try again.";
pub const NO_REFRESH: &str = "Microsoft gave no lasting sign-in. Try again.";
pub const NOTHING_ALLOWED: &str = "You did not allow To Do or Calendar, so nothing changed.";
const CODE_REFUSED: &str = "Microsoft did not accept the answer from the browser. Try again.";
const UNREACHABLE: &str = "Could not reach Microsoft. Check your connection and try again.";
const SIGNED_IN_PAGE: &str = "Tickpane is signed in to Microsoft. You can close this tab.";
/// How the sentences name the service.
const PROVIDER: &str = "Microsoft";

/// Microsoft's consent page for this sign-in, with exactly these parameters
/// in this order. `prompt=select_account` lets the user pick the account
/// every time, so that signing in again can change it.
pub fn consent_url(authorize: &str, client_id: &str, redirect_uri: &str, scopes: &[&str], state: &str, challenge: &str) -> String {
    let value = crate::google::http::query_value;
    format!(
        "{authorize}?client_id={}&response_type=code&redirect_uri={}&response_mode=query&scope={}&state={}&code_challenge={}&code_challenge_method=S256&prompt=select_account",
        value(client_id),
        value(redirect_uri),
        value(&scopes.join(" ")),
        value(state),
        value(challenge)
    )
}

/// What the token endpoint answers. Deliberately without `Debug`.
#[derive(Deserialize)]
struct TokenAnswer {
    access_token: Option<String>,
    expires_in: Option<u64>,
    refresh_token: Option<String>,
    scope: Option<String>,
    id_token: Option<String>,
}

/// A fresh access token, and the refresh token that replaces the one used.
pub struct Fresh {
    pub token: String,
    pub lasts: Duration,
    /// Microsoft gives a new one with every refresh; `None` when this answer did not.
    pub refresh_token: Option<String>,
}

/// Exchanges the refresh token for an access token (and a new refresh token).
pub async fn refresh(transport: &dyn Transport, token_url: &str, client_id: &str, refresh_token: &str, scope: &str) -> Result<Fresh, MicrosoftFailure> {
    let form = [("client_id", client_id), ("grant_type", "refresh_token"), ("refresh_token", refresh_token), ("scope", scope)];
    let request = Request { method: Method::Post, url: token_url.to_string(), bearer: None, prefer: &[], body: Body::Form(&form) };
    let reply = transport.send(request).await.map_err(MicrosoftFailure::Network)?;
    if (200..300).contains(&reply.status) {
        let answer: TokenAnswer = serde_json::from_str(&reply.body).map_err(|error| MicrosoftFailure::Unreadable(error.to_string()))?;
        let token = answer.access_token.filter(|token| !token.is_empty()).ok_or_else(|| MicrosoftFailure::Unreadable("no access token".to_string()))?;
        return Ok(Fresh { token, lasts: answer.expires_in.map_or(DEFAULT_LASTS, Duration::from_secs), refresh_token: answer.refresh_token.filter(|token| !token.is_empty()) });
    }
    Err(refresh_failure(&reply))
}

/// Why the token endpoint refused a refresh.
fn refresh_failure(reply: &Reply) -> MicrosoftFailure {
    let (error, description) = http::microsoft_error(&reply.body);
    match error.as_str() {
        // The refresh token is no good any more, or Microsoft wants the user back in the browser.
        "invalid_grant" | "interaction_required" | "consent_required" => MicrosoftFailure::SignedOut,
        "invalid_client" | "unauthorized_client" if description.contains(SECRET_WANTED) => MicrosoftFailure::PublicClient,
        "invalid_client" | "unauthorized_client" => MicrosoftFailure::Client,
        _ if reply.status == 429 => MicrosoftFailure::RateLimited { seconds: reply.retry_after.as_deref().and_then(|value| value.trim().parse().ok()).unwrap_or(1) },
        _ => MicrosoftFailure::Status { status: reply.status, code: error, message: description },
    }
}

/// Whose account an id_token is for, by its `tid` claim alone: the middle
/// part is decoded and only `tid` is read. Anything unreadable is `None`.
/// The token is not checked: it came straight from the token endpoint, and
/// only decides which web addresses open.
pub fn account_of(id_token: Option<&str>) -> Option<Account> {
    let payload = id_token?.split('.').nth(1)?;
    let bytes = base64url_decode(payload)?;
    let claims: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    Account::of_tenant(claims.get("tid")?.as_str()?)
}

/// Base64 in the URL-safe alphabet, padding or none (the standard alphabet's
/// two characters are taken too). `None` for anything else.
fn base64url_decode(text: &str) -> Option<Vec<u8>> {
    let text = text.trim_end_matches('=');
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    // A single character left over holds no whole byte.
    (bits < 6).then_some(out)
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
    /// The sign-in entry's text: Microsoft To Do's secret.
    pub secret: String,
    pub granted: GrantedScopes,
    pub account: Option<Account>,
}

/// How a sign-in ended, for the pages (`microsoft-sign-in`). Mirrored by
/// `MicrosoftSignIn` in src/lib/backend.ts.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MicrosoftSignIn {
    pub state: SignInState,
    pub message: Option<String>,
    pub tasks_allowed: bool,
    pub calendar_allowed: bool,
}

/// A sign-in waiting for the browser. Dropping it ends it.
pub struct SignIn {
    auth: Arc<MicrosoftAuth>,
    id: u64,
    cancel: Arc<Notify>,
    listener: Listener,
    url: String,
    state: String,
    verifier: String,
    redirect_uri: String,
    client: AppRegistration,
    asked: GrantedScopes,
    /// The permissions asked for, space-separated, as sent.
    scope: String,
    limit: Duration,
}

impl SignIn {
    /// Starts a sign-in for To Do, Outlook Calendar or both: the listener
    /// waits, and `url` is the consent page to open. A sign-in already
    /// waiting is cancelled. The error is a message for the user.
    pub async fn start(auth: Arc<MicrosoftAuth>, tasks: bool, calendar: bool) -> Result<SignIn, String> {
        SignIn::start_within(auth, tasks, calendar, SIGN_IN_LIMIT).await
    }

    async fn start_within(auth: Arc<MicrosoftAuth>, tasks: bool, calendar: bool, limit: Duration) -> Result<SignIn, String> {
        if !tasks && !calendar {
            return Err(TICK_FIRST.to_string());
        }
        // A test run without a stand-in for Microsoft opens and binds nothing.
        let urls = match auth.urls() {
            Ok(urls) => urls.clone(),
            Err(MicrosoftFailure::NoMock) => return Err(sentence(&format!("Could not reach Microsoft: {NO_MOCK}"))),
            Err(_) => return Err(UNREACHABLE.to_string()),
        };
        let client = auth.client().ok_or(CLIENT_FIRST)?;
        let listener = loopback::bind().await?;
        // Microsoft takes `localhost` for a desktop app's redirect, on any port; not 127.0.0.1.
        let redirect_uri = format!("http://localhost:{}", listener.port());
        let verifier = verifier();
        let state = Uuid::new_v4().to_string();
        let asked = GrantedScopes { tasks, calendar };
        let scopes = asked.asked_scopes();
        let url = consent_url(&urls.authorize(&client.tenant), &client.client_id, &redirect_uri, &scopes, &state, &challenge(&verifier));
        let (id, cancel) = auth.begin_sign_in();
        diagnostics::info("microsoft", &format!("sign-in started (tasks {}, calendar {})", yes_no(tasks), yes_no(calendar)));
        Ok(SignIn { auth, id, cancel, listener, url, state, verifier, redirect_uri, client, asked, scope: scopes.join(" "), limit })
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
            answer = loopback::receive(&self.listener, &self.state, PROVIDER) => answer,
            _ = tokio::time::sleep(self.limit) => {
                diagnostics::warn("microsoft", "sign-in failed (too slow)");
                return Outcome::Failed(TOO_SLOW.to_string());
            }
            _ = self.cancel.notified() => {
                return if self.auth.is_waiting(self.id) {
                    diagnostics::info("microsoft", "sign-in cancelled");
                    Outcome::Cancelled
                } else {
                    diagnostics::info("microsoft", "sign-in superseded by another");
                    Outcome::Superseded
                };
            }
        };
        let (callback, mut stream) = answer;
        let outcome = match callback {
            Callback::Failed(message) => Outcome::Failed(message),
            Callback::Code(code) => self.exchange(&code).await,
            // `receive` turns these away and waits on; never here.
            Callback::Stray => Outcome::Failed(loopback::NOT_THIS_SIGN_IN.to_string()),
        };
        match &outcome {
            Outcome::Done(signed) => diagnostics::info(
                "microsoft",
                &format!(
                    "sign-in done (tasks {}, calendar {} granted; account {})",
                    yes_no(signed.granted.tasks),
                    yes_no(signed.granted.calendar),
                    Account::word(signed.account)
                ),
            ),
            Outcome::Failed(message) => diagnostics::warn("microsoft", &format!("sign-in failed ({})", failure_kind(message))),
            Outcome::Cancelled | Outcome::Superseded => {}
        }
        match &outcome {
            Outcome::Done(_) => loopback::respond(&mut stream, 200, "OK", &loopback::page(&[SIGNED_IN_PAGE])).await,
            Outcome::Failed(message) => loopback::respond(&mut stream, 400, "Bad Request", &loopback::page(&[message, loopback::TRY_AGAIN_PAGE])).await,
            Outcome::Cancelled | Outcome::Superseded => {}
        }
        outcome
    }

    /// Exchanges the code for a lasting sign-in and keeps it. No secret is sent.
    async fn exchange(&self, code: &str) -> Outcome {
        let token_url = match self.auth.urls() {
            Ok(urls) => urls.token(&self.client.tenant),
            Err(_) => return Outcome::Failed(UNREACHABLE.to_string()),
        };
        let form = [
            ("client_id", self.client.client_id.as_str()),
            ("scope", self.scope.as_str()),
            ("code", code),
            ("redirect_uri", self.redirect_uri.as_str()),
            ("grant_type", "authorization_code"),
            ("code_verifier", self.verifier.as_str()),
        ];
        let request = Request { method: Method::Post, url: token_url, bearer: None, prefer: &[], body: Body::Form(&form) };
        let reply = match self.auth.transport().send(request).await {
            Ok(reply) => reply,
            Err(_) => return Outcome::Failed(UNREACHABLE.to_string()),
        };
        if !(200..300).contains(&reply.status) {
            return Outcome::Failed(self.refused(&reply));
        }
        let Ok(answer) = serde_json::from_str::<TokenAnswer>(&reply.body) else {
            return Outcome::Failed(NO_REFRESH.to_string());
        };
        let Some(refresh_token) = answer.refresh_token.filter(|token| !token.is_empty()) else {
            return Outcome::Failed(NO_REFRESH.to_string());
        };
        // Without a `scope` in the answer, Microsoft granted what was asked.
        let given = answer.scope.as_deref().map(|scope| scope.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|scope| !scope.is_empty());
        let scope = given.unwrap_or_else(|| self.scope.clone());
        let granted = GrantedScopes::of(&scope);
        if !granted.any() {
            // Nothing usable; there is no way to end the sign-in Microsoft made, and nothing here changes.
            return Outcome::Failed(NOTHING_ALLOWED.to_string());
        }
        let account = account_of(answer.id_token.as_deref());
        let entry = SignInEntry {
            v: 1,
            id: Uuid::new_v4().to_string(),
            refresh_token,
            client_id: self.client.client_id.clone(),
            tenant: self.client.tenant.clone(),
            scope,
            account,
        };
        let secret = entry.text();
        let access = answer.access_token.filter(|token| !token.is_empty()).map(|token| (token, answer.expires_in.map_or(DEFAULT_LASTS, Duration::from_secs)));
        if let Err(message) = self.auth.adopt(entry, access) {
            return Outcome::Failed(message);
        }
        Outcome::Done(SignedIn { secret, granted, account })
    }

    /// The sentence for a token endpoint that refused the code.
    fn refused(&self, reply: &Reply) -> String {
        let (error, description) = http::microsoft_error(&reply.body);
        match error.as_str() {
            "invalid_client" | "unauthorized_client" => {
                let refusal = if description.contains(SECRET_WANTED) { ClientRefusal::PublicClient } else { ClientRefusal::Client };
                // A lasting problem only when no earlier sign-in stands; else the outcome alone says it.
                self.auth.client_refused_at_sign_in(refusal);
                refusal.sentence().to_string()
            }
            "invalid_grant" => CODE_REFUSED.to_string(),
            _ if reply.status >= 500 => format!("Microsoft had a problem signing you in (it answered {}). Try again.", reply.status),
            other => {
                let numbered = loopback::aadsts(&description).map(|code| format!(", {code}")).unwrap_or_default();
                format!("Microsoft did not sign you in ({}{numbered}).", loopback::tidy(other))
            }
        }
    }
}

fn yes_no(value: bool) -> &'static str {
    if value {
        "yes"
    } else {
        "no"
    }
}

/// Which way a sign-in failed, in a word for the log: never the sentence,
/// which may carry Microsoft's own error text.
fn failure_kind(message: &str) -> &'static str {
    match message {
        TOO_SLOW => "too slow",
        UNREACHABLE => "unreachable",
        MICROSOFT_CLIENT_REFUSED => "registration refused",
        MICROSOFT_PUBLIC_CLIENT => "secret asked for",
        CODE_REFUSED => "code refused",
        NO_REFRESH => "no lasting sign-in",
        NOTHING_ALLOWED => "nothing allowed",
        loopback::DENIED => "denied",
        loopback::NOT_THIS_SIGN_IN => "not this sign-in",
        _ => "other",
    }
}

impl Drop for SignIn {
    fn drop(&mut self) {
        self.auth.end_sign_in(self.id);
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpStream as StdStream;

    use serde_json::json;

    use super::*;
    use crate::credentials::MemoryStore;
    use crate::google::http::decode;
    use crate::google::oauth::base64url;
    use crate::microsoft::http::script::{self, Script};
    use crate::microsoft::testing::{self, CLIENT_ID};
    use crate::microsoft::{sign_in_entry, Api, MicrosoftUrls, CALENDAR_SCOPE, PERSONAL_TENANT, TASKS_SCOPE};

    const TOKEN: &str = "/common/oauth2/v2.0/token";
    const WORK_TENANT: &str = "72f988bf-86f1-41af-91ab-2d7cd011db47";

    fn run<T>(future: impl std::future::Future<Output = T>) -> T {
        tauri::async_runtime::block_on(future)
    }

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
        query.split('&').find_map(|pair| pair.strip_prefix(&format!("{name}="))).map(decode).unwrap()
    }

    fn port_of(url: &str) -> u16 {
        parameter(url, "redirect_uri").rsplit(':').next().unwrap().parse().unwrap()
    }

    /// An unsigned id_token with these claims.
    fn id_token(claims: serde_json::Value) -> String {
        format!("{}.{}.", base64url(br#"{"alg":"none","typ":"JWT"}"#), base64url(claims.to_string().as_bytes()))
    }

    fn token_answer(scope: Option<&str>, tid: &str) -> Reply {
        let mut body = json!({
            "token_type": "Bearer", "expires_in": 3599, "ext_expires_in": 3599, "access_token": "access-new", "refresh_token": "refresh-new",
            "id_token": id_token(json!({ "tid": tid, "aud": CLIENT_ID, "ver": "2.0", "name": "Ana Example", "preferred_username": "ana@example.com" }))
        });
        if let Some(scope) = scope {
            body["scope"] = json!(scope);
        }
        script::ok(body)
    }

    /// Starts a sign-in, plays the browser with `query` (the state is put in
    /// for `{state}`), and returns the outcome and the browser's page.
    fn sign_in_with(auth: &Arc<MicrosoftAuth>, tasks: bool, calendar: bool, query: &str) -> (Outcome, String) {
        let pending = run(SignIn::start(auth.clone(), tasks, calendar)).unwrap();
        let url = pending.url().to_string();
        let request = format!("GET /?{} HTTP/1.1\r\nHost: localhost\r\n\r\n", query.replace("{state}", &parameter(&url, "state")));
        let port = port_of(&url);
        let page = std::thread::spawn(move || {
            // Another tab's request first: not the answer, and not the end of the wait.
            let favicon = super::tests::browser(port, "GET /favicon.ico HTTP/1.1\r\n\r\n");
            assert!(favicon.starts_with("HTTP/1.1 404"), "{favicon}");
            super::tests::browser(port, &request)
        });
        let outcome = run(pending.finish());
        (outcome, page.join().unwrap())
    }

    #[test]
    fn the_consent_url_has_exactly_these_parameters_in_this_order() {
        let url = consent_url(
            "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
            CLIENT_ID,
            "http://localhost:50123",
            &["offline_access", "openid", TASKS_SCOPE],
            "s1",
            "abc-_",
        );
        assert_eq!(
            url,
            "https://login.microsoftonline.com/common/oauth2/v2.0/authorize?client_id=11111111-2222-4333-8444-555555555555&response_type=code\
             &redirect_uri=http%3A%2F%2Flocalhost%3A50123&response_mode=query&scope=offline_access%20openid%20https%3A%2F%2Fgraph.microsoft.com%2FTasks.ReadWrite\
             &state=s1&code_challenge=abc-_&code_challenge_method=S256&prompt=select_account"
        );
    }

    #[test]
    fn a_sign_in_exchanges_the_code_without_a_secret_and_keeps_the_grant_and_the_account() {
        let script = Arc::new(Script::new().on(Method::Post, TOKEN, vec![token_answer(Some(&format!("{TASKS_SCOPE} {CALENDAR_SCOPE} openid")), PERSONAL_TENANT)]));
        let store = testing::store(None);
        let auth = testing::auth(&store, &script);
        let pending = run(SignIn::start(auth.clone(), true, true)).unwrap();
        assert!(auth.status().signing_in);
        let url = pending.url().to_string();
        assert!(url.starts_with("http://microsoft.test/common/oauth2/v2.0/authorize?client_id=11111111-2222-4333-8444-555555555555&response_type=code&redirect_uri=http%3A%2F%2Flocalhost%3A"), "{url}");
        let names: Vec<&str> = url.split_once('?').unwrap().1.split('&').map(|pair| pair.split('=').next().unwrap()).collect();
        assert_eq!(names, ["client_id", "response_type", "redirect_uri", "response_mode", "scope", "state", "code_challenge", "code_challenge_method", "prompt"]);
        assert_eq!(parameter(&url, "scope"), format!("offline_access openid {TASKS_SCOPE} {CALENDAR_SCOPE}"));
        assert_eq!(parameter(&url, "prompt"), "select_account");
        assert_eq!(parameter(&url, "response_mode"), "query");
        let redirect = parameter(&url, "redirect_uri");
        assert!(redirect.starts_with("http://localhost:") && !redirect.ends_with('/'), "{redirect}");

        // Microsoft's redirect comes back with a slash before the query.
        let (state, port) = (parameter(&url, "state"), port_of(&url));
        let page = std::thread::spawn(move || browser(port, &format!("GET /?code=M.C5_BAY.2.U.a%2Bb&state={state} HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n")));
        let outcome = run(pending.finish());
        let page = page.join().unwrap();
        assert!(page.starts_with("HTTP/1.1 200 OK\r\n") && page.contains(SIGNED_IN_PAGE), "{page}");
        let Outcome::Done(done) = outcome else { panic!("not signed in") };
        assert_eq!(done.granted, GrantedScopes { tasks: true, calendar: true });
        assert_eq!(done.account, Some(Account::Personal));

        let sent = script.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].form_names(), ["client_id", "scope", "code", "redirect_uri", "grant_type", "code_verifier"]);
        let form = |name| sent[0].form(name).unwrap().to_string();
        assert_eq!(form("code"), "M.C5_BAY.2.U.a+b");
        assert_eq!(form("grant_type"), "authorization_code");
        assert_eq!(form("client_id"), CLIENT_ID);
        assert_eq!(form("scope"), format!("offline_access openid {TASKS_SCOPE} {CALENDAR_SCOPE}"));
        assert_eq!(form("redirect_uri"), redirect);
        assert_eq!(challenge(&form("code_verifier")), parameter(&url, "code_challenge"));
        assert!(sent[0].form("client_secret").is_none());

        // The entry: a new id, the registration, what was granted and whose account; nothing of the id_token.
        let saved = store.secret(sign_in_entry(true)).unwrap();
        assert_eq!(saved, done.secret);
        let entry = SignInEntry::read(&saved).unwrap();
        assert_eq!(entry.id.len(), 36);
        assert_eq!((entry.refresh_token.as_str(), entry.client_id.as_str(), entry.tenant.as_str()), ("refresh-new", CLIENT_ID, "common"));
        assert_eq!(entry.scope, format!("{TASKS_SCOPE} {CALENDAR_SCOPE} openid"));
        for kept_out in ["Ana", "ana@example.com", "idToken", "id_token", PERSONAL_TENANT] {
            assert!(!saved.contains(kept_out), "{kept_out}: {saved}");
        }
        assert!(saved.ends_with(r#""account":"personal"}"#), "{saved}");
        // Its access token is in memory: no refresh for the first call.
        assert_eq!(run(auth.access_token(&done.secret, Api::Todo)).unwrap(), "access-new");
        let status = auth.status();
        assert!(status.signed_in && status.tasks_allowed && status.calendar_allowed && !status.signing_in);
        assert_eq!(status.account, Some(Account::Personal));
        assert_eq!(script.sent().len(), 1);
    }

    #[test]
    fn what_was_granted_comes_from_the_answer_or_without_one_from_what_was_asked() {
        for (scope, tasks, calendar, granted, account) in [
            (Some("Tasks.ReadWrite openid"), true, true, GrantedScopes { tasks: true, calendar: false }, Some(Account::Work)),
            (None, false, true, GrantedScopes { tasks: false, calendar: true }, Some(Account::Work)),
            (Some("  "), true, false, GrantedScopes { tasks: true, calendar: false }, Some(Account::Work)),
        ] {
            let script = Arc::new(Script::new().on(Method::Post, TOKEN, vec![token_answer(scope, WORK_TENANT)]));
            let store = testing::store(None);
            let auth = testing::auth(&store, &script);
            let (outcome, _) = sign_in_with(&auth, tasks, calendar, "code=c&state={state}");
            let Outcome::Done(done) = outcome else { panic!("{scope:?}") };
            assert_eq!((done.granted, done.account), (granted, account), "{scope:?}");
            let entry = SignInEntry::read(&store.secret(sign_in_entry(true)).unwrap()).unwrap();
            if scope.is_none() {
                assert_eq!(entry.scope, format!("offline_access openid {CALENDAR_SCOPE}"));
            }
        }
    }

    #[test]
    fn a_denial_another_sign_in_s_answer_or_a_refusal_fails_and_changes_nothing() {
        let script = Arc::new(Script::new().on(Method::Post, TOKEN, vec![token_answer(Some(TASKS_SCOPE), PERSONAL_TENANT)]));
        let store = testing::store(None);
        let auth = testing::auth(&store, &script);

        let (outcome, page) = sign_in_with(&auth, true, false, "error=access_denied&error_description=AADSTS65004%3A+User+declined.&state={state}");
        assert!(matches!(outcome, Outcome::Failed(message) if message == loopback::DENIED));
        assert!(page.starts_with("HTTP/1.1 400") && page.contains(loopback::DENIED) && page.contains(loopback::TRY_AGAIN_PAGE), "{page}");
        let (outcome, _) = sign_in_with(&auth, true, false, "error=invalid_request&error_description=AADSTS90014%3A+missing&state={state}");
        assert!(matches!(outcome, Outcome::Failed(message) if message == "Microsoft did not sign you in (invalid_request, AADSTS90014)."));

        // Another sign-in's answer is turned away and the wait goes on.
        let pending = run(SignIn::start(auth.clone(), true, false)).unwrap();
        let url = pending.url().to_string();
        let (port, state) = (port_of(&url), parameter(&url, "state"));
        let pages = std::thread::spawn(move || {
            let stray = browser(port, "GET /?code=stolen&state=someone-else HTTP/1.1\r\n\r\n");
            let real = browser(port, &format!("GET /?error=access_denied&state={state} HTTP/1.1\r\n\r\n"));
            (stray, real)
        });
        let outcome = run(pending.finish());
        let (stray, real) = pages.join().unwrap();
        assert!(stray.starts_with("HTTP/1.1 400") && stray.contains("did not belong to the sign-in"), "{stray}");
        assert!(matches!(outcome, Outcome::Failed(message) if message == loopback::DENIED));
        assert!(real.contains(loopback::DENIED));

        // Nothing was exchanged or saved.
        assert!(script.sent().is_empty());
        assert!(store.secret(sign_in_entry(true)).is_none());
        assert!(!auth.status().signing_in);
    }

    #[test]
    fn microsoft_s_answers_that_cannot_be_kept_fail_with_their_reason() {
        let cases: Vec<(Reply, String)> = vec![
            (script::oauth(401, "invalid_client", 7000215), MICROSOFT_CLIENT_REFUSED.to_string()),
            (script::oauth(400, "unauthorized_client", 700016), MICROSOFT_CLIENT_REFUSED.to_string()),
            (script::oauth(401, "invalid_client", 7000218), MICROSOFT_PUBLIC_CLIENT.to_string()),
            (script::oauth(400, "invalid_grant", 70008), CODE_REFUSED.to_string()),
            (script::oauth(400, "invalid_scope", 70011), "Microsoft did not sign you in (invalid_scope, AADSTS70011).".to_string()),
            (script::oauth(503, "temporarily_unavailable", 1), "Microsoft had a problem signing you in (it answered 503). Try again.".to_string()),
            (Reply { status: 502, body: "<html>Bad gateway</html>".into(), ..Reply::default() }, "Microsoft had a problem signing you in (it answered 502). Try again.".to_string()),
            (script::ok(json!({ "access_token": "a", "expires_in": 3599, "scope": TASKS_SCOPE })), NO_REFRESH.to_string()),
            (script::ok(json!("not an object")), NO_REFRESH.to_string()),
            (token_answer(Some("openid offline_access User.Read"), PERSONAL_TENANT), NOTHING_ALLOWED.to_string()),
        ];
        for (reply, expected) in cases {
            let script = Arc::new(Script::new().on(Method::Post, TOKEN, vec![reply]));
            let store = testing::store(None);
            let auth = testing::auth(&store, &script);
            let (outcome, page) = sign_in_with(&auth, true, true, "state={state}&code=c");
            assert!(matches!(&outcome, Outcome::Failed(message) if *message == expected), "{expected}");
            assert!(page.contains(&loopback::escape(&expected)), "{page}");
            assert!(store.secret(sign_in_entry(true)).is_none(), "{expected}");
            if expected == MICROSOFT_CLIENT_REFUSED || expected == MICROSOFT_PUBLIC_CLIENT {
                assert_eq!(auth.status().problem.as_deref(), Some(expected.as_str()));
            } else {
                assert_eq!(auth.status().problem, None, "{expected}");
            }
        }
        // A token endpoint that cannot be reached.
        let lost = Arc::new(Script::new().on_results(Method::Post, TOKEN, vec![Err("no connection".into())]));
        let (outcome, _) = sign_in_with(&testing::auth(&testing::store(None), &lost), true, false, "state={state}&code=c");
        assert!(matches!(outcome, Outcome::Failed(message) if message == UNREACHABLE));
    }

    #[test]
    fn a_registration_refused_at_a_new_sign_in_leaves_an_earlier_sign_in_s_status_as_it_was() {
        for (reply, expected) in [
            (script::oauth(401, "invalid_client", 7000215), MICROSOFT_CLIENT_REFUSED),
            (script::oauth(400, "unauthorized_client", 700016), MICROSOFT_CLIENT_REFUSED),
            (script::oauth(401, "invalid_client", 7000218), MICROSOFT_PUBLIC_CLIENT),
        ] {
            let script = Arc::new(Script::new().on(Method::Post, TOKEN, vec![reply]));
            let store = testing::store(Some(("refresh-1", TASKS_SCOPE)));
            let auth = testing::auth(&store, &script);
            let before = store.secret(sign_in_entry(true));
            let (outcome, _) = sign_in_with(&auth, true, true, "state={state}&code=c");
            // The sentence is the sign-in's outcome…
            assert!(matches!(&outcome, Outcome::Failed(message) if message == expected), "{expected}");
            // …and nothing lasting: the earlier sign-in stands, with no problem said of it.
            let status = auth.status();
            assert!(status.signed_in && status.tasks_allowed, "{expected}");
            assert_eq!(status.problem, None, "{expected}");
            assert_eq!(store.secret(sign_in_entry(true)), before);
        }
        // An earlier sign-in Microsoft has refused does not stand: the refusal lasts, as without one.
        let script = Arc::new(Script::new().on(Method::Post, TOKEN, vec![script::oauth(400, "invalid_grant", 70008), script::oauth(401, "invalid_client", 7000215)]));
        let auth = testing::auth(&testing::store(Some(("refresh-1", TASKS_SCOPE))), &script);
        assert!(matches!(run(auth.access(&auth.sign_in_secret().unwrap())), Err(MicrosoftFailure::SignedOut)));
        let (outcome, _) = sign_in_with(&auth, true, false, "state={state}&code=c");
        assert!(matches!(&outcome, Outcome::Failed(message) if message == MICROSOFT_CLIENT_REFUSED));
        assert_eq!(auth.held().client_refused, Some(ClientRefusal::Client));
        // A refresh refused for the registration still makes it the lasting problem.
        let script = Arc::new(Script::new().on(Method::Post, TOKEN, vec![script::oauth(401, "invalid_client", 7000215)]));
        let auth = testing::auth(&testing::store(Some(("refresh-1", TASKS_SCOPE))), &script);
        assert!(matches!(run(auth.access(&auth.sign_in_secret().unwrap())), Err(MicrosoftFailure::Client)));
        assert_eq!(auth.status().problem.as_deref(), Some(MICROSOFT_CLIENT_REFUSED));
    }

    #[test]
    fn a_sign_in_needs_a_tick_and_a_registration_and_can_be_cancelled_replaced_or_run_out_of_time() {
        let script = Arc::new(Script::new());
        let auth = testing::auth(&Arc::new(MemoryStore::default()), &script);
        assert_eq!(run(SignIn::start(auth.clone(), false, false)).err().as_deref(), Some(TICK_FIRST));
        assert_eq!(run(SignIn::start(auth.clone(), true, false)).err().as_deref(), Some(CLIENT_FIRST));

        let auth = testing::auth(&testing::store(None), &script);
        // Cancelled by the user.
        let pending = run(SignIn::start(auth.clone(), true, false)).unwrap();
        auth.cancel_sign_in();
        assert!(matches!(run(pending.finish()), Outcome::Cancelled));
        assert!(!auth.status().signing_in);

        // Replaced by another sign-in: the first ends quietly, the second waits on.
        let first = run(SignIn::start(auth.clone(), true, false)).unwrap();
        let second = run(SignIn::start(auth.clone(), false, true)).unwrap();
        assert!(matches!(run(first.finish()), Outcome::Superseded));
        assert!(auth.status().signing_in);
        drop(second);
        assert!(!auth.status().signing_in);

        // Out of time.
        let pending = run(SignIn::start_within(auth.clone(), true, false, Duration::from_millis(100))).unwrap();
        assert!(matches!(run(pending.finish()), Outcome::Failed(message) if message == TOO_SLOW));
        assert!(script.sent().is_empty());

        // A test run without a stand-in for Microsoft binds and opens nothing.
        let none = Arc::new(MicrosoftAuth::with_transport(testing::store(None), true, Err(NO_MOCK.to_string()), script.clone(), script::QUICK));
        assert_eq!(run(SignIn::start(none.clone(), true, false)).err().as_deref(), Some("Could not reach Microsoft: this test run has no mock address for Microsoft."));
        assert!(!none.status().signing_in);
    }

    #[test]
    fn the_directory_saved_goes_into_both_sign_in_addresses() {
        let store = Arc::new(MemoryStore::default());
        let script = Arc::new(Script::new().on(Method::Post, "/contoso.onmicrosoft.com/oauth2/v2.0/token", vec![token_answer(Some(TASKS_SCOPE), WORK_TENANT)]));
        let auth = Arc::new(MicrosoftAuth::with_transport(store.clone(), true, Ok(MicrosoftUrls::stand_in(script::BASE)), script.clone(), script::QUICK));
        auth.save_client(CLIENT_ID, "Contoso.onmicrosoft.com").unwrap();
        let pending = run(SignIn::start(auth.clone(), true, false)).unwrap();
        assert!(pending.url().starts_with("http://microsoft.test/contoso.onmicrosoft.com/oauth2/v2.0/authorize?"));
        drop(pending);
        let (outcome, _) = sign_in_with(&auth, true, false, "code=c&state={state}");
        assert!(matches!(outcome, Outcome::Done(_)));
        assert_eq!(script.paths(), ["Post /contoso.onmicrosoft.com/oauth2/v2.0/token"]);
        assert_eq!(SignInEntry::read(&store.secret(sign_in_entry(true)).unwrap()).unwrap().tenant, "contoso.onmicrosoft.com");
    }

    #[test]
    fn refreshing_tells_a_refused_token_from_a_refused_registration() {
        let answer = |reply: Reply| {
            let script = Script::new().on(Method::Post, TOKEN, vec![reply]);
            run(refresh(&script, "http://microsoft.test/common/oauth2/v2.0/token", CLIENT_ID, "r", TASKS_SCOPE)).map(|fresh| (fresh.token, fresh.refresh_token))
        };
        assert_eq!(answer(script::access("a", "r2")).unwrap(), ("a".to_string(), Some("r2".to_string())));
        assert_eq!(answer(script::ok(json!({ "access_token": "a", "refresh_token": "" }))).unwrap(), ("a".to_string(), None));
        for signed_out in ["invalid_grant", "interaction_required", "consent_required"] {
            assert_eq!(answer(script::oauth(400, signed_out, 50076)).unwrap_err(), MicrosoftFailure::SignedOut, "{signed_out}");
        }
        assert_eq!(answer(script::oauth(401, "invalid_client", 7000215)).unwrap_err(), MicrosoftFailure::Client);
        assert_eq!(answer(script::oauth(400, "unauthorized_client", 700016)).unwrap_err(), MicrosoftFailure::Client);
        assert_eq!(answer(script::oauth(401, "invalid_client", 7000218)).unwrap_err(), MicrosoftFailure::PublicClient);
        assert_eq!(answer(Reply { retry_after: Some("7".into()), ..script::oauth(429, "too_many", 1) }).unwrap_err(), MicrosoftFailure::RateLimited { seconds: 7 });
        assert!(matches!(answer(script::oauth(503, "temporarily_unavailable", 1)).unwrap_err(), MicrosoftFailure::Status { status: 503, .. }));
        assert!(matches!(answer(script::ok(json!({ "token_type": "Bearer" }))).unwrap_err(), MicrosoftFailure::Unreadable(_)));
        let lost = Script::new().on_results(Method::Post, TOKEN, vec![Err("no connection".into())]);
        assert!(matches!(run(refresh(&lost, "http://microsoft.test/common/oauth2/v2.0/token", CLIENT_ID, "r", TASKS_SCOPE)), Err(MicrosoftFailure::Network(_))));
    }

    #[test]
    fn only_the_tid_of_an_id_token_is_read() {
        assert_eq!(account_of(Some(id_token(json!({ "tid": PERSONAL_TENANT, "name": "x" })).as_str())), Some(Account::Personal));
        assert_eq!(account_of(Some(id_token(json!({ "tid": WORK_TENANT })).as_str())), Some(Account::Work));
        for odd in [None, Some(""), Some("one-part"), Some("a.!!!.c"), Some("a.e30.c"), Some(&*id_token(json!({ "tid": 7 }))), Some(&*id_token(json!({ "oid": "x" })))] {
            assert_eq!(account_of(odd), None, "{odd:?}");
        }
        assert_eq!(base64url_decode("Zm9vYmFy").unwrap(), b"foobar");
        assert_eq!(base64url_decode("Zm9vYg==").unwrap(), b"foob");
        assert_eq!(base64url_decode("-_8").unwrap(), [0xfb, 0xff]);
        assert_eq!(base64url_decode("+/8").unwrap(), [0xfb, 0xff]);
        assert!(base64url_decode("Z").is_none() && base64url_decode("Zm9v!").is_none());
    }
}
