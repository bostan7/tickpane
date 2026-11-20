//! Requests to Google: the Tasks and Calendar APIs with the sign-in's access
//! token, and the OAuth endpoints without one.
//!
//! An API call that Google answers with 401 gets one fresh access token and is
//! sent once more; one that Google limits waits (Retry-After, else 1, 2 and 4
//! seconds) and is sent again up to three times. Google's error objects become
//! `GoogleFailure`s, which `into_api` turns into the errors the core knows.
//!
//! No token, code or secret is ever put into an address, a log line or an
//! error text: the access token goes into the Authorization header only, the
//! rest into form bodies.

use std::time::Duration;

use reqwest::header::{DATE, IF_MATCH, RETRY_AFTER};
use serde_json::Value;

use super::GoogleAuth;
use crate::source::model::ApiError;
use crate::source::Fut;

/// A limited request is sent again this many times; then the call gives up.
const MAX_RATE_RETRIES: u32 = 3;
/// The waits when Google names none, in seconds, one per retry.
const BACKOFF_SECONDS: [u64; 3] = [1, 2, 4];
/// The longest wait taken for a Retry-After, in seconds.
const MAX_WAIT_SECONDS: u64 = 60;
/// Google's error messages are cut to this many characters.
const MAX_MESSAGE: usize = 200;
/// What a test run without a stand-in for Google answers, before anything is built or opened.
pub const NO_MOCK: &str = "this test run has no mock address for Google";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Patch,
    /// Google answers 204 with an empty body, which `call` takes as `Null`.
    Delete,
}

/// What a request carries besides its address.
pub enum Body<'a> {
    Empty,
    Json(&'a Value),
    /// `application/x-www-form-urlencoded`, for the OAuth endpoints.
    Form(&'a [(&'a str, &'a str)]),
}

/// One request. Deliberately without `Debug`: it holds the access token or a
/// form with a code or a refresh token.
pub struct Request<'a> {
    pub method: Method,
    pub url: String,
    /// The access token, for the APIs; none for the OAuth endpoints.
    pub bearer: Option<&'a str>,
    pub body: Body<'a>,
    /// An `If-Match` header: the etag the resource must still have, for a
    /// change of an event. None for every other request, which then goes out
    /// exactly as before.
    pub if_match: Option<&'a str>,
}

/// What came back for one request.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub retry_after: Option<String>,
    /// The `Date` header: the time by Google's clock.
    pub date: Option<String>,
    pub body: String,
}

/// Sends one request. The only implementation outside the tests is `Http`.
pub trait Transport: Send + Sync {
    /// The error says why the request did not complete (no connection, a
    /// timeout), in words that hold nothing of the request.
    fn send<'a>(&'a self, request: Request<'a>) -> Fut<'a, Result<Reply, String>>;
}

/// Google over HTTPS, or its stand-in in a test run.
pub struct Http {
    http: reqwest::Client,
}

impl Http {
    pub fn new() -> Result<Http, String> {
        let http = reqwest::Client::builder()
            .user_agent(concat!("Tickpane/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            // Google's APIs and OAuth endpoints answer where they are asked;
            // a redirect is not followed with a token on board.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| format!("could not set up networking: {error}"))?;
        Ok(Http { http })
    }
}

impl Transport for Http {
    fn send<'a>(&'a self, request: Request<'a>) -> Fut<'a, Result<Reply, String>> {
        Box::pin(async move {
            let builder = match request.method {
                Method::Get => self.http.get(&request.url),
                Method::Post => self.http.post(&request.url),
                Method::Patch => self.http.patch(&request.url),
                Method::Delete => self.http.delete(&request.url),
            };
            let mut builder = match request.bearer {
                Some(token) => builder.bearer_auth(token),
                None => builder,
            };
            if let Some(etag) = request.if_match {
                builder = builder.header(IF_MATCH, etag);
            }
            builder = match request.body {
                Body::Empty => builder,
                // Also sets Content-Type: application/json.
                Body::Json(body) => builder.json(body),
                Body::Form(form) => builder.form(form),
            };
            let response = builder.send().await.map_err(network)?;
            let header = |name| response.headers().get(name).and_then(|value: &reqwest::header::HeaderValue| value.to_str().ok()).map(str::to_string);
            let (status, retry_after, date) = (response.status().as_u16(), header(RETRY_AFTER), header(DATE));
            let body = response.text().await.map_err(network)?;
            Ok(Reply { status, retry_after, date, body })
        })
    }
}

/// Words for a request that did not complete, without its address.
fn network(error: reqwest::Error) -> String {
    if error.is_timeout() {
        "the request timed out".to_string()
    } else if error.is_connect() {
        "no connection".to_string()
    } else {
        error.without_url().to_string()
    }
}

/// How long the waits last. Tests make them short.
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    /// How long one second of a wait lasts.
    pub second: Duration,
}

impl Pace {
    pub const GOOGLE: Pace = Pace { second: Duration::from_secs(1) };
}

/// Which of Google's APIs a call goes to, which decides some of the words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Api {
    Tasks,
    Calendar,
}

