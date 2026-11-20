//! Requests to Microsoft: Microsoft Graph (To Do, Outlook Calendar) with the
//! sign-in's access token, and the identity platform's token endpoint
//! without one.
//!
//! A Graph call that Microsoft answers with 401 gets one fresh access token
//! and is sent once more; one answered 429, 503 or 504 waits (Retry-After in
//! seconds, at most a minute, else 1, 2 and 4 seconds) and is sent again up
//! to three times. A POST is sent again only after a 429, which Graph answers
//! without doing anything: after a 503 or 504 it may have made the task, so
//! the error goes back at once and the queue looks for the task
//! (`find_added`) before it sends the add again. Graph's error objects become
//! `MicrosoftFailure`s, which `into_api` turns into the errors the core knows.
//!
//! Paging and delta links (`@odata.nextLink`, `@odata.deltaLink`) are
//! followed only when they start with this run's Graph base, so that the
//! access token never goes anywhere else. No token, code, verifier or
//! id_token is ever put into an address, a log line or an error text: the
//! access token goes into the Authorization header only, the rest into form
//! bodies.

use std::time::Duration;

use reqwest::header::{DATE, RETRY_AFTER};
use serde_json::Value;

use super::MicrosoftAuth;
use crate::source::model::ApiError;
use crate::source::Fut;

/// A limited request is sent again this many times; then the call gives up.
const MAX_RATE_RETRIES: u32 = 3;
/// The waits when Microsoft names none, in seconds, one per retry.
const BACKOFF_SECONDS: [u64; 3] = [1, 2, 4];
/// The longest wait taken for a Retry-After, in seconds.
const MAX_WAIT_SECONDS: u64 = 60;
/// Microsoft's error messages are cut to this many characters.
const MAX_MESSAGE: usize = 200;
/// What a test run without a stand-in for Microsoft answers, before anything is built, bound or opened.
pub const NO_MOCK: &str = "this test run has no mock address for Microsoft";
/// Something to change in Settings: the app registration Microsoft does not accept.
pub const MICROSOFT_CLIENT_REFUSED: &str =
    "Microsoft did not accept the app registration. Check the Application (client) ID and the directory in Settings → Microsoft.";
/// The app registration's redirect is set up for the web, so Microsoft asks for a secret (AADSTS7000218).
pub const MICROSOFT_PUBLIC_CLIENT: &str = "Microsoft wants a client secret, so the app registration's redirect address is set up for the web. In the Microsoft Entra admin center add http://localhost under \"Mobile and desktop applications\" instead (see docs/sources.md).";
/// An account whose mailbox Graph cannot open (MailboxNotEnabledForRESTAPI).
pub const MAILBOX: &str = "Microsoft cannot open this account's tasks and calendar for other apps. Use the account you use in Microsoft To Do and Outlook.";
/// A link that does not lead back to this run's Graph.
const ELSEWHERE: &str = "a link that leads away from Microsoft Graph";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Patch,
    // Nothing deletes yet; the transport can.
    #[allow(dead_code)]
    Delete,
}

/// What a request carries besides its address.
pub enum Body<'a> {
    Empty,
    Json(&'a Value),
    /// `application/x-www-form-urlencoded`, for the token endpoint.
    Form(&'a [(&'a str, &'a str)]),
}

/// One request. Deliberately without `Debug`: it holds the access token or a
/// form with a code or a refresh token.
pub struct Request<'a> {
    pub method: Method,
    pub url: String,
    /// The access token, for Graph; none for the token endpoint.
    pub bearer: Option<&'a str>,
    /// `Prefer` headers, one value each, such as `odata.maxpagesize=100`.
    pub prefer: &'a [&'a str],
    pub body: Body<'a>,
}

/// What came back for one request. Its `Debug` shows the status only: the
/// body of a token endpoint's answer holds tokens.
#[derive(Clone, Default, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub retry_after: Option<String>,
    /// The `Date` header: the time by Microsoft's clock.
    pub date: Option<String>,
    pub body: String,
}

impl std::fmt::Debug for Reply {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Reply").field("status", &self.status).finish_non_exhaustive()
    }
}

