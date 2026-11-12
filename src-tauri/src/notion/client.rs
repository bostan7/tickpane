//! Requests to Notion: the headers it asks for, the spacing it allows, the
//! retries it asks for, and its error objects turned into `ApiError`s.
//!
//! The token goes into the Authorization header only: never into an address,
//! a log line or a message.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::header::{DATE, RETRY_AFTER};
use serde_json::Value;

use crate::source::model::ApiError;
use crate::source::Fut;

pub const API_BASE: &str = "https://api.notion.com";
/// The API version every request names (the newest on developers.notion.com
/// on 2026-11-11; it has data sources).
pub const VERSION: &str = "2026-03-11";
/// Requests start at least this far apart: Notion allows about three a
/// second per integration, and its data source queries have the same limit.
const GAP: Duration = Duration::from_millis(340);
/// A 429 is waited out and the request sent again this many times within one
/// operation; then the operation gives up with `RateLimited`.
const MAX_RATE_RETRIES: u32 = 3;
/// The wait when a 429 names none, and the longest wait taken, in seconds.
const DEFAULT_WAIT_SECONDS: u64 = 1;
const MAX_WAIT_SECONDS: u64 = 30;
/// A 409 (a conflict with another change saved at the same moment) is tried once more.
const MAX_CONFLICT_RETRIES: u32 = 1;
/// Notion's error messages are cut to this many characters.
const MAX_MESSAGE: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Patch,
}

/// How many more 429s one operation (a read, a batch of changes, an add)
/// may wait out, across all of its requests, and whether its requests may
/// start without the spacing.
#[derive(Debug)]
pub struct Retries {
    left: AtomicU32,
    /// The requests go one right after the other, a short burst that Notion
    /// allows, until Notion first answers 429; from then on they are spaced.
    burst: AtomicBool,
}

impl Default for Retries {
    fn default() -> Retries {
        Retries { left: AtomicU32::new(MAX_RATE_RETRIES), burst: AtomicBool::new(false) }
    }
}

impl Retries {
    /// For a few changes that must go out quickly, such as the ticked tasks
    /// when the app closes: no spacing until Notion asks to slow down.
    pub fn burst() -> Retries {
        Retries { burst: AtomicBool::new(true), ..Retries::default() }
    }

    fn left(&self) -> bool {
        self.left.load(Ordering::SeqCst) > 0
    }

    /// One 429 waited out; the requests after it keep the spacing.
    fn take(&self) {
        let _ = self.left.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |left| left.checked_sub(1));
        self.burst.store(false, Ordering::SeqCst);
    }

    fn bursting(&self) -> bool {
        self.burst.load(Ordering::SeqCst)
    }
}

/// What came back for one request.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub retry_after: Option<String>,
    /// The `Date` header: the time by Notion's clock.
    pub date: Option<String>,
    pub body: String,
}

/// Sends one request. The only implementation outside the tests is `Http`.
pub trait Transport: Send + Sync {
    /// `path` follows `/v1/`, with its query if it has one. Errors are
    /// `ApiError::Network`: the request did not complete.
    fn send<'a>(&'a self, token: &'a str, method: Method, path: &'a str, body: Option<&'a Value>) -> Fut<'a, Result<Reply, ApiError>>;
}

/// Notion over HTTPS, or its stand-in in a test run.
pub struct Http {
    http: reqwest::Client,
    /// Where requests go; an error is the reason none may be made at all.
    base: Result<String, String>,
}