impl Api {
    fn name(self) -> &'static str {
        match self {
            Api::Tasks => "Google Tasks",
            Api::Calendar => "Google Calendar",
        }
    }

    fn short(self) -> &'static str {
        match self {
            Api::Tasks => "Tasks",
            Api::Calendar => "Calendar",
        }
    }
}

/// A successful answer.
#[derive(Clone, Debug)]
pub struct Answer {
    // Neither Google Tasks nor the calendar needs more than "a success" so far.
    #[allow(dead_code)]
    pub status: u16,
    /// The JSON Google answered with; `Null` for an empty answer.
    pub body: Value,
    /// The `Date` header: when Google answered, by its clock.
    pub date: Option<String>,
}

/// Why a call to Google did not succeed.
#[derive(Clone, Debug, PartialEq)]
pub enum GoogleFailure {
    /// Google answered with an error: the status, the first `errors[].reason`
    /// (else the reason in `details`, else `error.status`), and `error.message`.
    Status { status: u16, reason: String, message: String },
    Network(String),
    /// The refresh token was refused (invalid_grant): Google signed Tickpane out.
    SignedOut,
    /// The OAuth client was refused (invalid_client, unauthorized_client).
    Client,
    /// Not in this build: a test run without a stand-in for Google.
    NoMock,
    /// Still limited after the retries; how many seconds Google asked for, or the last wait.
    RateLimited { seconds: u64 },
    /// A success whose answer could not be read.
    Unreadable(String),
}

/// Something to change in Settings: the client Google does not accept.
pub const CLIENT_REFUSED: &str = "Google did not accept the OAuth client ID and secret. Check them in Settings → Google.";

impl GoogleFailure {
    /// The error the core knows, with the words for `api`.
    pub fn into_api(self, api: Api) -> ApiError {
        match self {
            GoogleFailure::SignedOut => ApiError::Unauthorized,
            GoogleFailure::Client => ApiError::Setup(CLIENT_REFUSED.to_string()),
            GoogleFailure::NoMock => ApiError::Network(NO_MOCK.to_string()),
            GoogleFailure::Network(reason) => ApiError::Network(reason),
            GoogleFailure::RateLimited { seconds } => ApiError::RateLimited(Some(seconds)),
            GoogleFailure::Unreadable(reason) => ApiError::Server(format!("its answer could not be read ({reason})")),
            GoogleFailure::Status { status, reason, message } => match status {
                401 => ApiError::Unauthorized,
                403 if service_disabled(&reason) => ApiError::Setup(format!(
                    "The {} API is not turned on in your Google Cloud project. Turn it on (see the Google setup guide, docs/sources.md) and try again.",
                    api.name()
                )),
                403 if not_allowed(&reason, &message) => ApiError::Setup(not_allowed_sentence(api)),
                429 => ApiError::RateLimited(None),
                500..=599 => ApiError::Server(format!("it answered {status}")),
                _ => ApiError::Rejected { status, message },
            },
        }
    }

    /// The HTTP status Google answered with, when it answered with an error.
    pub fn status(&self) -> Option<u16> {
        match self {
            GoogleFailure::Status { status, .. } => Some(*status),
            _ => None,
        }
    }

    /// A 403 for want of a permission the sign-in did not grant.
    pub fn is_scope_refusal(&self) -> bool {
        matches!(self, GoogleFailure::Status { status: 403, reason, message } if not_allowed(reason, message))
    }
}

