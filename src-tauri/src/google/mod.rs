//! Google: one sign-in (OAuth 2.0 for installed apps) for Google Tasks, which
//! is a task source, and Google Calendar, whose events the widget shows
//! beside the tasks.
//!
//! The OAuth client is the user's own "Desktop app" client from Google Cloud,
//! pasted once in Settings and kept in Credential Manager; the sign-in (the
//! refresh token, with the client it belongs to and the permissions Google
//! granted) is a second entry there, and it is Google Tasks' secret in the
//! engine. Access tokens live in memory only. No token, code, verifier or
//! client secret is ever logged, shown, put into an error text or a file.

pub mod calendar;
pub mod http;
#[cfg(test)]
mod mock;
pub mod oauth;
pub mod tasks;

use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

use self::http::{Api, GoogleFailure, Http, Pace, Transport, NO_MOCK};
pub use self::http::CLIENT_REFUSED;
use crate::credentials::SecretStore;
use crate::source::model::ApiError;
use crate::source::{mock_addresses, MockAddresses, SourceKind};

/// Google Tasks, read and write.
pub const TASKS_SCOPE: &str = "https://www.googleapis.com/auth/tasks";
/// The list of calendars, read only (what calendarList.list accepts).
pub const CALENDAR_LIST_SCOPE: &str = "https://www.googleapis.com/auth/calendar.calendarlist.readonly";
/// The events, read only (what events.list accepts).
pub const CALENDAR_EVENTS_SCOPE: &str = "https://www.googleapis.com/auth/calendar.events.readonly";
/// Adding, changing and deleting events on the calendars the user owns (what
/// events.insert, patch and delete accept); asked for only with the two above.
pub const CALENDAR_WRITE_SCOPE: &str = "https://www.googleapis.com/auth/calendar.events.owned";

/// Google refused the refresh token: what Settings says until the next sign-in.
pub const GOOGLE_SIGNED_OUT: &str = "Google signed Tickpane out. Sign in with Google again (Settings → Google). While your Google Cloud app is in Testing, Google does this every 7 days.";
/// The client cannot be changed or forgotten while a sign-in made with it stands.
pub const SIGN_OUT_FIRST: &str = "Sign out of Google first.";
/// The note of a sign-out that could not reach Google.
pub const REVOKE_FAILED: &str =
    "Signed out on this PC. Google could not be reached to revoke the sign-in; you can remove Tickpane's access at myaccount.google.com/connections.";
/// The user name both entries are saved with.
const USER: &str = "Google";
const CLIENT_ID_SUFFIX: &str = ".apps.googleusercontent.com";
/// An access token with less than this left is refreshed before it is used.
const ACCESS_MARGIN: Duration = Duration::from_secs(60);
/// The longest client ID or secret taken.
const MAX_CLIENT_TEXT: usize = 512;

/// The Credential Manager entry of the OAuth client. A test run against
/// stand-ins has its own and never touches the real one.
pub fn client_entry(mock: bool) -> &'static str {
    crate::identity::credential(mock, "Google OAuth client")
}

/// The Credential Manager entry of the sign-in, which is Google Tasks' secret.
pub fn sign_in_entry(mock: bool) -> &'static str {
    SourceKind::GoogleTasks.credential_target(mock)
}

/// Where Google's endpoints are: Google's own, or one stand-in for all of
/// them in a test run (`tools/mock-google.mjs`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoogleUrls {
    /// The consent page the browser opens.
    pub auth: String,
    pub token: String,
    pub revoke: String,
    /// The Tasks API's base, ending in a slash.
    pub tasks: String,
    /// The Calendar API's base, ending in a slash.
    pub calendar: String,
}

impl GoogleUrls {
    pub fn real() -> GoogleUrls {
        GoogleUrls {
            auth: "https://accounts.google.com/o/oauth2/v2/auth".to_string(),
            token: "https://oauth2.googleapis.com/token".to_string(),
            revoke: "https://oauth2.googleapis.com/revoke".to_string(),
            tasks: "https://tasks.googleapis.com/tasks/v1/".to_string(),
            calendar: "https://www.googleapis.com/calendar/v3/".to_string(),
        }
    }

    /// Every endpoint on one stand-in, at the paths of `tools/mock-google.mjs`.
    pub fn stand_in(base: &str) -> GoogleUrls {
        let base = base.trim().trim_end_matches('/');
        GoogleUrls {
            auth: format!("{base}/o/oauth2/v2/auth"),
            token: format!("{base}/token"),
            revoke: format!("{base}/revoke"),
            tasks: format!("{base}/tasks/v1/"),
            calendar: format!("{base}/calendar/v3/"),
        }
    }

    /// This run's: Google's outside a test run; in one, the stand-in, or,
    /// with none, nowhere at all: the error is the reason.
    pub fn of(addresses: &MockAddresses) -> Result<GoogleUrls, String> {
        if !addresses.any() {
            return Ok(GoogleUrls::real());
        }
        addresses.google.as_deref().map(GoogleUrls::stand_in).ok_or_else(|| NO_MOCK.to_string())
    }
}

/// What the sign-in may be used for, as Google granted it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GrantedScopes {
    pub tasks: bool,
    /// Both read-only calendar permissions: the list and the events.
    pub calendar: bool,
    /// Events may be added and changed on the calendars the user owns: the
    /// write permission, and `calendar` with it.
    pub calendar_write: bool,
}

impl GrantedScopes {
    /// From Google's space-separated `scope`.
    pub fn of(scope: &str) -> GrantedScopes {
        let has = |wanted: &str| scope.split_whitespace().any(|each| each == wanted);
        let calendar = has(CALENDAR_LIST_SCOPE) && has(CALENDAR_EVENTS_SCOPE);
        GrantedScopes { tasks: has(TASKS_SCOPE), calendar, calendar_write: calendar && has(CALENDAR_WRITE_SCOPE) }
    }

    /// Of a sign-in entry's text; nothing for one that cannot be read.
    pub fn of_secret(secret: &str) -> GrantedScopes {
        SignInEntry::read(secret).map(|entry| GrantedScopes::of(&entry.scope)).unwrap_or_default()
    }