impl Http {
    pub fn new(base: Result<String, String>) -> Result<Http, String> {
        let http = reqwest::Client::builder()
            .user_agent(concat!("Tickpane/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|error| format!("could not set up networking: {error}"))?;
        Ok(Http { http, base })
    }
}

impl Transport for Http {
    fn send<'a>(&'a self, token: &'a str, method: Method, path: &'a str, body: Option<&'a Value>) -> Fut<'a, Result<Reply, ApiError>> {
        Box::pin(async move {
            let base = self.base.as_ref().map_err(|reason| ApiError::Network(reason.clone()))?;
            let url = format!("{base}/v1/{path}");
            let request = match method {
                Method::Get => self.http.get(url),
                Method::Post => self.http.post(url),
                Method::Patch => self.http.patch(url),
            };
            let mut request = request.bearer_auth(token).header("Notion-Version", VERSION);
            if let Some(body) = body {
                // Also sets Content-Type: application/json.
                request = request.json(body);
            }
            let response = request.send().await.map_err(network)?;
            let header = |name| response.headers().get(name).and_then(|value: &reqwest::header::HeaderValue| value.to_str().ok()).map(str::to_string);
            let (status, retry_after, date) = (response.status().as_u16(), header(RETRY_AFTER), header(DATE));
            let body = response.text().await.map_err(network)?;
            Ok(Reply { status, retry_after, date, body })
        })
    }
}

/// How fast requests may go. Tests make the waits short.
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    /// The least time between the starts of two requests.
    pub gap: Duration,
    /// How long one second of a `Retry-After` lasts.
    pub second: Duration,
}

impl Pace {
    pub const NOTION: Pace = Pace { gap: GAP, second: Duration::from_secs(1) };
}

/// What a request is for, which decides what some of Notion's refusals mean.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose<'a> {
    /// Reading the schema of the database that is mapped, named if its name
    /// is known. Not shared any more, no access, or a property Notion cannot
    /// use: something to fix in Settings.
    Database(Option<&'a str>),
    /// Reading the pages of the database that is mapped, named if its name is
    /// known: as `Database`, except that a property Notion cannot use is for
    /// Settings only when Notion names one the mapping holds (`mapped`, as
    /// `mapping::mapped_words` gives them); otherwise it is a refusal.
    Pages { database: Option<&'a str>, mapped: &'a [String] },
    /// Adding a page to that database: not shared any more is for Settings,
    /// anything else is a refusal of that one page.
    Create(&'a str),
    /// One page: changing it or reading it or its content. Every refusal is that page's.
    Page,
    /// Anything else: the token, the search, another database.
    Other,
}

/// A successful answer.
#[derive(Clone, Debug)]
pub struct Answer {
    pub body: String,
    /// The time Notion answered, by its clock, when it said.
    pub date: Option<String>,
}

/// One client for every request of the Notion source, so that the spacing
/// holds for all of them together.
pub struct Client {
    transport: Arc<dyn Transport>,
    pace: Pace,
    /// When the last request started; held while a request waits its turn.
    last_start: tokio::sync::Mutex<Option<Instant>>,
}

impl Client {
    pub fn new(transport: Arc<dyn Transport>, pace: Pace) -> Client {
        Client { transport, pace, last_start: tokio::sync::Mutex::new(None) }
    }

    /// Sends a request, waiting for its turn (unless the operation is a
    /// burst), and again after a 429 (as long as the operation has retries
    /// left) or a 409 (once).
    pub async fn call(&self, token: &str, method: Method, path: &str, body: Option<&Value>, purpose: Purpose<'_>, retries: &Retries) -> Result<Answer, ApiError> {
        let mut conflicts = 0;
        loop {
            if retries.bursting() {
                // The requests that follow still keep their distance from this one.
                *self.last_start.lock().await = Some(Instant::now());
            } else {
                self.wait_turn().await;
            }
            let reply = self.transport.send(token, method, path, body).await?;
            match next_step(reply.status, reply.retry_after.as_deref(), retries.left(), conflicts) {
                Step::Done => {
                    return match error_of(reply.status, reply.retry_after.as_deref(), &reply.body, purpose) {
                        Some(error) => Err(error),
                        None => Ok(Answer { body: reply.body, date: reply.date }),
                    };
                }
                Step::Wait(seconds) => {
                    retries.take();
                    tokio::time::sleep(self.pace.second * seconds as u32).await;
                }
                Step::Again => conflicts += 1,
            }
        }
    }

    async fn wait_turn(&self) {
        let mut last = self.last_start.lock().await;
        let wait = wait_before(*last, Instant::now(), self.pace.gap);
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
        *last = Some(Instant::now());
    }
}

/// How long a request must wait so that it starts `gap` after the last one.
fn wait_before(last: Option<Instant>, now: Instant, gap: Duration) -> Duration {
    last.map_or(Duration::ZERO, |at| (at + gap).saturating_duration_since(now))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// The answer stands, success or not.
    Done,
    /// Rate limited: send it again after this many seconds.
    Wait(u64),
    /// A conflict: send it again (after the usual spacing).
    Again,
}

/// What to do with an answer, given whether the operation may still wait out
/// a 429 and how many 409s this request has had.
fn next_step(status: u16, retry_after: Option<&str>, may_wait: bool, conflicts: u32) -> Step {
    match status {
        429 if may_wait => Step::Wait(wait_seconds(retry_after)),
        409 if conflicts < MAX_CONFLICT_RETRIES => Step::Again,
        _ => Step::Done,
    }
}

/// The seconds a 429 asks for: `Retry-After` in whole seconds, else 1, and at most 30.
pub fn wait_seconds(retry_after: Option<&str>) -> u64 {
    retry_after.and_then(|value| value.trim().parse::<u64>().ok()).unwrap_or(DEFAULT_WAIT_SECONDS).min(MAX_WAIT_SECONDS)
}

/// The error an answer stands for; `None` for a success.
pub fn error_of(status: u16, retry_after: Option<&str>, body: &str, purpose: Purpose) -> Option<ApiError> {
    if (200..300).contains(&status) {
        return None;
    }
    let (code, message) = notion_error(body);
    Some(match status {
        401 => ApiError::Unauthorized,
        429 => ApiError::RateLimited(Some(wait_seconds(retry_after))),
        500..=599 => ApiError::Server(format!("it answered {status}")),
        _ => match purpose {
            Purpose::Database(name) | Purpose::Pages { database: name, .. } => match status {
                404 => ApiError::Setup(not_shared(name)),
                403 => ApiError::Setup(no_access(name)),
                400 if code == "validation_error" && message.to_lowercase().contains("propert") && names_a_mapped_property(&message, purpose) => {
                    ApiError::Setup(remap(name, &message))
                }
                _ => ApiError::Rejected { status, message },
            },
            Purpose::Create(name) if status == 404 => ApiError::Setup(not_shared(Some(name))),
            Purpose::Page if status == 404 => ApiError::Rejected {
                status,
                message: "Notion could not find that page. It may have been deleted, or it is no longer shared with the Tickpane integration".to_string(),
            },
            _ => ApiError::Rejected { status, message },
        },
    })
}

/// Whether a refusal about a property concerns the mapping: always for the
/// schema, which is where the mapping's properties are, and for the pages
/// only when Notion names one of the properties the mapping holds.
fn names_a_mapped_property(message: &str, purpose: Purpose) -> bool {
    match purpose {
        Purpose::Database(_) => true,
        Purpose::Pages { mapped, .. } => mapped.iter().any(|word| names(message, word)),
        Purpose::Create(_) | Purpose::Page | Purpose::Other => false,
    }
}

/// Whether `word` stands in `message` on its own, not inside a longer word.
fn names(message: &str, word: &str) -> bool {
    if word.is_empty() {
        return false;
    }
    let alone = |character: Option<char>| character.is_none_or(|character| !character.is_alphanumeric());
    message.match_indices(word).any(|(at, _)| alone(message[..at].chars().next_back()) && alone(message[at + word.len()..].chars().next()))
}

fn database(name: Option<&str>) -> String {
    name.map_or_else(|| "that Notion database".to_string(), |name| format!("the Notion database “{name}”"))
}

/// The mapped database answered 404: the integration has lost access to it.
pub fn not_shared(name: Option<&str>) -> String {
    let what = database(name);
    let mut first: String = what.chars().take(1).flat_map(char::to_uppercase).collect();
    first.push_str(&what.chars().skip(1).collect::<String>());
    format!(
        "{first} is not shared with the Tickpane integration any more. In Notion, open it, choose ··· → Connections and add the integration, or choose another database in Settings."
    )
}

fn no_access(name: Option<&str>) -> String {
    format!(
        "The Tickpane integration may not read {}. In Notion, check the integration's capabilities and connections, or choose another database in Settings.",
        database(name)
    )
}

fn remap(name: Option<&str>, message: &str) -> String {
    let message = message.trim().trim_end_matches('.');
    let what = name.map_or_else(|| "that database".to_string(), |name| format!("the database “{name}”"));
    format!("Notion could not read {what} with the properties chosen for it ({message}). Choose them again in Settings → Source.")
}

/// The `code` and `message` of Notion's error object, falling back to the raw body.
fn notion_error(body: &str) -> (String, String) {
    let parsed = serde_json::from_str::<Value>(body).ok();
    let field = |name: &str| parsed.as_ref().and_then(|value| value.get(name)).and_then(Value::as_str).map(str::to_string);
    let code = field("code").unwrap_or_default();
    let text = field("message").unwrap_or_else(|| body.trim().to_string());
    let message = if text.is_empty() { "no details given".to_string() } else { text.chars().take(MAX_MESSAGE).collect() };
    (code, message)
}

fn network(error: reqwest::Error) -> ApiError {
    let message = if error.is_timeout() {
        "the request timed out".to_string()
    } else if error.is_connect() {
        "no connection".to_string()
    } else {
        error.without_url().to_string()
    };
    ApiError::Network(message)
}

/// A stand-in for Notion that answers from a script, for the tests.
#[cfg(test)]
pub mod script {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use super::*;

    /// A request as it was sent.
    #[derive(Clone, Debug)]
    pub struct Sent {
        pub token: String,
        pub method: Method,
        pub path: String,
        pub body: Option<Value>,
    }

    struct Route {
        method: Method,
        path: String,
        /// Answered in turn; the last one again and again.
        replies: VecDeque<Reply>,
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

        /// Answers requests to `path` (without its query) with `replies`, in turn.
        pub fn on(self, method: Method, path: &str, replies: Vec<Reply>) -> Script {
            assert!(!replies.is_empty());
            self.routes.lock().unwrap().push(Route { method, path: path.to_string(), replies: replies.into() });
            self
        }

        pub fn sent(&self) -> Vec<Sent> {
            self.sent.lock().unwrap().clone()
        }
    }

    impl Transport for Script {
        fn send<'a>(&'a self, token: &'a str, method: Method, path: &'a str, body: Option<&'a Value>) -> Fut<'a, Result<Reply, ApiError>> {
            self.sent.lock().unwrap().push(Sent { token: token.to_string(), method, path: path.to_string(), body: body.cloned() });
            let bare = path.split('?').next().unwrap_or(path);
            let mut routes = self.routes.lock().unwrap();
            let reply = match routes.iter_mut().find(|route| route.method == method && route.path == bare) {
                Some(route) if route.replies.len() > 1 => route.replies.pop_front().unwrap(),
                Some(route) => route.replies[0].clone(),
                None => error(404, "invalid_request_url", &format!("Invalid request URL: {bare}")),
            };
            Box::pin(async move { Ok(reply) })
        }
    }

    pub fn ok(body: Value) -> Reply {
        Reply { status: 200, retry_after: None, date: None, body: body.to_string() }
    }

    pub fn ok_text(body: &str) -> Reply {
        Reply { status: 200, retry_after: None, date: None, body: body.to_string() }
    }

    pub fn error(status: u16, code: &str, message: &str) -> Reply {
        let body = serde_json::json!({ "object": "error", "status": status, "code": code, "message": message }).to_string();
        Reply { status, retry_after: None, date: None, body }
    }

    pub fn limited(retry_after: &str) -> Reply {
        Reply { retry_after: Some(retry_after.to_string()), ..error(429, "rate_limited", "You have been rate limited.") }
    }

    /// Waits of a millisecond instead of seconds.
    pub const QUICK: Pace = Pace { gap: Duration::ZERO, second: Duration::from_millis(1) };
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::script::{self, Script};
    use super::*;

    fn run<T>(future: impl std::future::Future<Output = T>) -> T {
        tauri::async_runtime::block_on(future)
    }

    #[test]
    fn requests_start_a_gap_apart() {
        let now = Instant::now();
        let gap = Duration::from_millis(340);
        assert_eq!(wait_before(None, now, gap), Duration::ZERO);
        assert_eq!(wait_before(Some(now), now, gap), gap);
        assert_eq!(wait_before(Some(now), now + Duration::from_millis(100), gap), Duration::from_millis(240));
        assert_eq!(wait_before(Some(now), now + Duration::from_secs(1), gap), Duration::ZERO);
    }

    #[test]
    fn a_rate_limit_is_waited_out_three_times_and_a_conflict_once() {
        assert_eq!(next_step(200, None, true, 0), Step::Done);
        assert_eq!(next_step(429, Some("2"), true, 0), Step::Wait(2));
        assert_eq!(next_step(429, None, true, 0), Step::Wait(1));
        assert_eq!(next_step(429, Some("1"), false, 0), Step::Done);
        assert_eq!(next_step(409, None, true, 0), Step::Again);
        assert_eq!(next_step(409, None, true, 1), Step::Done);
        assert_eq!(next_step(503, None, true, 0), Step::Done);
        let retries = Retries::default();
        for _ in 0..3 {
            assert!(retries.left());
            retries.take();
        }
        assert!(!retries.left());
        retries.take();
        assert!(!retries.left());
        // Retry-After in whole seconds, 1 when missing or unreadable, at most 30.
        assert_eq!(wait_seconds(Some(" 3 ")), 3);
        assert_eq!(wait_seconds(Some("0")), 0);
        assert_eq!(wait_seconds(Some("Wed, 21 Oct 2026 07:28:00 GMT")), 1);
        assert_eq!(wait_seconds(None), 1);
        assert_eq!(wait_seconds(Some("120")), 30);
    }

    fn body(code: &str, message: &str) -> String {
        json!({ "object": "error", "status": 400, "code": code, "message": message }).to_string()
    }

    #[test]
    fn notions_errors_become_the_errors_the_core_knows() {
        let read = Purpose::Database(Some("Tasks"));
        assert!(error_of(200, None, "{}", read).is_none());
        assert!(matches!(error_of(401, None, &body("unauthorized", "API token is invalid."), Purpose::Other), Some(ApiError::Unauthorized)));
        assert!(matches!(error_of(429, Some("4"), "", read), Some(ApiError::RateLimited(Some(4)))));
        assert!(matches!(error_of(502, None, "<html>", Purpose::Page), Some(ApiError::Server(message)) if message == "it answered 502"));

        // The database is not shared any more: something to change in Settings, naming it.
        match error_of(404, None, &body("object_not_found", "Could not find data_source with ID: x."), read) {
            Some(ApiError::Setup(message)) => assert_eq!(
                message,
                "The Notion database “Tasks” is not shared with the Tickpane integration any more. In Notion, open it, choose ··· → Connections and add the integration, or choose another database in Settings."
            ),
            other => panic!("{other:?}"),
        }
        assert!(matches!(error_of(404, None, "", Purpose::Database(None)), Some(ApiError::Setup(message)) if message.starts_with("That Notion database is not shared")));
        assert!(matches!(error_of(404, None, "", Purpose::Create("Tasks")), Some(ApiError::Setup(message)) if message.contains("“Tasks”")));
        assert!(matches!(error_of(403, None, &body("restricted_resource", "Insufficient permissions."), read), Some(ApiError::Setup(message)) if message.contains("may not read the Notion database “Tasks”")));

        // A read that names a property the mapping holds: remap. Any other 400 is a refusal.
        match error_of(400, None, &body("validation_error", "Could not find property with name or id: %3AUPp."), read) {
            Some(ApiError::Setup(message)) => assert_eq!(
                message,
                "Notion could not read the database “Tasks” with the properties chosen for it (Could not find property with name or id: %3AUPp). Choose them again in Settings → Source."
            ),
            other => panic!("{other:?}"),
        }
        assert!(matches!(error_of(400, None, &body("validation_error", "body.start_cursor provided is invalid."), read), Some(ApiError::Rejected { status: 400, .. })));

        // A write that Notion refuses is that change's, with Notion's message.
        match error_of(400, None, &body("validation_error", "Due.date.start should be a valid ISO 8601 date string."), Purpose::Page) {
            Some(ApiError::Rejected { status, message }) => {
                assert_eq!(status, 400);
                assert_eq!(message, "Due.date.start should be a valid ISO 8601 date string.");
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(error_of(404, None, "", Purpose::Page), Some(ApiError::Rejected { status: 404, message }) if message.starts_with("Notion could not find that page")));
        assert!(matches!(error_of(400, None, "plain words", Purpose::Other), Some(ApiError::Rejected { message, .. }) if message == "plain words"));
        assert!(matches!(error_of(409, None, "", Purpose::Other), Some(ApiError::Rejected { message, .. }) if message == "no details given"));
        let long = body("validation_error", &"x".repeat(500));
        assert!(matches!(error_of(400, None, &long, Purpose::Page), Some(ApiError::Rejected { message, .. }) if message.len() == 200));
    }

    #[test]
    fn a_refused_page_query_is_for_settings_only_when_notion_names_a_mapped_property() {
        let mapped = ["%3AUPp".to_string(), ":UPp".to_string(), "Due".to_string()];
        let pages = Purpose::Pages { database: Some("Tasks"), mapped: &mapped };
        let answer = |message: &str| error_of(400, None, &body("validation_error", message), pages);
        for message in ["Could not find property with name or id: %3AUPp.", "Could not find property with name or id: :UPp.", "The property Due is not a date property."] {
            match answer(message) {
                Some(ApiError::Setup(text)) => assert!(text.starts_with("Notion could not read the database “Tasks” with the properties chosen for it"), "{text}"),
                other => panic!("{message}: {other:?}"),
            }
        }
        // Another property, none at all, or the name only inside another word: that request's refusal.
        for message in [
            "Could not find sort property with name or id: Created.",
            "body.filter.property should be defined, instead was `undefined`.",
            "The property Dues is not a date property.",
            "Due should be a date.",
        ] {
            assert!(matches!(answer(message), Some(ApiError::Rejected { status: 400, .. })), "{message}");
        }
        // Not shared any more, or no access: for Settings, as for the schema.
        assert!(matches!(error_of(404, None, "", pages), Some(ApiError::Setup(message)) if message.contains("“Tasks” is not shared")));
        assert!(matches!(error_of(403, None, "", pages), Some(ApiError::Setup(_))));
        // The schema holds the mapped properties: any property it cannot use there is for Settings.
        let schema = Purpose::Database(Some("Tasks"));
        assert!(matches!(error_of(400, None, &body("validation_error", "Could not find property with name or id: Created."), schema), Some(ApiError::Setup(_))));

        assert!(names("id: Due.", "Due") && names("Due", "Due") && names("(Kq%7BN)", "Kq%7BN"));
        assert!(!names("Dues", "Due") && !names("Overdue", "due") && !names("anything", ""));
    }

    #[test]
    fn a_burst_goes_without_the_spacing_until_notion_asks_to_slow_down() {
        let ok = || script::ok(json!({}));
        let script = Arc::new(Script::new().on(Method::Patch, "pages/p1", vec![ok(), ok(), script::limited("0"), ok()]));
        let gap = Duration::from_millis(80);
        let client = Client::new(script.clone(), Pace { gap, second: Duration::from_millis(1) });
        let retries = Retries::burst();
        let send = || client.call("secret", Method::Patch, "pages/p1", None, Purpose::Page, &retries);
        let started = Instant::now();
        let (burst, all) = run(async {
            send().await.unwrap();
            send().await.unwrap();
            let burst = started.elapsed();
            // The 429 is waited out, and from then on the requests are spaced.
            send().await.unwrap();
            send().await.unwrap();
            (burst, started.elapsed())
        });
        assert!(burst < gap, "{burst:?}");
        assert!(all >= gap * 2, "{all:?}");
        assert_eq!(script.sent().len(), 5);
    }

    #[test]
    fn every_request_waits_out_what_notion_asks_and_says_who_it_is() {
        let script = Arc::new(Script::new().on(
            Method::Get,
            "users/me",
            vec![script::limited("1"), script::limited("2"), script::ok(json!({ "object": "user", "type": "bot" }))],
        ));
        let client = Client::new(script.clone(), script::QUICK);
        let answer = run(client.call("secret", Method::Get, "users/me", None, Purpose::Other, &Retries::default())).unwrap();
        assert!(answer.body.contains("bot"));
        let sent = script.sent();
        assert_eq!(sent.len(), 3);
        assert!(sent.iter().all(|each| each.token == "secret" && each.method == Method::Get && each.path == "users/me"));

        // Four in a row: three retries, then the operation gives up.
        let script = Arc::new(Script::new().on(Method::Post, "search", vec![script::limited("1")]));
        let client = Client::new(script.clone(), script::QUICK);
        let answer = run(client.call("secret", Method::Post, "search", Some(&json!({})), Purpose::Other, &Retries::default()));
        assert!(matches!(answer, Err(ApiError::RateLimited(Some(1)))));
        assert_eq!(script.sent().len(), 4);

        // The three retries are for the whole operation, whatever its requests.
        let script = Arc::new(Script::new().on(
            Method::Post,
            "data_sources/ds/query",
            vec![script::limited("1"), script::limited("1"), script::ok(json!({})), script::limited("1"), script::limited("1"), script::ok(json!({}))],
        ));
        let client = Client::new(script.clone(), script::QUICK);
        let retries = Retries::default();
        run(client.call("secret", Method::Post, "data_sources/ds/query", Some(&json!({})), Purpose::Other, &retries)).unwrap();
        let second = run(client.call("secret", Method::Post, "data_sources/ds/query", Some(&json!({})), Purpose::Other, &retries));
        assert!(matches!(second, Err(ApiError::RateLimited(_))));
        assert_eq!(script.sent().len(), 5);

        // A conflict is tried once more.
        let script = Arc::new(Script::new().on(
            Method::Patch,
            "pages/p1",
            vec![script::error(409, "conflict_error", "Conflict."), script::error(409, "conflict_error", "Conflict."), script::ok(json!({}))],
        ));
        let client = Client::new(script.clone(), script::QUICK);
        let answer = run(client.call("secret", Method::Patch, "pages/p1", Some(&json!({})), Purpose::Page, &Retries::default()));
        assert!(matches!(answer, Err(ApiError::Rejected { status: 409, .. })));
        assert_eq!(script.sent().len(), 2);
    }

    #[test]
    fn requests_keep_their_spacing_across_callers() {
        let script = Arc::new(Script::new().on(Method::Get, "users/me", vec![script::ok(json!({}))]));
        let client = Client::new(script, Pace { gap: Duration::from_millis(60), second: Duration::from_millis(1) });
        let started = Instant::now();
        run(async {
            for _ in 0..4 {
                client.call("secret", Method::Get, "users/me", None, Purpose::Other, &Retries::default()).await.unwrap();
            }
        });
        // Three gaps after the first request.
        assert!(started.elapsed() >= Duration::from_millis(180), "{:?}", started.elapsed());
    }

    #[test]
    fn a_test_run_without_a_stand_in_for_notion_sends_nothing() {
        let http = Http::new(Err("this test run has no mock address for Notion".into())).unwrap();
        let answer = run(http.send("secret", Method::Get, "users/me", None));
        assert!(matches!(answer, Err(ApiError::Network(reason)) if reason == "this test run has no mock address for Notion"));
    }
}