/// What must be done when an API was left out of the sign-in.
pub fn not_allowed_sentence(api: Api) -> String {
    format!("{} was not allowed when you signed in. Sign in with Google again and leave {} ticked.", api.name(), api.short())
}

fn service_disabled(reason: &str) -> bool {
    matches!(reason, "accessNotConfigured" | "SERVICE_DISABLED")
}

/// A refusal for want of a permission the sign-in did not grant.
fn not_allowed(reason: &str, message: &str) -> bool {
    reason == "insufficientPermissions" || reason == "ACCESS_TOKEN_SCOPE_INSUFFICIENT" || (reason == "PERMISSION_DENIED" && message.to_lowercase().contains("scope"))
}

fn rate_limited(status: u16, reason: &str) -> bool {
    status == 429 || (status == 403 && matches!(reason, "rateLimitExceeded" | "userRateLimitExceeded"))
}

/// The seconds to wait before the retry numbered `attempt` (from 0): what
/// Retry-After says in whole seconds, at most a minute, else 1, 2 and 4.
fn wait_seconds(retry_after: Option<&str>, attempt: u32) -> u64 {
    retry_after
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map(|seconds| seconds.min(MAX_WAIT_SECONDS))
        .unwrap_or(BACKOFF_SECONDS[(attempt as usize).min(BACKOFF_SECONDS.len() - 1)])
}

/// The reason and message of Google's error object, falling back to the raw body.
pub fn google_error(body: &str) -> (String, String) {
    let parsed = serde_json::from_str::<Value>(body).ok();
    let error = parsed.as_ref().and_then(|value| value.get("error"));
    let text = |value: Option<&Value>| value.and_then(Value::as_str).map(str::to_string);
    let reason = error
        .and_then(|error| error.get("errors"))
        .and_then(Value::as_array)
        .and_then(|errors| errors.iter().find_map(|each| text(each.get("reason"))))
        .or_else(|| {
            error.and_then(|error| error.get("details")).and_then(Value::as_array).and_then(|details| details.iter().find_map(|each| text(each.get("reason"))))
        })
        .or_else(|| text(error.and_then(|error| error.get("status"))))
        .unwrap_or_default();
    let message = match error {
        Some(Value::Object(_)) => text(error.and_then(|error| error.get("message"))),
        // The OAuth endpoints: {"error": "invalid_grant", "error_description": "…"}.
        Some(Value::String(_)) => text(parsed.as_ref().and_then(|value| value.get("error_description"))),
        _ => None,
    }
    .unwrap_or_else(|| if parsed.is_some() { String::new() } else { body.trim().to_string() });
    let message = if message.trim().is_empty() { "no details given".to_string() } else { message.chars().take(MAX_MESSAGE).collect() };
    (reason, message)
}

/// The `error` code of an OAuth endpoint's answer, such as `invalid_grant`.
pub fn oauth_error(body: &str) -> String {
    serde_json::from_str::<Value>(body).ok().and_then(|value| value.get("error").and_then(Value::as_str).map(str::to_string)).unwrap_or_default()
}

/// Calls one of Google's APIs as the sign-in `secret`. `path_and_query`
/// follows the API's base (`…/tasks/v1/`, `…/calendar/v3/`); every id in it
/// must have gone through `segment` or `query_value`.
pub async fn call(auth: &GoogleAuth, secret: &str, api: Api, method: Method, path_and_query: &str, body: Option<Value>) -> Result<Answer, GoogleFailure> {
    call_matching(auth, secret, api, method, path_and_query, body, None).await
}