/// Sends one request. The only implementation outside the tests is `Http`.
pub trait Transport: Send + Sync {
    /// The error says why the request did not complete (no connection, a
    /// timeout), in words that hold nothing of the request.
    fn send<'a>(&'a self, request: Request<'a>) -> Fut<'a, Result<Reply, String>>;
}

/// Microsoft over HTTPS, or its stand-in in a test run.
pub struct Http {
    http: reqwest::Client,
}

impl Http {
    pub fn new() -> Result<Http, String> {
        let http = reqwest::Client::builder()
            .user_agent(concat!("Tickpane/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            // Graph and the token endpoint answer where they are asked; a
            // redirect is not followed with a token on board.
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
            for prefer in request.prefer {
                builder = builder.header("Prefer", *prefer);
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
    pub const MICROSOFT: Pace = Pace { second: Duration::from_secs(1) };
}

/// Which part of Microsoft a call is for, which decides some of the words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Api {
    Todo,
    /// Outlook Calendar (`microsoft::calendar`).
    Calendar,
}

/// What must be done when a part was left out of the sign-in.
pub fn not_allowed_sentence(api: Api) -> String {
    match api {
        Api::Todo => "Microsoft To Do was not allowed when you signed in. Sign in with Microsoft again and leave Microsoft To Do ticked.".to_string(),
        Api::Calendar => "Outlook Calendar was not allowed when you signed in. Sign in with Microsoft again and leave Outlook Calendar ticked.".to_string(),
    }
}

/// A successful answer.
#[derive(Clone, Debug)]
pub struct Answer {
    // What succeeded is all To Do needs so far.
    #[allow(dead_code)]
    pub status: u16,
    /// The JSON Microsoft answered with; `Null` for an empty answer.
    pub body: Value,
    /// The `Date` header: when Microsoft answered, by its clock.
    #[allow(dead_code)]
    pub date: Option<String>,
}

/// Why a call to Microsoft did not succeed.
#[derive(Clone, Debug, PartialEq)]
pub enum MicrosoftFailure {
    /// Microsoft answered with an error: the status, `error.code` (or the
    /// token endpoint's `error`) and the message.
    Status { status: u16, code: String, message: String },
    Network(String),
    /// The refresh token was refused (invalid_grant, interaction_required,
    /// consent_required): Microsoft signed Tickpane out.
    SignedOut,
    /// The app registration was refused (invalid_client, unauthorized_client).
    Client,
    /// It was refused for want of a client secret (AADSTS7000218): its
    /// redirect is set up for the web instead of for a desktop app.
    PublicClient,
    /// Not in this build: a test run without a stand-in for Microsoft.
    NoMock,
    /// Still limited after the retries; how many seconds Microsoft asked for, or the last wait.
    RateLimited { seconds: u64 },
    /// A success whose answer could not be read, or a link that leads elsewhere.
    Unreadable(String),
}

impl MicrosoftFailure {
    /// The error the core knows, with the words for `api`.
    pub fn into_api(self, api: Api) -> ApiError {
        match self {
            MicrosoftFailure::SignedOut => ApiError::Unauthorized,
            MicrosoftFailure::Client => ApiError::Setup(MICROSOFT_CLIENT_REFUSED.to_string()),
            MicrosoftFailure::PublicClient => ApiError::Setup(MICROSOFT_PUBLIC_CLIENT.to_string()),
            MicrosoftFailure::NoMock => ApiError::Network(NO_MOCK.to_string()),
            MicrosoftFailure::Network(reason) => ApiError::Network(reason),
            MicrosoftFailure::RateLimited { seconds } => ApiError::RateLimited(Some(seconds)),
            MicrosoftFailure::Unreadable(reason) => ApiError::Server(format!("its answer could not be read ({reason})")),
            MicrosoftFailure::Status { status, code, message } => {
                if is_mailbox(&code) {
                    return ApiError::Setup(MAILBOX.to_string());
                }
                match status {
                    401 => ApiError::Unauthorized,
                    403 if not_allowed(&code, &message) => ApiError::Setup(not_allowed_sentence(api)),
                    429 | 503 | 504 => ApiError::RateLimited(None),
                    500..=599 => ApiError::Server(format!("it answered {status}")),
                    _ => ApiError::Rejected { status, message },
                }
            }
        }
    }

    /// The HTTP status Microsoft answered with, when it answered with an error.
    pub fn status(&self) -> Option<u16> {
        match self {
            MicrosoftFailure::Status { status, .. } => Some(*status),
            _ => None,
        }
    }

    /// Graph's `error.code`, when Microsoft answered with an error.
    pub fn code(&self) -> Option<&str> {
        match self {
            MicrosoftFailure::Status { code, .. } => Some(code),
            _ => None,
        }
    }
}

fn is_mailbox(code: &str) -> bool {
    matches!(code, "MailboxNotEnabledForRESTAPI" | "MailboxNotSupportedForRESTAPI")
}

/// A refusal for want of a permission the sign-in did not grant.
fn not_allowed(code: &str, message: &str) -> bool {
    let message = message.to_lowercase();
    matches!(code, "ErrorAccessDenied" | "AccessDenied" | "Authorization_RequestDenied") || message.contains("scope") || message.contains("permission")
}

fn limited(status: u16) -> bool {
    matches!(status, 429 | 503 | 504)
}

/// Whether a request answered `status` is sent again after a wait. A POST
/// only after a 429, which Graph answers without doing anything; after a 503
/// or 504 it may have done it, and the caller decides.
fn sent_again(method: Method, status: u16) -> bool {
    match method {
        Method::Post => status == 429,
        _ => limited(status),
    }
}

/// The seconds to wait before the retry numbered `attempt` (from 0): what
/// Retry-After says in whole seconds, at most a minute, else 1, 2 and 4.
fn wait_seconds(retry_after: Option<&str>, attempt: u32) -> u64 {
    retry_after
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map(|seconds| seconds.min(MAX_WAIT_SECONDS))
        .unwrap_or(BACKOFF_SECONDS[(attempt as usize).min(BACKOFF_SECONDS.len() - 1)])
}

/// The code and message of Microsoft's error: Graph's
/// `{"error":{"code","message"}}`, or the token endpoint's
/// `{"error":"invalid_grant","error_description":"AADSTS70008: …"}`, falling
/// back to the raw body.
pub fn microsoft_error(body: &str) -> (String, String) {
    let parsed = serde_json::from_str::<Value>(body).ok();
    let error = parsed.as_ref().and_then(|value| value.get("error"));
    let text = |value: Option<&Value>| value.and_then(Value::as_str).map(str::to_string);
    let (code, message) = match error {
        Some(Value::Object(_)) => (text(error.and_then(|error| error.get("code"))), text(error.and_then(|error| error.get("message")))),
        Some(Value::String(code)) => (Some(code.clone()), text(parsed.as_ref().and_then(|value| value.get("error_description")))),
        _ => (None, None),
    };
    let message = message.unwrap_or_else(|| if parsed.is_some() { String::new() } else { body.trim().to_string() });
    let message = if message.trim().is_empty() { "no details given".to_string() } else { message.chars().take(MAX_MESSAGE).collect() };
    (code.unwrap_or_default(), message)
}

/// Calls Graph as the sign-in `secret`. `path_and_query` follows the Graph
/// base (`…/v1.0/`); every id in it must have gone through `segment`.
/// `prefer` are `Prefer` header values.
pub async fn call(auth: &MicrosoftAuth, secret: &str, method: Method, path_and_query: &str, body: Option<&Value>, prefer: &[&str]) -> Result<Answer, MicrosoftFailure> {
    let base = auth.graph_base()?;
    send(auth, secret, method, format!("{base}{path_and_query}"), body, prefer).await
}

/// Follows a link Graph gave (`@odata.nextLink`, `@odata.deltaLink`), but
/// only one on this run's Graph base: anything else is unreadable, and no
/// request is made.
pub async fn call_url(auth: &MicrosoftAuth, secret: &str, url: &str, prefer: &[&str]) -> Result<Answer, MicrosoftFailure> {
    let base = auth.graph_base()?;
    if !is_graph_link(&base, url) {
        return Err(MicrosoftFailure::Unreadable(ELSEWHERE.to_string()));
    }
    send(auth, secret, Method::Get, url.to_string(), None, prefer).await
}

/// A link on `base` (which ends in a slash), with nothing odd in it.
pub fn is_graph_link(base: &str, url: &str) -> bool {
    url.len() > base.len() && url.starts_with(base) && !url.chars().any(|character| character.is_whitespace() || character.is_control()) && !url.contains("/../")
}

async fn send(auth: &MicrosoftAuth, secret: &str, method: Method, url: String, body: Option<&Value>, prefer: &[&str]) -> Result<Answer, MicrosoftFailure> {
    let (mut refreshed, mut retries) = (false, 0);
    loop {
        let token = auth.access(secret).await?;
        let request = Request { method, url: url.clone(), bearer: Some(&token), prefer, body: body.map_or(Body::Empty, Body::Json) };
        let reply = auth.transport().send(request).await.map_err(MicrosoftFailure::Network)?;
        if (200..300).contains(&reply.status) {
            let parsed = if reply.body.trim().is_empty() { Ok(Value::Null) } else { serde_json::from_str(&reply.body) };
            return match parsed {
                Ok(body) => Ok(Answer { status: reply.status, body, date: reply.date }),
                Err(error) => Err(MicrosoftFailure::Unreadable(error.to_string())),
            };
        }
        let (code, message) = microsoft_error(&reply.body);
        if reply.status == 401 && !refreshed {
            // The access token may have expired early or been revoked: one fresh one.
            refreshed = true;
            auth.forget_access(secret);
            continue;
        }
        if sent_again(method, reply.status) {
            let seconds = wait_seconds(reply.retry_after.as_deref(), retries);
            if retries < MAX_RATE_RETRIES {
                retries += 1;
                tokio::time::sleep(auth.pace().second * seconds as u32).await;
                continue;
            }
            return Err(MicrosoftFailure::RateLimited { seconds });
        }
        return Err(MicrosoftFailure::Status { status: reply.status, code, message });
    }
}

// One path segment: every character but the unreserved ones percent-encoded,
// so that a Graph id holding `=`, `+` or `/` stays one segment.
pub use crate::google::http::segment;

/// A stand-in for Microsoft that answers from a script, for the tests here
/// and the Outlook engine's.
#[cfg(test)]
pub mod script {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use super::*;

    /// Where the scripted stand-in pretends to be.
    pub const BASE: &str = "http://microsoft.test";

    /// A request as it was sent.
    #[derive(Clone, Debug)]
    pub struct Sent {
        pub method: Method,
        /// The address after `BASE`, with its query.
        pub path: String,
        pub bearer: Option<String>,
        pub prefer: Vec<String>,
        pub json: Option<Value>,
        pub form: Vec<(String, String)>,
    }

    impl Sent {
        pub fn form(&self, name: &str) -> Option<&str> {
            self.form.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str())
        }

        /// The names of the form's fields, in order.
        pub fn form_names(&self) -> Vec<&str> {
            self.form.iter().map(|(key, _)| key.as_str()).collect()
        }
    }

    struct Route {
        method: Method,
        /// Without a query, it answers every query; with one, only that one.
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

        /// Answers requests to `path` (after `BASE`) with `replies`, in turn.
        /// A `path` with a query answers that query only, and comes first.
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
            let prefer = request.prefer.iter().map(|value| value.to_string()).collect();
            self.sent.lock().unwrap().push(Sent { method: request.method, path: path.clone(), bearer: request.bearer.map(str::to_string), prefer, json, form });
            let bare = path.split('?').next().unwrap_or(&path).to_string();
            let mut routes = self.routes.lock().unwrap();
            let index = routes
                .iter()
                .position(|route| route.method == request.method && route.path == path)
                .or_else(|| routes.iter().position(|route| route.method == request.method && route.path == bare));
            let reply = match index.map(|index| &mut routes[index]) {
                Some(route) if route.replies.len() > 1 => route.replies.pop_front().unwrap(),
                Some(route) => route.replies[0].clone(),
                None => Ok(error(404, "ResourceNotFound", &format!("No route for {bare}"))),
            };
            Box::pin(async move { reply })
        }
    }

    pub fn ok(body: Value) -> Reply {
        Reply { status: 200, retry_after: None, date: None, body: body.to_string() }
    }

    pub fn created(body: Value) -> Reply {
        Reply { status: 201, ..ok(body) }
    }

    /// A Graph error in Microsoft's shape.
    pub fn error(status: u16, code: &str, message: &str) -> Reply {
        let body = serde_json::json!({
            "error": { "code": code, "message": message, "innerError": { "date": "2026-11-15T09:00:00", "request-id": "r", "client-request-id": "c" } }
        })
        .to_string();
        Reply { status, retry_after: None, date: None, body }
    }

    /// The token endpoint's error, with Microsoft's numbered code in the description.
    pub fn oauth(status: u16, error: &str, aadsts: u32) -> Reply {
        let body = serde_json::json!({
            "error": error, "error_description": format!("AADSTS{aadsts}: As the test says."), "error_codes": [aadsts],
            "timestamp": "2026-11-15 09:00:00Z", "trace_id": "t", "correlation_id": "c"
        })
        .to_string();
        Reply { status, retry_after: None, date: None, body }
    }

    /// The token endpoint's answer to a refresh, with a rotated refresh token.
    pub fn access(token: &str, refresh_token: &str) -> Reply {
        ok(serde_json::json!({
            "token_type": "Bearer", "scope": super::super::TASKS_SCOPE, "expires_in": 3599, "ext_expires_in": 3599,
            "access_token": token, "refresh_token": refresh_token
        }))
    }

    /// Waits of a millisecond instead of seconds.
    pub const QUICK: Pace = Pace { second: Duration::from_millis(1) };
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const TODO: &str = "Microsoft To Do was not allowed when you signed in. Sign in with Microsoft again and leave Microsoft To Do ticked.";
    const CALENDAR: &str = "Outlook Calendar was not allowed when you signed in. Sign in with Microsoft again and leave Outlook Calendar ticked.";

    #[test]
    fn microsoft_s_errors_become_the_errors_the_core_knows() {
        let status = |status: u16, code: &str, message: &str| MicrosoftFailure::Status { status, code: code.into(), message: message.into() };
        assert!(matches!(status(401, "InvalidAuthenticationToken", "Access token has expired.").into_api(Api::Todo), ApiError::Unauthorized));
        assert!(matches!(MicrosoftFailure::SignedOut.into_api(Api::Calendar), ApiError::Unauthorized));
        assert!(matches!(MicrosoftFailure::Client.into_api(Api::Todo), ApiError::Setup(message) if message == MICROSOFT_CLIENT_REFUSED));
        assert!(matches!(MicrosoftFailure::PublicClient.into_api(Api::Calendar), ApiError::Setup(message) if message == MICROSOFT_PUBLIC_CLIENT));
        assert!(matches!(MicrosoftFailure::NoMock.into_api(Api::Todo), ApiError::Network(message) if message == NO_MOCK));
        assert!(matches!(MicrosoftFailure::Network("no connection".into()).into_api(Api::Todo), ApiError::Network(message) if message == "no connection"));
        assert!(matches!(MicrosoftFailure::RateLimited { seconds: 4 }.into_api(Api::Todo), ApiError::RateLimited(Some(4))));
        assert!(matches!(MicrosoftFailure::Unreadable("x".into()).into_api(Api::Todo), ApiError::Server(message) if message == "its answer could not be read (x)"));
        for limited in [429, 503, 504] {
            assert!(matches!(status(limited, "TooManyRequests", "x").into_api(Api::Todo), ApiError::RateLimited(None)), "{limited}");
        }
        assert!(matches!(status(500, "InternalServerError", "x").into_api(Api::Todo), ApiError::Server(message) if message == "it answered 500"));
        assert!(matches!(status(502, "", "x").into_api(Api::Todo), ApiError::Server(message) if message == "it answered 502"));
        assert!(matches!(status(400, "BadRequest", "Invalid filter clause").into_api(Api::Todo), ApiError::Rejected { status: 400, message } if message == "Invalid filter clause"));
        assert!(matches!(status(404, "ErrorItemNotFound", "The specified object was not found.").into_api(Api::Todo), ApiError::Rejected { status: 404, .. }));

        // A permission left out of the sign-in, by code or by a message naming a scope or permission.
        for code in ["ErrorAccessDenied", "AccessDenied", "Authorization_RequestDenied"] {
            assert!(matches!(status(403, code, "Access is denied.").into_api(Api::Todo), ApiError::Setup(message) if message == TODO), "{code}");
        }
        assert!(matches!(status(403, "Forbidden", "Missing scope permissions on the request.").into_api(Api::Calendar), ApiError::Setup(message) if message == CALENDAR));
        assert!(matches!(status(403, "Forbidden", "Insufficient privileges: Permission denied").into_api(Api::Todo), ApiError::Setup(message) if message == TODO));
        // Any other refusal is that request's.
        assert!(matches!(status(403, "Forbidden", "Forbidden").into_api(Api::Todo), ApiError::Rejected { status: 403, .. }));
        // A mailbox Graph cannot open, whatever the status.
        for (code, answered) in [("MailboxNotEnabledForRESTAPI", 404), ("MailboxNotSupportedForRESTAPI", 400), ("MailboxNotEnabledForRESTAPI", 403)] {
            assert!(matches!(status(answered, code, "x").into_api(Api::Todo), ApiError::Setup(message) if message == MAILBOX), "{code}");
        }
        assert_eq!(status(404, "ErrorItemNotFound", "x").status(), Some(404));
        assert_eq!(status(410, "syncStateNotFound", "x").code(), Some("syncStateNotFound"));
        assert_eq!(MicrosoftFailure::SignedOut.status(), None);
    }

    #[test]
    fn graph_s_and_the_token_endpoint_s_errors_are_read() {
        let graph = json!({ "error": { "code": "ErrorItemNotFound", "message": "The specified object was not found in the store.", "innerError": { "date": "x" } } });
        assert_eq!(microsoft_error(&graph.to_string()), ("ErrorItemNotFound".to_string(), "The specified object was not found in the store.".to_string()));
        let token = json!({ "error": "invalid_grant", "error_description": "AADSTS70008: The provided authorization code or refresh token has expired.", "error_codes": [70008] });
        assert_eq!(microsoft_error(&token.to_string()).0, "invalid_grant");
        assert!(microsoft_error(&token.to_string()).1.starts_with("AADSTS70008:"));
        assert_eq!(microsoft_error("<html>Bad gateway</html>"), (String::new(), "<html>Bad gateway</html>".to_string()));
        assert_eq!(microsoft_error(""), (String::new(), "no details given".to_string()));
        assert_eq!(microsoft_error(&json!({ "error": { "code": "x", "message": "y".repeat(500) } }).to_string()).1.len(), 200);
    }

    #[test]
    fn waits_follow_retry_after_or_one_two_four_seconds() {
        assert_eq!(wait_seconds(Some(" 3 "), 0), 3);
        assert_eq!(wait_seconds(Some("600"), 0), 60);
        assert_eq!(wait_seconds(None, 0), 1);
        assert_eq!(wait_seconds(Some("Wed, 21 Oct 2026 07:28:00 GMT"), 1), 2);
        assert_eq!(wait_seconds(None, 2), 4);
        assert_eq!(wait_seconds(None, 9), 4);
        assert!(limited(429) && limited(503) && limited(504));
        assert!(!limited(500) && !limited(403));
    }

    #[test]
    fn only_links_on_this_run_s_graph_are_followed() {
        let base = "https://graph.microsoft.com/v1.0/";
        assert!(is_graph_link(base, "https://graph.microsoft.com/v1.0/me/todo/lists/l1/tasks/delta?$deltatoken=abc"));
        for elsewhere in [
            "https://graph.microsoft.com.evil.example/v1.0/me",
            "https://evil.example/https://graph.microsoft.com/v1.0/me",
            "http://graph.microsoft.com/v1.0/me",
            "https://graph.microsoft.com/beta/me",
            "https://graph.microsoft.com/v1.0/",
            "https://graph.microsoft.com/v1.0/me/../../x",
            "https://graph.microsoft.com/v1.0/me x",
        ] {
            assert!(!is_graph_link(base, elsewhere), "{elsewhere}");
        }
        assert!(is_graph_link("http://127.0.0.1:8790/v1.0/", "http://127.0.0.1:8790/v1.0/me/todo/lists?$skiptoken=x"));
        assert!(!is_graph_link("http://127.0.0.1:8790/v1.0/", "http://localhost:8790/v1.0/me/todo/lists"));
    }

    #[test]
    fn graph_ids_stay_one_segment() {
        assert_eq!(segment("AAMkAGI2THVSAAA="), "AAMkAGI2THVSAAA%3D");
        assert_eq!(segment("AQMkADAw+ATM0/LTAwAi0="), "AQMkADAw%2BATM0%2FLTAwAi0%3D");
        assert_eq!(segment("a-b_c"), "a-b_c");
    }

    #[test]
    fn a_post_is_sent_again_only_after_a_429_so_that_nothing_is_added_twice() {
        use std::sync::Arc;

        use super::script::{self, Script};
        use crate::microsoft::{testing, TASKS_SCOPE};

        const TASKS: &str = "/v1.0/me/todo/lists/L/tasks";
        let made = || script::created(json!({ "id": "n1", "title": "Buy milk", "status": "notStarted" }));
        let body = json!({ "title": "Buy milk" });
        let sent = |script: &Script, method: Method, path: &str| script.sent().iter().filter(|each| each.method == method && each.path == path).count();
        for (limited, retried) in [(503, false), (504, false), (429, true)] {
            let script = Arc::new(
                Script::new()
                    .on(Method::Post, "/common/oauth2/v2.0/token", vec![script::access("a", "r")])
                    .on(Method::Post, TASKS, vec![Reply { retry_after: Some("0".into()), ..script::error(limited, "ServiceUnavailable", "x") }, made()]),
            );
            let auth = testing::auth(&testing::store(Some(("refresh-1", TASKS_SCOPE))), &script);
            let secret = auth.sign_in_secret().unwrap();
            let answer = tauri::async_runtime::block_on(call(&auth, &secret, Method::Post, "me/todo/lists/L/tasks", Some(&body), &[]));
            if retried {
                // Graph did nothing with a limited request: it is sent again.
                assert_eq!(answer.unwrap().body["id"], "n1");
                assert_eq!(sent(&script, Method::Post, TASKS), 2);
            } else {
                // It may have made the task: the error goes back at once, for the queue to look for the task first.
                let failure = answer.unwrap_err();
                assert_eq!(failure.status(), Some(limited));
                assert!(matches!(failure.into_api(Api::Todo), ApiError::RateLimited(None)), "{limited}");
                assert_eq!(sent(&script, Method::Post, TASKS), 1, "{limited}");
            }
        }
        // A PATCH sets values, so it is sent again after a 503 as before.
        let script = Arc::new(
            Script::new()
                .on(Method::Post, "/common/oauth2/v2.0/token", vec![script::access("a", "r")])
                .on(Method::Patch, "/v1.0/me/todo/lists/L/tasks/t1", vec![script::error(503, "ServiceUnavailable", "x"), script::ok(json!({ "id": "t1" }))]),
        );
        let auth = testing::auth(&testing::store(Some(("refresh-1", TASKS_SCOPE))), &script);
        let secret = auth.sign_in_secret().unwrap();
        let answer = tauri::async_runtime::block_on(call(&auth, &secret, Method::Patch, "me/todo/lists/L/tasks/t1", Some(&json!({ "status": "completed" })), &[]));
        assert_eq!(answer.unwrap().body["id"], "t1");
        assert_eq!(sent(&script, Method::Patch, "/v1.0/me/todo/lists/L/tasks/t1"), 2);
        assert!(sent_again(Method::Get, 503) && sent_again(Method::Patch, 504) && sent_again(Method::Post, 429));
        assert!(!sent_again(Method::Post, 503) && !sent_again(Method::Post, 504) && !sent_again(Method::Get, 500));
    }

    #[test]
    fn a_reply_shows_its_status_and_never_its_body() {
        let reply = Reply { status: 200, retry_after: Some("3".into()), date: None, body: r#"{"access_token":"secret-access","refresh_token":"secret-refresh"}"#.into() };
        let shown = format!("{reply:?} {reply:#?}");
        assert!(shown.contains("200"), "{shown}");
        for kept_out in ["secret-access", "secret-refresh", "access_token", "body"] {
            assert!(!shown.contains(kept_out), "{kept_out}: {shown}");
        }
    }
}