    pub fn any(self) -> bool {
        self.tasks || self.calendar
    }
}

/// The sign-in entry's secret, as JSON. Deliberately without `Debug`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SignInEntry {
    pub v: u32,
    pub refresh_token: String,
    pub client_id: String,
    /// The permissions Google granted, space-separated.
    pub scope: String,
}

impl SignInEntry {
    pub fn read(text: &str) -> Option<SignInEntry> {
        serde_json::from_str::<SignInEntry>(text).ok().filter(|entry| entry.v == 1 && !entry.refresh_token.is_empty())
    }

    pub fn text(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// The OAuth client entry's secret, as JSON.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClientEntry {
    client_id: String,
    client_secret: String,
}

/// The user's OAuth client. Its `Debug` leaves the secret out.
#[derive(Clone, PartialEq, Eq)]
pub struct OAuthClient {
    pub id: String,
    pub secret: String,
}

impl std::fmt::Debug for OAuthClient {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("OAuthClient").field("id", &self.id).field("secret", &"***").finish()
    }
}

impl OAuthClient {
    fn read(text: &str) -> Option<OAuthClient> {
        let entry: ClientEntry = serde_json::from_str(text).ok()?;
        Some(OAuthClient { id: entry.client_id, secret: entry.client_secret }).filter(|client| !client.id.is_empty() && !client.secret.is_empty())
    }

    fn text(&self) -> String {
        serde_json::to_string(&ClientEntry { client_id: self.id.clone(), client_secret: self.secret.clone() }).unwrap_or_default()
    }
}

/// The Google sign-in as the pages see it. Mirrored by `GoogleStatus` in
/// src/lib/backend.ts. Never holds a token or the client secret.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GoogleStatus {
    /// An OAuth client ID and secret are saved.
    pub client_saved: bool,
    /// The start and end of the saved client ID, for the user to recognise it.
    pub client_id_hint: Option<String>,
    pub signed_in: bool,
    pub tasks_allowed: bool,
    pub calendar_allowed: bool,
    /// Adding and changing events on the user's own calendars was allowed
    /// too, and the sign-in stands.
    pub calendar_write_allowed: bool,
    /// The saved sign-in was granted that permission, also once Google has
    /// refused the sign-in (`calendar_write_allowed` is then false): Settings
    /// keeps "Add and change events" ticked for the next sign-in. False once
    /// the sign-in is removed.
    pub calendar_write_granted: bool,
    /// A sign-in is waiting for the browser.
    pub signing_in: bool,
    /// Why Google cannot be used now, as a sentence; `None` when nothing.
    pub problem: Option<String>,
    /// The Credential Manager entry names, for Settings to show.
    pub client_entry: &'static str,
    pub token_entry: &'static str,
    /// The calendars chosen for the widget, by id: from the settings, filled in by `app::ui_state`.
    pub calendars: Vec<String>,
}

/// The sign-in, shared by Google Tasks and the calendar.
pub struct GoogleAuth {
    secrets: Arc<dyn SecretStore>,
    /// A test run against stand-ins: their entries are used.
    mock: bool,
    /// Where requests go; an error is the reason none may be made at all.
    urls: Result<GoogleUrls, String>,
    transport: Arc<dyn Transport>,
    pace: Pace,
    state: Mutex<State>,
    /// One refresh at a time, for Google Tasks and the calendar together.
    refreshing: tokio::sync::Mutex<()>,
    /// Told when what `status` says may have changed.
    listener: OnceLock<Box<dyn Fn() + Send + Sync>>,
}

#[derive(Default)]
struct State {
    /// The entries have been read from Credential Manager.
    loaded: bool,
    /// What could not be read from Credential Manager, as a sentence.
    load_problem: Option<String>,
    client: Option<OAuthClient>,
    sign_in: Option<SignInEntry>,
    access: Option<Access>,
    /// Google refused the refresh token of `sign_in` (invalid_grant).
    signed_out: bool,
    /// Google refused the client (invalid_client).
    client_refused: bool,
    pending: Option<Pending>,
    next_sign_in: u64,
}

/// An access token, for the refresh token it was got with.
struct Access {
    refresh_token: String,
    token: String,
    until: Instant,
}

/// A sign-in waiting for the browser.
struct Pending {
    id: u64,
    cancel: Arc<Notify>,
}

impl GoogleAuth {
    /// The sign-in kept in `secrets`, used against Google or, in a test run,
    /// its stand-in. The unit tests never reach Google: they give a stand-in
    /// of their own (`with_transport`).
    pub fn new(secrets: Arc<dyn SecretStore>, mock: bool) -> Result<GoogleAuth, String> {
        let urls = if cfg!(test) { Err("unit tests make no requests to Google".to_string()) } else { GoogleUrls::of(mock_addresses()) };
        Ok(GoogleAuth::with_transport(secrets, mock, urls, Arc::new(Http::new()?), Pace::GOOGLE))
    }

    /// For tests: a transport instead of the network.
    pub fn with_transport(secrets: Arc<dyn SecretStore>, mock: bool, urls: Result<GoogleUrls, String>, transport: Arc<dyn Transport>, pace: Pace) -> GoogleAuth {
        GoogleAuth {
            secrets,
            mock,
            urls,
            transport,
            pace,
            state: Mutex::new(State::default()),
            refreshing: tokio::sync::Mutex::new(()),
            listener: OnceLock::new(),
        }
    }

    /// Calls `listener` whenever what `status` says may have changed (a
    /// sign-in, a sign-out, Google refusing the sign-in). Set once; it is
    /// called with no lock held.
    pub fn on_change(&self, listener: impl Fn() + Send + Sync + 'static) {
        let _ = self.listener.set(Box::new(listener));
    }

    fn changed(&self) {
        if let Some(listener) = self.listener.get() {
            listener();
        }
    }