/// As `call`, with `If-Match: <if_match>` when one is given: Google then
/// changes the resource only while its etag is still that one, and answers
/// 412 otherwise. Every try (after a 401, after a limit) carries it.
pub async fn call_matching(
    auth: &GoogleAuth,
    secret: &str,
    api: Api,
    method: Method,
    path_and_query: &str,
    body: Option<Value>,
    if_match: Option<&str>,
) -> Result<Answer, GoogleFailure> {
    let base = auth.api_base(api)?;
    let url = format!("{base}{path_and_query}");
    let (mut refreshed, mut retries) = (false, 0);
    loop {
        let token = auth.access(secret).await?;
        let request = Request { method, url: url.clone(), bearer: Some(&token), body: body.as_ref().map_or(Body::Empty, Body::Json), if_match };
        let reply = auth.transport().send(request).await.map_err(GoogleFailure::Network)?;
        if (200..300).contains(&reply.status) {
            let parsed = if reply.body.trim().is_empty() { Ok(Value::Null) } else { serde_json::from_str(&reply.body) };
            return match parsed {
                Ok(body) => Ok(Answer { status: reply.status, body, date: reply.date }),
                Err(error) => Err(GoogleFailure::Unreadable(error.to_string())),
            };
        }
        let (reason, message) = google_error(&reply.body);
        if reply.status == 401 && !refreshed {
            // The access token may have expired early or been revoked: one fresh one.
            refreshed = true;
            auth.forget_access(secret);
            continue;
        }
        if rate_limited(reply.status, &reason) {
            let seconds = wait_seconds(reply.retry_after.as_deref(), retries);
            if retries < MAX_RATE_RETRIES {
                retries += 1;
                tokio::time::sleep(auth.pace().second * seconds as u32).await;
                continue;
            }
            return Err(GoogleFailure::RateLimited { seconds });
        }
        return Err(GoogleFailure::Status { status: reply.status, reason, message });
    }
}

/// One path segment: every character but the unreserved ones percent-encoded,
/// so that an id holding `@`, `#`, `/` or `?` stays one segment.
pub fn segment(text: &str) -> String {
    encode(text)
}

/// One query value, encoded the same way (a space is `%20`).
pub fn query_value(text: &str) -> String {
    encode(text)
}

fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Reads a percent-encoded query value back (`+` is a space, as browsers send forms).
pub fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'+' => out.push(b' '),
            b'%' if at + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[at + 1..at + 3]).ok().and_then(|hex| u8::from_str_radix(hex, 16).ok());
                match hex {
                    Some(byte) => {
                        out.push(byte);
                        at += 3;
                        continue;
                    }
                    None => out.push(b'%'),
                }
            }
            byte => out.push(byte),
        }
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A stand-in for Google that answers from a script, for the tests.
#[cfg(test)]
pub mod script {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use super::*;

    /// Where the scripted stand-in pretends to be.
    pub const BASE: &str = "http://google.test";

    /// A request as it was sent.
    #[derive(Clone, Debug)]
    pub struct Sent {
        pub method: Method,
        /// The address after `BASE`, with its query.
        pub path: String,
        pub bearer: Option<String>,
        pub json: Option<Value>,
        pub form: Vec<(String, String)>,
        /// The `If-Match` header, when the request had one.
        pub if_match: Option<String>,
    }