    /// The state, with the entries read on first use.
    fn held(&self) -> MutexGuard<'_, State> {
        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if !state.loaded {
            state.loaded = true;
            match self.secrets.load(client_entry(self.mock)) {
                Ok(text) => state.client = text.as_deref().and_then(OAuthClient::read),
                Err(error) => {
                    eprintln!("credentials: {error}");
                    state.load_problem = Some(sentence(&error));
                }
            }
            match self.secrets.load(sign_in_entry(self.mock)) {
                Ok(text) => state.sign_in = text.as_deref().and_then(SignInEntry::read),
                Err(error) => {
                    eprintln!("credentials: {error}");
                    state.load_problem = Some(sentence(&error));
                }
            }
        }
        state
    }

    /// Cheap: memory only after the first call.
    pub fn status(&self) -> GoogleStatus {
        let state = self.held();
        let signed_in = is_signed_in(&state);
        // What the saved sign-in was granted, whether or not Google still takes it.
        let saved = state.sign_in.as_ref().map(|entry| GrantedScopes::of(&entry.scope)).unwrap_or_default();
        let granted = if signed_in { saved } else { GrantedScopes::default() };
        let problem = if state.signed_out {
            Some(GOOGLE_SIGNED_OUT.to_string())
        } else if state.client_refused {
            Some(CLIENT_REFUSED.to_string())
        } else {
            state.load_problem.clone()
        };
        GoogleStatus {
            client_saved: state.client.is_some(),
            client_id_hint: state.client.as_ref().map(|client| hint(&client.id)),
            signed_in,
            tasks_allowed: granted.tasks,
            calendar_allowed: granted.calendar,
            calendar_write_allowed: granted.calendar_write,
            calendar_write_granted: saved.calendar_write,
            signing_in: state.pending.is_some(),
            problem,
            client_entry: client_entry(self.mock),
            token_entry: sign_in_entry(self.mock),
            calendars: Vec::new(),
        }
    }

    /// The OAuth client to sign in with. Every lookup of the client goes
    /// through here: today it is the one saved in Credential Manager.
    pub fn client(&self) -> Result<Option<OAuthClient>, String> {
        Ok(self.held().client.clone())
    }

    /// Checks and saves the user's OAuth client. Refused while signed in.
    pub fn save_client(&self, id: &str, secret: &str) -> Result<(), String> {
        let (id, secret) = (id.trim(), secret.trim());
        check_client(id, secret)?;
        if is_signed_in(&self.held()) {
            return Err(SIGN_OUT_FIRST.to_string());
        }
        let client = OAuthClient { id: id.to_string(), secret: secret.to_string() };
        self.secrets.save(client_entry(self.mock), USER, &client.text()).map_err(|error| sentence(&error))?;
        {
            let mut state = self.held();
            state.client = Some(client);
            state.client_refused = false;
        }
        self.changed();
        Ok(())
    }

    /// Removes the saved OAuth client. Refused while signed in.
    pub fn forget_client(&self) -> Result<(), String> {
        if is_signed_in(&self.held()) {
            return Err(SIGN_OUT_FIRST.to_string());
        }
        self.secrets.delete(client_entry(self.mock)).map_err(|error| sentence(&error))?;
        {
            let mut state = self.held();
            state.client = None;
            state.client_refused = false;
        }
        self.changed();
        Ok(())
    }

    /// The sign-in entry's text (Google Tasks' secret) while there is one,
    /// even when Google has refused it (`status().problem` then says so).
    pub fn sign_in_secret(&self) -> Option<String> {
        self.held().sign_in.as_ref().map(SignInEntry::text)
    }

    /// What the saved sign-in may be used for, as Google granted it, also
    /// after Google has refused it. Nothing without one.
    pub fn granted(&self) -> GrantedScopes {
        self.held().sign_in.as_ref().map(|entry| GrantedScopes::of(&entry.scope)).unwrap_or_default()
    }

    /// An access token for the sign-in `secret`; refreshed first when it has
    /// less than a minute left.
    // Only the tests call it: Google Tasks and the calendar both go through `http::call`.
    #[allow(dead_code)]
    pub async fn access_token(&self, secret: &str) -> Result<String, ApiError> {
        self.access(secret).await.map_err(|failure| failure.into_api(Api::Tasks))
    }

    pub(crate) async fn access(&self, secret: &str) -> Result<String, GoogleFailure> {
        // Nothing is built in a test run without a stand-in for Google.
        let token_url = self.urls()?.token.clone();
        let entry = SignInEntry::read(secret).ok_or(GoogleFailure::SignedOut)?;
        if let Some(token) = self.cached(&entry) {
            return Ok(token);
        }
        let _one = self.refreshing.lock().await;
        // Another call may have refreshed while this one waited.
        if let Some(token) = self.cached(&entry) {
            return Ok(token);
        }
        let client = {
            let state = self.held();
            let current = state.sign_in.as_ref().is_some_and(|known| known.refresh_token == entry.refresh_token);
            if current && state.signed_out {
                // Refused once already: no request until the next sign-in.
                return Err(GoogleFailure::SignedOut);
            }
            match &state.client {
                // A sign-in made with another client cannot be refreshed with this one.
                Some(client) if client.id == entry.client_id => client.clone(),
                Some(_) => return Err(GoogleFailure::SignedOut),
                None => return Err(GoogleFailure::Client),
            }
        };
        match oauth::refresh(&*self.transport, &token_url, &client, &entry.refresh_token).await {
            Ok(fresh) => {
                let mut state = self.held();
                if state.sign_in.as_ref().is_some_and(|known| known.refresh_token == entry.refresh_token) {
                    state.access = Some(Access { refresh_token: entry.refresh_token.clone(), token: fresh.token.clone(), until: Instant::now() + fresh.lasts });
                }
                Ok(fresh.token)
            }
            Err(GoogleFailure::SignedOut) => {
                self.refused(&entry);
                Err(GoogleFailure::SignedOut)
            }
            Err(GoogleFailure::Client) => {
                self.held().client_refused = true;
                self.changed();
                Err(GoogleFailure::Client)
            }
            Err(other) => Err(other),
        }
    }

    /// The access token in memory for this sign-in, while it has more than a minute left.
    fn cached(&self, entry: &SignInEntry) -> Option<String> {
        let state = self.held();
        let access = state.access.as_ref().filter(|access| access.refresh_token == entry.refresh_token)?;
        (access.until.saturating_duration_since(Instant::now()) > ACCESS_MARGIN).then(|| access.token.clone())
    }

    /// Google refused this refresh token. Signed out, if it is the sign-in in
    /// use, until the next sign-in; an older one only fails its request.
    fn refused(&self, entry: &SignInEntry) {
        let changed = {
            let mut state = self.held();
            let current = state.sign_in.as_ref().is_some_and(|known| known.refresh_token == entry.refresh_token);
            if current && !state.signed_out {
                state.signed_out = true;
                state.access = None;
            }
            current
        };
        if changed {
            eprintln!("google: Google refused the sign-in; signed out until the next sign-in");
            self.changed();
        }
    }

    /// A 401 came back: drop the access token, so that the next call refreshes.
    pub fn forget_access(&self, secret: &str) {
        let Some(entry) = SignInEntry::read(secret) else {
            return;
        };
        let mut state = self.held();
        if state.access.as_ref().is_some_and(|access| access.refresh_token == entry.refresh_token) {
            state.access = None;
        }
    }

    /// Asks Google to end the sign-in `secret`. A token Google no longer knows counts as done.
    pub async fn revoke(&self, secret: &str) -> Result<(), ApiError> {
        let revoke_url = self.urls().map_err(|failure| failure.into_api(Api::Tasks))?.revoke.clone();
        let Some(entry) = SignInEntry::read(secret) else {
            return Ok(());
        };
        oauth::revoke(&*self.transport, &revoke_url, &entry.refresh_token).await.map_err(|failure| failure.into_api(Api::Tasks))
    }

    /// Removes the sign-in entry and forgets everything in memory about it.
    /// The OAuth client stays: it is the user's app registration, not their account.
    pub fn sign_out_local(&self) -> Result<(), String> {
        // Loaded first, so that the client is still known afterwards.
        drop(self.held());
        self.secrets.delete(sign_in_entry(self.mock)).map_err(|error| sentence(&error))?;
        {
            let mut state = self.held();
            state.sign_in = None;
            state.access = None;
            state.signed_out = false;
        }
        self.changed();
        Ok(())
    }

    /// Puts a new sign-in in place: saved, with its access token in memory.
    /// Returns the sign-in it replaces when that was another one, to revoke.
    pub(crate) fn adopt(&self, entry: SignInEntry, access: Option<(String, Duration)>) -> Result<Option<SignInEntry>, String> {
        // Read before saving: the entries are loaded on first use, and would then hold the new one.
        let previous = self.held().sign_in.clone().filter(|previous| previous.refresh_token != entry.refresh_token);
        self.secrets.save(sign_in_entry(self.mock), USER, &entry.text()).map_err(|error| sentence(&error))?;
        {
            let mut state = self.held();
            state.access = access.map(|(token, lasts)| Access { refresh_token: entry.refresh_token.clone(), token, until: Instant::now() + lasts });
            state.signed_out = false;
            state.client_refused = false;
            state.sign_in = Some(entry);
        }
        self.changed();
        Ok(previous)
    }

    /// Google refused the client while signing in.
    pub(crate) fn client_refused(&self) {
        self.held().client_refused = true;
        self.changed();
    }

    /// A sign-in starts waiting for the browser; one already waiting is cancelled.
    pub(crate) fn begin_sign_in(&self) -> (u64, Arc<Notify>) {
        let begun = {
            let mut state = self.held();
            if let Some(previous) = state.pending.take() {
                previous.cancel.notify_one();
            }
            state.next_sign_in += 1;
            let id = state.next_sign_in;
            let cancel = Arc::new(Notify::new());
            state.pending = Some(Pending { id, cancel: cancel.clone() });
            (id, cancel)
        };
        self.changed();
        begun
    }

    /// Whether sign-in `id` is the one waiting, rather than one another has replaced.
    pub(crate) fn is_waiting(&self, id: u64) -> bool {
        self.held().pending.as_ref().is_some_and(|pending| pending.id == id)
    }

    /// Sign-in `id` has ended.
    pub(crate) fn end_sign_in(&self, id: u64) {
        let ended = {
            let mut state = self.held();
            let ours = state.pending.as_ref().is_some_and(|pending| pending.id == id);
            if ours {
                state.pending = None;
            }
            ours
        };
        if ended {
            self.changed();
        }
    }

    /// Stops the sign-in waiting for the browser, if there is one.
    pub fn cancel_sign_in(&self) {
        if let Some(pending) = &self.held().pending {
            pending.cancel.notify_one();
        }
    }

    pub(crate) fn urls(&self) -> Result<&GoogleUrls, GoogleFailure> {
        self.urls.as_ref().map_err(|reason| if reason == NO_MOCK { GoogleFailure::NoMock } else { GoogleFailure::Network(reason.clone()) })
    }

    pub(crate) fn api_base(&self, api: Api) -> Result<String, GoogleFailure> {
        let urls = self.urls()?;
        Ok(match api {
            Api::Tasks => urls.tasks.clone(),
            Api::Calendar => urls.calendar.clone(),
        })
    }

    pub(crate) fn transport(&self) -> &dyn Transport {
        &*self.transport
    }

    pub(crate) fn pace(&self) -> Pace {
        self.pace
    }
}

/// A sign-in stands: saved, and Google has not refused it.
fn is_signed_in(state: &State) -> bool {
    state.sign_in.is_some() && !state.signed_out
}

/// Checks a client the user pasted. The error is a message for the user.
fn check_client(id: &str, secret: &str) -> Result<(), String> {
    let odd = |text: &str| text.chars().any(|character| character.is_whitespace() || character.is_control());
    if id.is_empty() {
        return Err("Paste the OAuth client ID first.".to_string());
    }
    if odd(id) {
        return Err("An OAuth client ID has no spaces.".to_string());
    }
    let lower = id.to_ascii_lowercase();
    if !lower.ends_with(CLIENT_ID_SUFFIX) || lower.len() == CLIENT_ID_SUFFIX.len() || id.len() > MAX_CLIENT_TEXT {
        return Err(format!("That is not an OAuth client ID: one ends with {CLIENT_ID_SUFFIX}."));
    }
    if secret.is_empty() {
        return Err("Paste the OAuth client secret too.".to_string());
    }
    if odd(secret) {
        return Err("An OAuth client secret has no spaces.".to_string());
    }
    if secret.len() > MAX_CLIENT_TEXT {
        return Err("That is too long for an OAuth client secret.".to_string());
    }
    Ok(())
}

/// The start of a client ID and its ending, such as `12345678…wxyz.apps.googleusercontent.com`.
fn hint(id: &str) -> String {
    let lower = id.to_ascii_lowercase();
    let cut = if lower.ends_with(CLIENT_ID_SUFFIX) { id.len() - CLIENT_ID_SUFFIX.len() } else { id.len() };
    let (name, suffix) = id.split_at(cut);
    let characters: Vec<char> = name.chars().collect();
    if characters.len() <= 12 {
        return id.to_string();
    }
    let start: String = characters[..8].iter().collect();
    let end: String = characters[characters.len() - 4..].iter().collect();
    format!("{start}…{end}{suffix}")
}