    impl Sent {
        pub fn form(&self, name: &str) -> Option<&str> {
            self.form.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str())
        }
    }

    struct Route {
        method: Method,
        path: String,
        /// Answered in turn; the last one again and again.
        replies: VecDeque<Result<Reply, String>>,
    }

    #[derive(Default)]
    pub struct Script {
        routes: Mutex<Vec<Route>>,
        sent: Mutex<Vec<Sent>>,
    }

    impl Script {
        pub fn new() -> Script {
            Script::default()
        }

        /// Answers requests to `path` (after `BASE`, without its query) with `replies`, in turn.
        pub fn on(self, method: Method, path: &str, replies: Vec<Reply>) -> Script {
            self.on_results(method, path, replies.into_iter().map(Ok).collect())
        }

        /// The same, where an `Err` is a request that did not complete.
        pub fn on_results(self, method: Method, path: &str, replies: Vec<Result<Reply, String>>) -> Script {
            assert!(!replies.is_empty());
            self.routes.lock().unwrap().push(Route { method, path: path.to_string(), replies: replies.into() });
            self
        }

        pub fn sent(&self) -> Vec<Sent> {
            self.sent.lock().unwrap().clone()
        }

        /// The requests as "METHOD path" (with the query), in order.
        pub fn paths(&self) -> Vec<String> {
            self.sent().iter().map(|sent| format!("{:?} {}", sent.method, sent.path)).collect()
        }
    }

    impl Transport for Script {
        fn send<'a>(&'a self, request: Request<'a>) -> Fut<'a, Result<Reply, String>> {
            let path = request.url.strip_prefix(BASE).unwrap_or(&request.url).to_string();
            let (json, form) = match request.body {
                Body::Empty => (None, Vec::new()),
                Body::Json(body) => (Some(body.clone()), Vec::new()),
                Body::Form(form) => (None, form.iter().map(|(key, value)| (key.to_string(), value.to_string())).collect()),
            };
            self.sent.lock().unwrap().push(Sent {
                method: request.method,
                path: path.clone(),
                bearer: request.bearer.map(str::to_string),
                json,
                form,
                if_match: request.if_match.map(str::to_string),
            });
            let bare = path.split('?').next().unwrap_or(&path).to_string();
            let mut routes = self.routes.lock().unwrap();
            let reply = match routes.iter_mut().find(|route| route.method == request.method && route.path == bare) {
                Some(route) if route.replies.len() > 1 => route.replies.pop_front().unwrap(),
                Some(route) => route.replies[0].clone(),
                None => Ok(error(404, "notFound", &format!("No route for {bare}"))),
            };
            Box::pin(async move { reply })
        }
    }

    pub fn ok(body: Value) -> Reply {
        Reply { status: 200, retry_after: None, date: None, body: body.to_string() }
    }

    /// A success without a body, as Google answers a delete.
    pub fn empty(status: u16) -> Reply {
        Reply { status, retry_after: None, date: None, body: String::new() }
    }

    pub fn dated(reply: Reply, date: &str) -> Reply {
        Reply { date: Some(date.to_string()), ..reply }
    }

    /// An API error in Google's shape.
    pub fn error(status: u16, reason: &str, message: &str) -> Reply {
        let body = serde_json::json!({
            "error": { "code": status, "message": message, "errors": [{ "message": message, "domain": "global", "reason": reason }], "status": "FAILED" }
        })
        .to_string();
        Reply { status, retry_after: None, date: None, body }
    }

    /// An OAuth endpoint's error.
    pub fn oauth(status: u16, error: &str) -> Reply {
        let body = serde_json::json!({ "error": error, "error_description": "As the test says." }).to_string();
        Reply { status, retry_after: None, date: None, body }
    }

    /// The token endpoint's answer to a refresh.
    pub fn access(token: &str) -> Reply {
        ok(serde_json::json!({ "access_token": token, "expires_in": 3599, "scope": super::super::TASKS_SCOPE, "token_type": "Bearer" }))
    }

    /// Waits of a millisecond instead of seconds.
    pub const QUICK: Pace = Pace { second: Duration::from_millis(1) };
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn googles_errors_become_the_errors_the_core_knows() {
        let status = |status: u16, reason: &str, message: &str| GoogleFailure::Status { status, reason: reason.into(), message: message.into() };
        assert!(matches!(status(401, "authError", "Invalid Credentials").into_api(Api::Tasks), ApiError::Unauthorized));
        assert!(matches!(GoogleFailure::SignedOut.into_api(Api::Calendar), ApiError::Unauthorized));
        assert!(matches!(GoogleFailure::Client.into_api(Api::Tasks), ApiError::Setup(message) if message == CLIENT_REFUSED));
        assert!(matches!(GoogleFailure::NoMock.into_api(Api::Tasks), ApiError::Network(message) if message == NO_MOCK));
        assert!(matches!(GoogleFailure::Network("no connection".into()).into_api(Api::Tasks), ApiError::Network(message) if message == "no connection"));
        assert!(matches!(GoogleFailure::RateLimited { seconds: 4 }.into_api(Api::Tasks), ApiError::RateLimited(Some(4))));
        assert!(matches!(status(503, "backendError", "x").into_api(Api::Tasks), ApiError::Server(message) if message == "it answered 503"));
        assert!(matches!(status(400, "invalid", "Invalid value").into_api(Api::Tasks), ApiError::Rejected { status: 400, message } if message == "Invalid value"));

        // A permission left out of the sign-in, by reason or by a status naming scopes.
        let tasks = "Google Tasks was not allowed when you signed in. Sign in with Google again and leave Tasks ticked.";
        assert!(matches!(status(403, "insufficientPermissions", "Insufficient Permission").into_api(Api::Tasks), ApiError::Setup(message) if message == tasks));
        let calendar = "Google Calendar was not allowed when you signed in. Sign in with Google again and leave Calendar ticked.";
        assert!(
            matches!(status(403, "PERMISSION_DENIED", "Request had insufficient authentication scopes.").into_api(Api::Calendar), ApiError::Setup(message) if message == calendar)
        );
        // The API turned off in the Cloud project.
        for reason in ["accessNotConfigured", "SERVICE_DISABLED"] {
            match status(403, reason, "Google Tasks API has not been used in project 1 before or it is disabled.").into_api(Api::Tasks) {
                ApiError::Setup(message) => assert_eq!(
                    message,
                    "The Google Tasks API is not turned on in your Google Cloud project. Turn it on (see the Google setup guide, docs/sources.md) and try again."
                ),
                other => panic!("{other:?}"),
            }
        }
        assert!(matches!(status(403, "accessNotConfigured", "").into_api(Api::Calendar), ApiError::Setup(message) if message.contains("Google Calendar API")));
        // Any other refusal is that request's.
        assert!(matches!(status(403, "forbidden", "Forbidden").into_api(Api::Tasks), ApiError::Rejected { status: 403, .. }));

        // A refusal for want of a permission, told from the others.
        assert!(status(403, "insufficientPermissions", "Insufficient Permission").is_scope_refusal());
        assert!(status(403, "ACCESS_TOKEN_SCOPE_INSUFFICIENT", "x").is_scope_refusal());
        assert!(status(403, "PERMISSION_DENIED", "Request had insufficient authentication scopes.").is_scope_refusal());
        assert!(!status(403, "PERMISSION_DENIED", "The caller does not have permission").is_scope_refusal());
        assert!(!status(403, "forbidden", "You need to have writer access to this calendar.").is_scope_refusal());
        assert!(!status(401, "insufficientPermissions", "x").is_scope_refusal());
        assert!(!GoogleFailure::Network("no connection".into()).is_scope_refusal());
    }

    #[test]
    fn a_delete_s_empty_answer_is_a_success() {
        use crate::google::http::script::{self, Script};
        use crate::google::testing;
        use std::sync::Arc;

        let script = Arc::new(Script::new().on(Method::Post, "/token", vec![script::access("a")]).on(Method::Delete, "/calendar/v3/calendars/c/events/e", vec![script::empty(204)]));
        let auth = testing::auth(&testing::store(Some(("refresh-1", &testing::write_scope()))), &script);
        let secret = auth.sign_in_secret().unwrap();
        let answer = tauri::async_runtime::block_on(call(&auth, &secret, Api::Calendar, Method::Delete, "calendars/c/events/e?sendUpdates=none", None)).unwrap();
        assert_eq!((answer.status, answer.body), (204, Value::Null));
        let sent = script.sent();
        assert_eq!((sent[1].method, sent[1].path.as_str(), sent[1].json.as_ref()), (Method::Delete, "/calendar/v3/calendars/c/events/e?sendUpdates=none", None));
        assert_eq!(sent[1].bearer.as_deref(), Some("a"));
    }

    #[test]
    fn only_a_matching_call_sends_if_match_and_every_try_of_it_does() {
        use crate::google::http::script::{self, Script};
        use crate::google::testing;
        use std::sync::Arc;

        const ONE: &str = "/calendar/v3/calendars/c/events/e";
        let script = Arc::new(
            Script::new()
                .on(Method::Post, "/token", vec![script::access("a"), script::access("b")])
                .on(Method::Patch, ONE, vec![script::error(401, "authError", "Invalid Credentials"), script::ok(json!({ "id": "e" })), script::error(412, "conditionNotMet", "Precondition Failed")])
                .on(Method::Get, "/calendar/v3/users/me/calendarList", vec![script::ok(json!({ "items": [] }))]),
        );
        let auth = testing::auth(&testing::store(Some(("refresh-1", &testing::write_scope()))), &script);
        let secret = auth.sign_in_secret().unwrap();
        fn run<T>(future: impl std::future::Future<Output = T>) -> T {
            tauri::async_runtime::block_on(future)
        }
        // Sent again after the 401 with the fresh token, and with the same etag.
        run(call_matching(&auth, &secret, Api::Calendar, Method::Patch, "calendars/c/events/e?sendUpdates=none", Some(json!({ "summary": "x" })), Some("\"3181\""))).unwrap();
        // Google's answer when the etag is no longer the event's.
        let refused = run(call_matching(&auth, &secret, Api::Calendar, Method::Patch, "calendars/c/events/e?sendUpdates=none", Some(json!({ "summary": "y" })), Some("\"3181\""))).unwrap_err();
        assert_eq!(refused.status(), Some(412));
        // An ordinary call has none.
        run(call(&auth, &secret, Api::Calendar, Method::Get, "users/me/calendarList", None)).unwrap();
        let sent: Vec<(Method, Option<String>, Option<String>)> =
            script.sent().into_iter().filter(|each| each.path != "/token").map(|each| (each.method, each.bearer, each.if_match)).collect();
        let (etag, a, b) = (Some("\"3181\"".to_string()), Some("a".to_string()), Some("b".to_string()));
        assert_eq!(sent, [(Method::Patch, a, etag.clone()), (Method::Patch, b.clone(), etag.clone()), (Method::Patch, b.clone(), etag), (Method::Get, b, None)]);
        assert!(script.sent().iter().filter(|each| each.path == "/token").all(|each| each.if_match.is_none()));
    }

    #[test]
    fn the_reason_is_read_from_errors_then_details_then_status() {
        let body = json!({ "error": { "code": 403, "message": "Insufficient Permission", "errors": [{ "reason": "insufficientPermissions" }], "status": "PERMISSION_DENIED" } });
        assert_eq!(google_error(&body.to_string()), ("insufficientPermissions".to_string(), "Insufficient Permission".to_string()));
        let body = json!({ "error": { "code": 403, "message": "API disabled", "status": "PERMISSION_DENIED", "details": [{ "@type": "type.googleapis.com/google.rpc.ErrorInfo", "reason": "SERVICE_DISABLED" }] } });
        assert_eq!(google_error(&body.to_string()).0, "SERVICE_DISABLED");
        let body = json!({ "error": { "code": 401, "message": "Request had invalid authentication credentials.", "status": "UNAUTHENTICATED" } });
        assert_eq!(google_error(&body.to_string()).0, "UNAUTHENTICATED");
        // The OAuth endpoints' shape, and something that is not JSON at all.
        assert_eq!(google_error(r#"{"error":"invalid_grant","error_description":"Token has been expired or revoked."}"#).1, "Token has been expired or revoked.");
        assert_eq!(oauth_error(r#"{"error":"invalid_grant","error_description":"x"}"#), "invalid_grant");
        assert_eq!(google_error("<html>Bad gateway</html>"), (String::new(), "<html>Bad gateway</html>".to_string()));
        assert_eq!(google_error(""), (String::new(), "no details given".to_string()));
        assert_eq!(google_error(&json!({ "error": { "message": "x".repeat(500) } }).to_string()).1.len(), 200);
    }

    #[test]
    fn waits_follow_retry_after_or_one_two_four_seconds() {
        assert_eq!(wait_seconds(Some(" 3 "), 0), 3);
        assert_eq!(wait_seconds(Some("600"), 0), 60);
        assert_eq!(wait_seconds(None, 0), 1);
        assert_eq!(wait_seconds(Some("Wed, 21 Oct 2026 07:28:00 GMT"), 1), 2);
        assert_eq!(wait_seconds(None, 2), 4);
        assert_eq!(wait_seconds(None, 9), 4);
        assert!(rate_limited(429, ""));
        assert!(rate_limited(403, "userRateLimitExceeded") && rate_limited(403, "rateLimitExceeded"));
        assert!(!rate_limited(403, "insufficientPermissions"));
    }

    #[test]
    fn ids_stay_one_segment_and_query_values_come_back_as_they_were() {
        assert_eq!(segment("tickpane-test@example.com"), "tickpane-test%40example.com");
        assert_eq!(segment("en.romanian#holiday@group.v.calendar.google.com"), "en.romanian%23holiday%40group.v.calendar.google.com");
        assert_eq!(segment("a/b?c=d e"), "a%2Fb%3Fc%3Dd%20e");
        assert_eq!(segment("MTIzNDU2Nzg5_-~."), "MTIzNDU2Nzg5_-~.");
        assert_eq!(query_value("2026-11-12T10:00:00Z"), "2026-11-12T10%3A00%3A00Z");
        assert_eq!(decode("a%20b+c%2Fd%e2%82%ac"), "a b c/d€");
        // A broken escape is kept as it is.
        assert_eq!(decode("100%"), "100%");
        assert_eq!(decode("%zz"), "%zz");
        assert_eq!(decode(&query_value("state=1&x")), "state=1&x");
    }
}