/// Capitalises the first letter and ends with a full stop, for messages shown to the user.
pub(crate) fn sentence(text: &str) -> String {
    let mut chars = text.trim().chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out: String = first.to_uppercase().chain(chars).collect();
    if !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}

#[cfg(test)]
pub(crate) mod testing {
    //! A sign-in in memory and a scripted Google, for the tests here and in the sources.

    use super::*;
    use crate::credentials::MemoryStore;
    use crate::google::http::script::{Script, BASE, QUICK};

    pub const CLIENT_ID: &str = "test-client.apps.googleusercontent.com";
    pub const CLIENT_SECRET: &str = "test-secret";

    pub fn entry(refresh_token: &str, scope: &str) -> String {
        SignInEntry { v: 1, refresh_token: refresh_token.into(), client_id: CLIENT_ID.into(), scope: scope.into() }.text()
    }

    /// Both permissions of the calendar and the one of Tasks.
    pub fn every_scope() -> String {
        [TASKS_SCOPE, CALENDAR_LIST_SCOPE, CALENDAR_EVENTS_SCOPE].join(" ")
    }

    /// Those, and the calendar's write permission.
    pub fn write_scope() -> String {
        [TASKS_SCOPE, CALENDAR_LIST_SCOPE, CALENDAR_EVENTS_SCOPE, CALENDAR_WRITE_SCOPE].join(" ")
    }

    /// A store with the test client and, given a refresh token, a sign-in with `scope`.
    pub fn store(sign_in: Option<(&str, &str)>) -> Arc<MemoryStore> {
        let store = Arc::new(MemoryStore::default());
        store.put(client_entry(true), &OAuthClient { id: CLIENT_ID.into(), secret: CLIENT_SECRET.into() }.text());
        if let Some((refresh_token, scope)) = sign_in {
            store.put(sign_in_entry(true), &entry(refresh_token, scope));
        }
        store
    }

    pub fn auth(store: &Arc<MemoryStore>, script: &Arc<Script>) -> Arc<GoogleAuth> {
        Arc::new(GoogleAuth::with_transport(store.clone(), true, Ok(GoogleUrls::stand_in(BASE)), script.clone(), QUICK))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::http::script::{self, Script, BASE};
    use super::http::{call, Method, Reply};
    use super::testing::{self, CLIENT_ID};
    use super::*;
    use crate::credentials::MemoryStore;

    fn run<T>(future: impl std::future::Future<Output = T>) -> T {
        tauri::async_runtime::block_on(future)
    }

    #[test]
    fn the_entries_have_their_own_names_in_each_mode() {
        assert_eq!(client_entry(false), "Tickpane: Google OAuth client");
        assert_eq!(client_entry(true), "Tickpane (mock API): Google OAuth client");
        assert_eq!(sign_in_entry(false), "Tickpane: Google refresh token");
        assert_eq!(sign_in_entry(true), "Tickpane (mock API): Google refresh token");
    }

    #[test]
    fn one_stand_in_takes_every_google_address_and_a_run_without_one_reaches_none() {
        let urls = GoogleUrls::stand_in("http://127.0.0.1:8789/");
        assert_eq!(urls.auth, "http://127.0.0.1:8789/o/oauth2/v2/auth");
        assert_eq!(urls.token, "http://127.0.0.1:8789/token");
        assert_eq!(urls.revoke, "http://127.0.0.1:8789/revoke");
        assert_eq!(urls.tasks, "http://127.0.0.1:8789/tasks/v1/");
        assert_eq!(urls.calendar, "http://127.0.0.1:8789/calendar/v3/");
        let real = GoogleUrls::real();
        assert_eq!(real.auth, "https://accounts.google.com/o/oauth2/v2/auth");
        assert_eq!(real.tasks, "https://tasks.googleapis.com/tasks/v1/");

        let none = MockAddresses::default();
        assert_eq!(GoogleUrls::of(&none).unwrap(), real);
        let only_todoist = MockAddresses { todoist: Some("http://127.0.0.1:8787".into()), ..MockAddresses::default() };
        assert_eq!(GoogleUrls::of(&only_todoist).unwrap_err(), NO_MOCK);
        let google = MockAddresses { google: Some("http://127.0.0.1:8789".into()), ..MockAddresses::default() };
        assert_eq!(GoogleUrls::of(&google).unwrap().token, "http://127.0.0.1:8789/token");
    }

    #[test]
    fn a_test_run_without_a_stand_in_for_google_asks_nothing_of_anyone() {
        let script = Arc::new(Script::new());
        let store = testing::store(Some(("refresh-1", TASKS_SCOPE)));
        let auth = GoogleAuth::with_transport(store.clone(), true, Err(NO_MOCK.to_string()), script.clone(), script::QUICK);
        let secret = auth.sign_in_secret().unwrap();
        assert!(matches!(run(auth.access_token(&secret)), Err(ApiError::Network(reason)) if reason == NO_MOCK));
        assert!(matches!(run(call(&auth, &secret, Api::Tasks, Method::Get, "users/@me/lists", None)), Err(GoogleFailure::NoMock)));
        assert!(matches!(run(auth.revoke(&secret)), Err(ApiError::Network(reason)) if reason == NO_MOCK));
        assert!(script.sent().is_empty());
        // And a source made the ordinary way in a unit test reaches nothing either.
        let plain = GoogleAuth::new(store, true).unwrap();
        assert!(matches!(run(plain.access_token(&secret)), Err(ApiError::Network(reason)) if reason == "unit tests make no requests to Google"));
    }

    #[test]
    fn granted_scopes_decide_and_calendar_needs_both_of_its_permissions() {
        let both = GrantedScopes::of(&testing::every_scope());
        assert_eq!(both, GrantedScopes { tasks: true, calendar: true, calendar_write: false });
        assert_eq!(GrantedScopes::of(TASKS_SCOPE), GrantedScopes { tasks: true, calendar: false, calendar_write: false });
        assert_eq!(GrantedScopes::of(CALENDAR_EVENTS_SCOPE), GrantedScopes::default());
        assert_eq!(
            GrantedScopes::of(&format!("{CALENDAR_LIST_SCOPE}  {CALENDAR_EVENTS_SCOPE}")),
            GrantedScopes { tasks: false, calendar: true, calendar_write: false }
        );
        // Writing events: the write permission with both read permissions, never alone.
        assert_eq!(GrantedScopes::of(&testing::write_scope()), GrantedScopes { tasks: true, calendar: true, calendar_write: true });
        assert_eq!(
            GrantedScopes::of(&format!("{CALENDAR_LIST_SCOPE} {CALENDAR_EVENTS_SCOPE} {CALENDAR_WRITE_SCOPE}")),
            GrantedScopes { tasks: false, calendar: true, calendar_write: true }
        );
        assert_eq!(GrantedScopes::of(CALENDAR_WRITE_SCOPE), GrantedScopes::default());
        assert_eq!(GrantedScopes::of(&format!("{TASKS_SCOPE} {CALENDAR_EVENTS_SCOPE} {CALENDAR_WRITE_SCOPE}")), GrantedScopes { tasks: true, calendar: false, calendar_write: false });
        assert!(!GrantedScopes::of(CALENDAR_WRITE_SCOPE).any());
        // A scope only like ours is not ours.
        assert_eq!(GrantedScopes::of("https://www.googleapis.com/auth/tasks.readonly"), GrantedScopes::default());
        assert!(!GrantedScopes::of(&format!("{CALENDAR_LIST_SCOPE} {CALENDAR_EVENTS_SCOPE} https://www.googleapis.com/auth/calendar.events.owned.readonly")).calendar_write);
        assert!(!GrantedScopes::of_secret("not json").any());
        assert!(GrantedScopes::of_secret(&testing::entry("r", TASKS_SCOPE)).tasks);
    }

    #[test]
    fn the_status_shows_the_client_by_a_hint_and_never_a_secret() {
        let store = testing::store(Some(("refresh-1", TASKS_SCOPE)));
        let auth = testing::auth(&store, &Arc::new(Script::new()));
        let status = auth.status();
        assert!(status.client_saved && status.signed_in && status.tasks_allowed && !status.calendar_allowed && !status.signing_in);
        assert_eq!(status.client_id_hint.as_deref(), Some(CLIENT_ID));
        assert_eq!((status.client_entry, status.token_entry), ("Tickpane (mock API): Google OAuth client", "Tickpane (mock API): Google refresh token"));
        let shown = serde_json::to_string(&status).unwrap();
        assert!(!shown.contains("refresh-1") && !shown.contains(testing::CLIENT_SECRET), "{shown}");
        assert_eq!(
            serde_json::to_value(&status).unwrap(),
            json!({
                "clientSaved": true, "clientIdHint": CLIENT_ID, "signedIn": true, "tasksAllowed": true, "calendarAllowed": false,
                "calendarWriteAllowed": false, "calendarWriteGranted": false, "signingIn": false, "problem": null, "clientEntry": "Tickpane (mock API): Google OAuth client",
                "tokenEntry": "Tickpane (mock API): Google refresh token", "calendars": []
            })
        );
        assert_eq!(hint("123456789012-abcdefghijklmnopqrstuvwxyz012345.apps.googleusercontent.com"), "12345678…2345.apps.googleusercontent.com");
        assert_eq!(format!("{:?}", OAuthClient { id: "x".into(), secret: "hidden".into() }), r#"OAuthClient { id: "x", secret: "***" }"#);
    }

    #[test]
    fn the_client_is_checked_and_cannot_change_while_signed_in() {
        let store = Arc::new(MemoryStore::default());
        let auth = testing::auth(&store, &Arc::new(Script::new()));
        assert!(!auth.status().client_saved);
        for (id, secret, problem) in [
            ("", "s", "Paste the OAuth client ID first."),
            ("12 34.apps.googleusercontent.com", "s", "An OAuth client ID has no spaces."),
            ("1234-abc.example.com", "s", "That is not an OAuth client ID: one ends with .apps.googleusercontent.com."),
            (".apps.googleusercontent.com", "s", "That is not an OAuth client ID: one ends with .apps.googleusercontent.com."),
            ("1234-abc.apps.googleusercontent.com", "", "Paste the OAuth client secret too."),
            ("1234-abc.apps.googleusercontent.com", "GOCSPX abc", "An OAuth client secret has no spaces."),
        ] {
            assert_eq!(auth.save_client(id, secret).unwrap_err(), problem, "{id:?} {secret:?}");
        }
        assert!(store.log().is_empty());
        // Any case, and the spaces around a paste go.
        auth.save_client(" 1234-abc.APPS.googleusercontent.com\n", " GOCSPX-abc ").unwrap();
        assert_eq!(store.secret(client_entry(true)).as_deref(), Some(r#"{"clientId":"1234-abc.APPS.googleusercontent.com","clientSecret":"GOCSPX-abc"}"#));
        assert_eq!(store.user(client_entry(true)).as_deref(), Some("Google"));
        assert!(auth.status().client_saved);

        // Signed in: neither changed nor forgotten.
        auth.adopt(SignInEntry { v: 1, refresh_token: "r".into(), client_id: "1234-abc.APPS.googleusercontent.com".into(), scope: TASKS_SCOPE.into() }, None).unwrap();
        assert_eq!(auth.save_client(CLIENT_ID, "other").unwrap_err(), SIGN_OUT_FIRST);
        assert_eq!(auth.forget_client().unwrap_err(), SIGN_OUT_FIRST);
        auth.sign_out_local().unwrap();
        assert!(store.secret(client_entry(true)).is_some());
        auth.forget_client().unwrap();
        assert!(store.secret(client_entry(true)).is_none() && !auth.status().client_saved);
    }

    #[test]
    fn an_access_token_is_refreshed_once_and_kept_until_a_minute_before_it_ends() {
        let script = Arc::new(Script::new().on(Method::Post, "/token", vec![script::access("access-1"), script::access("access-2")]));
        let store = testing::store(Some(("refresh-1", TASKS_SCOPE)));
        let auth = testing::auth(&store, &script);
        let secret = auth.sign_in_secret().unwrap();
        assert_eq!(run(auth.access_token(&secret)).unwrap(), "access-1");
        assert_eq!(run(auth.access_token(&secret)).unwrap(), "access-1");
        let sent = script.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].path, "/token");
        assert_eq!(sent[0].form("grant_type"), Some("refresh_token"));
        assert_eq!(sent[0].form("refresh_token"), Some("refresh-1"));
        assert_eq!((sent[0].form("client_id"), sent[0].form("client_secret")), (Some(CLIENT_ID), Some(testing::CLIENT_SECRET)));
        assert!(sent[0].bearer.is_none());
        // A 401 elsewhere drops it; the next call refreshes.
        auth.forget_access(&secret);
        assert_eq!(run(auth.access_token(&secret)).unwrap(), "access-2");

        // One that ends within the minute is refreshed before it is used.
        let short = Arc::new(Script::new().on(
            Method::Post,
            "/token",
            vec![script::ok(json!({ "access_token": "brief", "expires_in": 30, "token_type": "Bearer" })), script::access("lasting")],
        ));
        let auth = testing::auth(&store, &short);
        assert_eq!(run(auth.access_token(&secret)).unwrap(), "brief");
        assert_eq!(run(auth.access_token(&secret)).unwrap(), "lasting");
    }

    #[test]
    fn a_refused_refresh_token_signs_google_out_until_the_next_sign_in() {
        let script = Arc::new(Script::new().on(Method::Post, "/token", vec![script::oauth(400, "invalid_grant")]));
        let store = testing::store(Some(("refresh-1", &testing::every_scope())));
        let auth = testing::auth(&store, &script);
        let told = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let counter = told.clone();
        auth.on_change(move || {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        let secret = auth.sign_in_secret().unwrap();
        assert!(matches!(run(auth.access_token(&secret)), Err(ApiError::Unauthorized)));
        let status = auth.status();
        assert!(!status.signed_in && !status.tasks_allowed && !status.calendar_allowed && !status.calendar_write_allowed);
        assert_eq!(status.problem.as_deref(), Some(GOOGLE_SIGNED_OUT));
        assert_eq!(told.load(std::sync::atomic::Ordering::SeqCst), 1);
        // No more requests for it; the entry stays until a sign-in replaces it or the user signs out.
        assert!(matches!(run(auth.access(&secret)), Err(GoogleFailure::SignedOut)));
        assert_eq!(script.sent().len(), 1);
        assert!(store.secret(sign_in_entry(true)).is_some());
        // Signed out by Google, the client may be changed again.
        auth.save_client(CLIENT_ID, "another-secret").unwrap();
        // A new sign-in clears it.
        auth.adopt(SignInEntry { v: 1, refresh_token: "refresh-2".into(), client_id: CLIENT_ID.into(), scope: TASKS_SCOPE.into() }, Some(("fresh".into(), Duration::from_secs(3599)))).unwrap();
        let status = auth.status();
        assert!(status.signed_in && status.problem.is_none());
        assert_eq!(run(auth.access_token(&auth.sign_in_secret().unwrap())).unwrap(), "fresh");
    }

    #[test]
    fn the_write_permission_granted_is_kept_after_google_refuses_the_sign_in_and_goes_with_it() {
        let script = Arc::new(Script::new().on(Method::Post, "/token", vec![script::oauth(400, "invalid_grant")]));
        let store = testing::store(Some(("refresh-1", &testing::write_scope())));
        let auth = testing::auth(&store, &script);
        let status = auth.status();
        assert!(status.calendar_write_allowed && status.calendar_write_granted);
        // Google refuses the sign-in: no longer allowed, but what it was granted is known,
        // so that signing in again asks for the write permission again.
        let secret = auth.sign_in_secret().unwrap();
        assert!(matches!(run(auth.access_token(&secret)), Err(ApiError::Unauthorized)));
        let status = auth.status();
        assert!(!status.signed_in && !status.calendar_write_allowed && status.calendar_write_granted);
        let shown = serde_json::to_value(&status).unwrap();
        assert_eq!((&shown["calendarWriteAllowed"], &shown["calendarWriteGranted"]), (&json!(false), &json!(true)));
        // Signed out on this PC: the entry is gone, and so is what it was granted.
        auth.sign_out_local().unwrap();
        let status = auth.status();
        assert!(!status.calendar_write_allowed && !status.calendar_write_granted);
        // A sign-in without it was not granted it.
        let read_only = testing::auth(&testing::store(Some(("refresh-2", &testing::every_scope()))), &Arc::new(Script::new()));
        assert!(!read_only.status().calendar_write_granted);
    }

    #[test]
    fn a_refused_client_is_a_sentence_for_settings() {
        let script = Arc::new(Script::new().on(Method::Post, "/token", vec![script::oauth(401, "invalid_client")]));
        let store = testing::store(Some(("refresh-1", TASKS_SCOPE)));
        let auth = testing::auth(&store, &script);
        let secret = auth.sign_in_secret().unwrap();
        assert!(matches!(run(auth.access_token(&secret)), Err(ApiError::Setup(message)) if message == CLIENT_REFUSED));
        assert_eq!(auth.status().problem.as_deref(), Some(CLIENT_REFUSED));
        // The sign-in itself stands.
        assert!(auth.status().signed_in);
        let unauthorized = Arc::new(Script::new().on(Method::Post, "/token", vec![script::oauth(400, "unauthorized_client")]));
        let auth = testing::auth(&store, &unauthorized);
        assert!(matches!(run(auth.access(&secret)), Err(GoogleFailure::Client)));
    }

    #[test]
    fn an_api_call_refreshes_once_on_a_401_and_waits_out_rate_limits() {
        let limited = |reason: &str| script::error(403, reason, "Rate Limit Exceeded");
        let script = Arc::new(
            Script::new()
                .on(Method::Post, "/token", vec![script::access("access-1"), script::access("access-2")])
                .on(
                    Method::Get,
                    "/tasks/v1/users/@me/lists",
                    vec![
                        script::error(401, "authError", "Invalid Credentials"),
                        limited("userRateLimitExceeded"),
                        Reply { retry_after: Some("0".into()), ..script::error(429, "rateLimitExceeded", "Too many") },
                        script::ok(json!({ "items": [] })),
                    ],
                ),
        );
        let store = testing::store(Some(("refresh-1", TASKS_SCOPE)));
        let auth = testing::auth(&store, &script);
        let secret = auth.sign_in_secret().unwrap();
        let answer = run(call(&auth, &secret, Api::Tasks, Method::Get, "users/@me/lists?maxResults=100", None)).unwrap();
        assert_eq!(answer.body, json!({ "items": [] }));
        let sent = script.sent();
        let bearers: Vec<Option<&str>> = sent.iter().map(|each| each.bearer.as_deref()).collect();
        assert_eq!(bearers, [None, Some("access-1"), None, Some("access-2"), Some("access-2"), Some("access-2")]);
        assert_eq!(sent[1].path, "/tasks/v1/users/@me/lists?maxResults=100");
        assert!(sent.iter().all(|each| each.path.starts_with('/') && !each.path.contains(BASE)));

        // A second 401 after the fresh token is Unauthorized; four limits in a row give up.
        let script = Arc::new(
            Script::new()
                .on(Method::Post, "/token", vec![script::access("a")])
                .on(Method::Get, "/tasks/v1/lists/x/tasks", vec![script::error(401, "authError", "Invalid Credentials")])
                .on(Method::Get, "/tasks/v1/lists/y/tasks", vec![limited("rateLimitExceeded")]),
        );
        let auth = testing::auth(&store, &script);
        let answer = run(call(&auth, &secret, Api::Tasks, Method::Get, "lists/x/tasks", None));
        assert!(matches!(answer.map_err(|failure| failure.into_api(Api::Tasks)), Err(ApiError::Unauthorized)));
        let answer = run(call(&auth, &secret, Api::Tasks, Method::Get, "lists/y/tasks", None));
        assert_eq!(answer.unwrap_err(), GoogleFailure::RateLimited { seconds: 4 });
        let tries = script.sent().iter().filter(|each| each.path == "/tasks/v1/lists/y/tasks").count();
        assert_eq!(tries, 4);
    }

    #[test]
    fn revoking_takes_the_refresh_token_and_an_unknown_one_counts_as_done() {
        let script = Arc::new(Script::new().on(Method::Post, "/revoke", vec![script::ok(json!({})), script::oauth(400, "invalid_token"), script::oauth(503, "x")]));
        let store = testing::store(Some(("refresh-1", TASKS_SCOPE)));
        let auth = testing::auth(&store, &script);
        let secret = auth.sign_in_secret().unwrap();
        run(auth.revoke(&secret)).unwrap();
        run(auth.revoke(&secret)).unwrap();
        assert!(matches!(run(auth.revoke(&secret)), Err(ApiError::Server(_))));
        let sent = script.sent();
        assert_eq!(sent[0].form("token"), Some("refresh-1"));
        assert!(sent[0].bearer.is_none() && !sent[0].path.contains("refresh-1"));
        // Signing out on this PC takes the sign-in only.
        auth.sign_out_local().unwrap();
        assert!(store.secret(sign_in_entry(true)).is_none());
        assert!(store.secret(client_entry(true)).is_some());
        assert!(!auth.status().signed_in && auth.sign_in_secret().is_none());
    }

    #[test]
    fn a_new_sign_in_replaces_the_old_one_and_names_it_for_revoking() {
        let store = testing::store(Some(("refresh-1", TASKS_SCOPE)));
        let auth = testing::auth(&store, &Arc::new(Script::new()));
        let next = SignInEntry { v: 1, refresh_token: "refresh-2".into(), client_id: CLIENT_ID.into(), scope: testing::every_scope() };
        let previous = auth.adopt(next.clone(), None).unwrap().unwrap();
        assert_eq!(previous.refresh_token, "refresh-1");
        assert_eq!(store.secret(sign_in_entry(true)), Some(next.text()));
        assert!(auth.adopt(next, None).unwrap().is_none());
        assert_eq!(
            store.secret(sign_in_entry(true)).unwrap(),
            format!(r#"{{"v":1,"refreshToken":"refresh-2","clientId":"{CLIENT_ID}","scope":"{}"}}"#, testing::every_scope())
        );
        assert!(auth.granted().calendar && !auth.granted().calendar_write);
        // Signed in again with the write permission: the status says so.
        auth.adopt(SignInEntry { v: 1, refresh_token: "refresh-3".into(), client_id: CLIENT_ID.into(), scope: testing::write_scope() }, None).unwrap();
        assert!(auth.granted().calendar_write && auth.status().calendar_write_allowed);
        assert_eq!(serde_json::to_value(auth.status()).unwrap()["calendarWriteAllowed"], true);
    }
}
