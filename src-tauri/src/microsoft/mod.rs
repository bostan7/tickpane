//! Microsoft: one sign-in (the identity platform's authorization code flow
//! for native apps, with PKCE) for Microsoft To Do, which is a task source,
//! and Outlook Calendar, whose events the widget shows beside the tasks.
//!
//! The app registration is the user's own (a public client: an Application
//! (client) ID and a directory, no secret), pasted once in Settings and kept
//! in Credential Manager; the sign-in (the refresh token, with the
//! registration it belongs to, the permissions Microsoft granted and whether
//! the account is a personal or a work one) is a second entry there, and it
//! is Microsoft To Do's secret in the engine. Microsoft hands out a new
//! refresh token with every refresh: it replaces the old one at once, in
//! memory and in the entry. Access tokens live in memory only. No token,
//! code, verifier or id_token is ever logged, shown, put into an error text
//! or a file.

pub mod calendar;
pub mod http;
#[cfg(test)]
mod mock;
pub mod oauth;
pub mod todo;

use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

use self::http::{Http, MicrosoftFailure, Pace, Transport};
pub use self::http::{Api, MICROSOFT_CLIENT_REFUSED, MICROSOFT_PUBLIC_CLIENT, NO_MOCK};
use crate::credentials::SecretStore;
use crate::diagnostics;
use crate::source::model::ApiError;
use crate::source::{mock_addresses, MockAddresses, SourceKind};

/// What every Graph permission's full name starts with.
pub const GRAPH_RESOURCE: &str = "https://graph.microsoft.com/";
/// Microsoft To Do, read and write.
pub const TASKS_SCOPE: &str = "https://graph.microsoft.com/Tasks.ReadWrite";
/// Outlook Calendar, read only.
pub const CALENDAR_SCOPE: &str = "https://graph.microsoft.com/Calendars.Read";
/// A lasting sign-in: a refresh token.
pub const OFFLINE_ACCESS: &str = "offline_access";
/// An id_token, read for its `tid` only (a personal or a work account).
pub const OPENID: &str = "openid";
/// The directory of every personal Microsoft account (the id_token's `tid`).
pub const PERSONAL_TENANT: &str = "9188040d-6c67-4c5b-b112-36a304b66dad";
/// The directory used when none is saved.
pub const DEFAULT_TENANT: &str = "common";

/// Microsoft refused the refresh token: what Settings says until the next sign-in.
pub const MICROSOFT_SIGNED_OUT: &str = "Microsoft signed Tickpane out. Sign in with Microsoft again (Settings → Microsoft).";
/// The app registration cannot be changed or forgotten while a sign-in made with it stands.
pub const SIGN_OUT_FIRST: &str = "Sign out of Microsoft first.";
/// What signing out says, every time: Microsoft has no way for an app to end its own sign-in.
pub const MICROSOFT_ACCESS_NOTE: &str = "Signed out on this PC. Microsoft keeps Tickpane's permission until you remove it: account.live.com/consent/Manage for a personal account, myapps.microsoft.com for a work or school account.";
pub const CLIENT_ID_FIRST: &str = "Paste the Application (client) ID first.";
pub const NOT_A_CLIENT_ID: &str = "That is not an Application (client) ID: it looks like 00000000-0000-0000-0000-000000000000.";
pub const NOT_A_TENANT: &str = "That is not a directory Tickpane knows: leave it empty, or use common, consumers, organizations, a directory ID or a domain.";
/// The user name both entries are saved with.
const USER: &str = "Microsoft";
/// An access token with less than this left is refreshed before it is used.
const ACCESS_MARGIN: Duration = Duration::from_secs(60);
/// The longest domain name taken as a directory.
const MAX_DOMAIN: usize = 253;

pub(crate) use crate::google::sentence;

/// The Credential Manager entry of the app registration. A test run against
/// stand-ins has its own and never touches the real one.
pub fn client_entry(mock: bool) -> &'static str {
    crate::identity::credential(mock, "Microsoft app registration")
}

/// The Credential Manager entry of the sign-in, which is Microsoft To Do's secret.
pub fn sign_in_entry(mock: bool) -> &'static str {
    SourceKind::MicrosoftTodo.credential_target(mock)
}

/// Where Microsoft's endpoints are: Microsoft's own, or one stand-in for all
/// of them in a test run (`tools/mock-microsoft.mjs`). The directory goes
/// into the sign-in addresses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MicrosoftUrls {
    /// The identity platform, without the directory or a slash at the end.
    pub login: String,
    /// Graph's base, ending in `/v1.0/`.
    pub graph: String,
}

impl MicrosoftUrls {
    pub fn real() -> MicrosoftUrls {
        MicrosoftUrls { login: "https://login.microsoftonline.com".to_string(), graph: "https://graph.microsoft.com/v1.0/".to_string() }
    }

    /// Every endpoint on one stand-in, at the paths of `tools/mock-microsoft.mjs`.
    pub fn stand_in(base: &str) -> MicrosoftUrls {
        let base = base.trim().trim_end_matches('/');
        MicrosoftUrls { login: base.to_string(), graph: format!("{base}/v1.0/") }
    }

    /// This run's: Microsoft's outside a test run; in one, the stand-in, or,
    /// with none, nowhere at all: the error is the reason.
    pub fn of(addresses: &MockAddresses) -> Result<MicrosoftUrls, String> {
        if !addresses.any() {
            return Ok(MicrosoftUrls::real());
        }
        addresses.microsoft.as_deref().map(MicrosoftUrls::stand_in).ok_or_else(|| NO_MOCK.to_string())
    }

    /// The consent page of a directory (checked by `check_tenant`).
    pub fn authorize(&self, tenant: &str) -> String {
        format!("{}/{}/oauth2/v2.0/authorize", self.login, http::segment(tenant))
    }

    /// The token endpoint of a directory.
    pub fn token(&self, tenant: &str) -> String {
        format!("{}/{}/oauth2/v2.0/token", self.login, http::segment(tenant))
    }
}

/// What the sign-in may be used for, as Microsoft granted it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GrantedScopes {
    /// Tasks.ReadWrite.
    pub tasks: bool,
    /// Calendars.Read or Calendars.ReadWrite.
    pub calendar: bool,
}

impl GrantedScopes {
    /// From Microsoft's space-separated `scope`: a permission counts with or
    /// without the `https://graph.microsoft.com/` in front, in any case.
    pub fn of(scope: &str) -> GrantedScopes {
        let names: Vec<String> = scope
            .split_whitespace()
            .map(|each| {
                let lower = each.to_ascii_lowercase();
                lower.strip_prefix(&GRAPH_RESOURCE.to_ascii_lowercase()).map(str::to_string).unwrap_or(lower)
            })
            .collect();
        let has = |wanted: &str| names.iter().any(|name| name == wanted);
        GrantedScopes { tasks: has("tasks.readwrite"), calendar: has("calendars.read") || has("calendars.readwrite") }
    }

    /// Of a sign-in entry's text; nothing for one that cannot be read.
    pub fn of_secret(secret: &str) -> GrantedScopes {
        SignInEntry::read(secret).map(|entry| GrantedScopes::of(&entry.scope)).unwrap_or_default()
    }

    pub fn any(self) -> bool {
        self.tasks || self.calendar
    }

    /// The permissions to ask for: `offline_access openid`, then To Do's and
    /// the calendar's as ticked.
    pub fn asked_scopes(self) -> Vec<&'static str> {
        let mut scopes = vec![OFFLINE_ACCESS, OPENID];
        if self.tasks {
            scopes.push(TASKS_SCOPE);
        }
        if self.calendar {
            scopes.push(CALENDAR_SCOPE);
        }
        scopes
    }

    /// What a refresh asks for: the Graph permissions granted, and `offline_access`.
    pub fn refresh_scope(self) -> String {
        let mut scopes = Vec::new();
        if self.tasks {
            scopes.push(TASKS_SCOPE);
        }
        if self.calendar {
            scopes.push(CALENDAR_SCOPE);
        }
        scopes.push(OFFLINE_ACCESS);
        scopes.join(" ")
    }
}

/// Whose account it is, by the id_token's `tid`: it decides which web
/// addresses Outlook and To Do open on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Account {
    Personal,
    Work,
}

impl Account {
    /// From the id_token's `tid`: the personal accounts' directory, or another one.
    pub fn of_tenant(tid: &str) -> Option<Account> {
        let tid = tid.trim();
        if tid.is_empty() {
            None
        } else if tid.eq_ignore_ascii_case(PERSONAL_TENANT) {
            Some(Account::Personal)
        } else {
            Some(Account::Work)
        }
    }

    pub fn word(account: Option<Account>) -> &'static str {
        match account {
            Some(Account::Personal) => "personal",
            Some(Account::Work) => "work",
            None => "unknown",
        }
    }
}

/// The sign-in entry's secret, as JSON. Deliberately without `Debug`.
/// `id` names the sign-in: the engine's copy may hold an older refresh token
/// than the one in use, which `MicrosoftAuth` keeps.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SignInEntry {
    pub v: u32,
    pub id: String,
    pub refresh_token: String,
    pub client_id: String,
    pub tenant: String,
    /// The permissions Microsoft granted, space-separated.
    pub scope: String,
    #[serde(default)]
    pub account: Option<Account>,
}

impl SignInEntry {
    pub fn read(text: &str) -> Option<SignInEntry> {
        serde_json::from_str::<SignInEntry>(text).ok().filter(|entry| entry.v == 1 && !entry.id.is_empty() && !entry.refresh_token.is_empty())
    }

    pub fn text(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// The user's app registration: no secret in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppRegistration {
    pub client_id: String,
    /// `common`, `consumers`, `organizations`, a directory ID or a domain.
    pub tenant: String,
}

impl AppRegistration {
    fn read(text: &str) -> Option<AppRegistration> {
        let entry: AppRegistration = serde_json::from_str(text).ok()?;
        let tenant = check_tenant(&entry.tenant).ok()?;
        is_guid(&entry.client_id).then_some(AppRegistration { tenant, ..entry })
    }

    fn text(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// Which way Microsoft refused the app registration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClientRefusal {
    Client,
    PublicClient,
}

impl ClientRefusal {
    fn sentence(self) -> &'static str {
        match self {
            ClientRefusal::Client => MICROSOFT_CLIENT_REFUSED,
            ClientRefusal::PublicClient => MICROSOFT_PUBLIC_CLIENT,
        }
    }
}

/// The Microsoft sign-in as the pages see it. Mirrored by `MicrosoftStatus`
/// in src/lib/backend.ts. Never holds a token.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MicrosoftStatus {
    /// An app registration is saved.
    pub client_saved: bool,
    /// The start and end of the Application (client) ID, for the user to recognise it.
    pub client_id_hint: Option<String>,
    /// The directory saved with it; `common` when none is.
    pub tenant: String,
    pub signed_in: bool,
    pub tasks_allowed: bool,
    pub calendar_allowed: bool,
    pub account: Option<Account>,
    /// A sign-in is waiting for the browser.
    pub signing_in: bool,
    /// Why Microsoft cannot be used now, as a sentence; `None` when nothing.
    pub problem: Option<String>,
    /// The Credential Manager entry names, for Settings to show.
    pub client_entry: &'static str,
    pub token_entry: &'static str,
    /// The Outlook calendars chosen for the widget, by id: from the settings, filled in by `app::ui_state`.
    pub calendars: Vec<String>,
}

/// The sign-in, shared by Microsoft To Do and Outlook Calendar.
pub struct MicrosoftAuth {
    secrets: Arc<dyn SecretStore>,
    /// A test run against stand-ins: their entries are used.
    mock: bool,
    /// Where requests go; an error is the reason none may be made at all.
    urls: Result<MicrosoftUrls, String>,
    transport: Arc<dyn Transport>,
    pace: Pace,
    state: Mutex<State>,
    /// One refresh at a time, for To Do and Outlook together: a refresh
    /// rotates the refresh token.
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
    client: Option<AppRegistration>,
    /// The sign-in, with the refresh token in use now.
    sign_in: Option<SignInEntry>,
    access: Option<Access>,
    /// The refresh token in use is not in Credential Manager yet: saving the
    /// rotated one failed, and is tried again at the next refresh.
    unsaved: bool,
    /// Microsoft refused the refresh token of `sign_in`.
    signed_out: bool,
    /// Microsoft refused the app registration.
    client_refused: Option<ClientRefusal>,
    pending: Option<Pending>,
    next_sign_in: u64,
}

/// An access token, for the sign-in it was got for.
struct Access {
    sign_in: String,
    token: String,
    until: Instant,
}

/// A sign-in waiting for the browser.
struct Pending {
    id: u64,
    cancel: Arc<Notify>,
}

impl MicrosoftAuth {
    /// The sign-in kept in `secrets`, used against Microsoft or, in a test
    /// run, its stand-in. The unit tests never reach Microsoft: they give a
    /// stand-in of their own (`with_transport`).
    pub fn new(secrets: Arc<dyn SecretStore>, mock: bool) -> Result<MicrosoftAuth, String> {
        let urls = if cfg!(test) { Err("unit tests make no requests to Microsoft".to_string()) } else { MicrosoftUrls::of(mock_addresses()) };
        Ok(MicrosoftAuth::with_transport(secrets, mock, urls, Arc::new(Http::new()?), Pace::MICROSOFT))
    }

    /// For tests: a transport instead of the network.
    pub fn with_transport(secrets: Arc<dyn SecretStore>, mock: bool, urls: Result<MicrosoftUrls, String>, transport: Arc<dyn Transport>, pace: Pace) -> MicrosoftAuth {
        MicrosoftAuth {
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
    /// sign-in, a sign-out, Microsoft refusing the sign-in). Set once; it is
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
                Ok(text) => state.client = text.as_deref().and_then(AppRegistration::read),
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
    pub fn status(&self) -> MicrosoftStatus {
        let state = self.held();
        let signed_in = is_signed_in(&state);
        let current = state.sign_in.as_ref().filter(|_| signed_in);
        let granted = current.map(|entry| GrantedScopes::of(&entry.scope)).unwrap_or_default();
        let problem = if state.signed_out {
            Some(MICROSOFT_SIGNED_OUT.to_string())
        } else if let Some(refusal) = state.client_refused {
            Some(refusal.sentence().to_string())
        } else {
            state.load_problem.clone()
        };
        MicrosoftStatus {
            client_saved: state.client.is_some(),
            client_id_hint: state.client.as_ref().map(|client| hint(&client.client_id)),
            tenant: state.client.as_ref().map_or_else(|| DEFAULT_TENANT.to_string(), |client| client.tenant.clone()),
            signed_in,
            tasks_allowed: granted.tasks,
            calendar_allowed: granted.calendar,
            account: current.and_then(|entry| entry.account),
            signing_in: state.pending.is_some(),
            problem,
            client_entry: client_entry(self.mock),
            token_entry: sign_in_entry(self.mock),
            calendars: Vec::new(),
        }
    }

    /// The app registration to sign in with. Every lookup of it goes
    /// through here: today it is the one saved in Credential Manager (room
    /// for one built in later).
    pub fn client(&self) -> Option<AppRegistration> {
        self.held().client.clone()
    }

    /// Checks and saves the user's app registration. Refused while signed in.
    /// An empty directory is `common`. The error is a sentence.
    pub fn save_client(&self, client_id: &str, tenant: &str) -> Result<(), String> {
        let client_id = client_id.trim();
        if client_id.is_empty() {
            return Err(CLIENT_ID_FIRST.to_string());
        }
        if !is_guid(client_id) {
            return Err(NOT_A_CLIENT_ID.to_string());
        }
        let tenant = check_tenant(tenant)?;
        if is_signed_in(&self.held()) {
            return Err(SIGN_OUT_FIRST.to_string());
        }
        let client = AppRegistration { client_id: client_id.to_string(), tenant };
        self.secrets.save(client_entry(self.mock), USER, &client.text()).map_err(|error| sentence(&error))?;
        {
            let mut state = self.held();
            state.client = Some(client);
            state.client_refused = None;
        }
        self.changed();
        Ok(())
    }

    /// Removes the saved app registration. Refused while signed in.
    pub fn forget_client(&self) -> Result<(), String> {
        if is_signed_in(&self.held()) {
            return Err(SIGN_OUT_FIRST.to_string());
        }
        self.secrets.delete(client_entry(self.mock)).map_err(|error| sentence(&error))?;
        {
            let mut state = self.held();
            state.client = None;
            state.client_refused = None;
        }
        self.changed();
        Ok(())
    }

    /// The sign-in entry's text (Microsoft To Do's secret) while there is
    /// one, even when Microsoft has refused it (`status().problem` then says so).
    /// The Outlook engine reads the sign-in with it.
    pub fn sign_in_secret(&self) -> Option<String> {
        self.held().sign_in.as_ref().map(SignInEntry::text)
    }

    /// What the saved sign-in may be used for, as Microsoft granted it, also
    /// after Microsoft has refused it. Nothing without one. The Outlook
    /// engine asks it whether Outlook Calendar was allowed.
    pub fn granted(&self) -> GrantedScopes {
        self.held().sign_in.as_ref().map(|entry| GrantedScopes::of(&entry.scope)).unwrap_or_default()
    }

    /// Whose account the saved sign-in is; `None` without one or when the id_token did not say.
    pub fn account(&self) -> Option<Account> {
        self.held().sign_in.as_ref().and_then(|entry| entry.account)
    }

    /// An access token for the sign-in `secret` (by its id), refreshed first
    /// when it has less than a minute left; the error as the core knows it.
    // Only the tests call it: To Do and Outlook both go through `http::call`.
    #[allow(dead_code)]
    pub async fn access_token(&self, secret: &str, api: Api) -> Result<String, ApiError> {
        self.access(secret).await.map_err(|failure| failure.into_api(api))
    }

    /// An access token for the sign-in `secret`. The sign-in is known by its
    /// id; the refresh token used is the one in use now, which may be newer
    /// than the one in `secret`. Each refresh's new refresh token replaces
    /// the old one in memory and in Credential Manager.
    pub async fn access(&self, secret: &str) -> Result<String, MicrosoftFailure> {
        // Nothing is built in a test run without a stand-in for Microsoft.
        let urls = self.urls()?.clone();
        let entry = SignInEntry::read(secret).ok_or(MicrosoftFailure::SignedOut)?;
        if let Some(token) = self.cached(&entry.id) {
            return Ok(token);
        }
        let _one = self.refreshing.lock().await;
        // Another call may have refreshed while this one waited.
        if let Some(token) = self.cached(&entry.id) {
            return Ok(token);
        }
        let current = {
            let state = self.held();
            // A sign-in that is no longer the saved one (signed out, or replaced) is not refreshed.
            let Some(current) = state.sign_in.clone().filter(|known| known.id == entry.id) else {
                return Err(MicrosoftFailure::SignedOut);
            };
            if state.signed_out {
                // Refused once already: no request until the next sign-in.
                return Err(MicrosoftFailure::SignedOut);
            }
            match &state.client {
                Some(client) if client.client_id.eq_ignore_ascii_case(&current.client_id) => {}
                // A sign-in made with another app registration cannot be refreshed with this one.
                Some(_) => return Err(MicrosoftFailure::SignedOut),
                None => return Err(MicrosoftFailure::Client),
            }
            current
        };
        let scope = GrantedScopes::of(&current.scope).refresh_scope();
        let token_url = urls.token(&current.tenant);
        match oauth::refresh(&*self.transport, &token_url, &current.client_id, &current.refresh_token, &scope).await {
            Ok(fresh) => self.renewed(&current.id, fresh),
            Err(MicrosoftFailure::SignedOut) => {
                self.refused(&current.id);
                Err(MicrosoftFailure::SignedOut)
            }
            Err(MicrosoftFailure::Client) => {
                self.client_refused(ClientRefusal::Client);
                Err(MicrosoftFailure::Client)
            }
            Err(MicrosoftFailure::PublicClient) => {
                self.client_refused(ClientRefusal::PublicClient);
                Err(MicrosoftFailure::PublicClient)
            }
            Err(other) => Err(other),
        }
    }

    /// A refresh went through: the access token is kept, a new refresh token
    /// replaces the old one, and the sign-in is saved when it changed or an
    /// earlier save failed. A failed save leaves the old refresh token in
    /// Credential Manager, which Microsoft does not revoke by use: it is
    /// tried again at the next refresh.
    fn renewed(&self, id: &str, fresh: oauth::Fresh) -> Result<String, MicrosoftFailure> {
        let mut state = self.held();
        let Some(known) = state.sign_in.as_mut().filter(|known| known.id == id) else {
            // Signed out while the refresh was on its way.
            return Err(MicrosoftFailure::SignedOut);
        };
        if let Some(rotated) = fresh.refresh_token.filter(|token| !token.is_empty() && *token != known.refresh_token) {
            known.refresh_token = rotated;
            state.unsaved = true;
        }
        state.access = Some(Access { sign_in: id.to_string(), token: fresh.token.clone(), until: Instant::now() + fresh.lasts });
        if state.unsaved {
            let text = state.sign_in.as_ref().map(SignInEntry::text).unwrap_or_default();
            // Under the lock, so that a sign-out cannot come between and have the entry saved back after it.
            match self.secrets.save(sign_in_entry(self.mock), USER, &text) {
                Ok(()) => state.unsaved = false,
                Err(_) => diagnostics::warn("microsoft", "the renewed sign-in could not be saved; the previous one stays valid"),
            }
        }
        Ok(fresh.token)
    }

    /// The access token in memory for this sign-in, while it has more than a minute left.
    fn cached(&self, id: &str) -> Option<String> {
        let state = self.held();
        let access = state.access.as_ref().filter(|access| access.sign_in == id)?;
        (access.until.saturating_duration_since(Instant::now()) > ACCESS_MARGIN).then(|| access.token.clone())
    }

    /// Microsoft refused the refresh token of sign-in `id`: signed out until
    /// the next sign-in, if it is the one in use.
    fn refused(&self, id: &str) {
        let changed = {
            let mut state = self.held();
            let current = state.sign_in.as_ref().is_some_and(|known| known.id == id);
            if current && !state.signed_out {
                state.signed_out = true;
                state.access = None;
            }
            current
        };
        if changed {
            diagnostics::warn("microsoft", "signed out by Microsoft; signed out until the next sign-in");
            self.changed();
        }
    }

    /// A 401 came back: drop the access token, so that the next call refreshes.
    pub fn forget_access(&self, secret: &str) {
        let Some(entry) = SignInEntry::read(secret) else {
            return;
        };
        let mut state = self.held();
        if state.access.as_ref().is_some_and(|access| access.sign_in == entry.id) {
            state.access = None;
        }
    }

    /// Removes the sign-in entry and forgets everything in memory about it.
    /// The app registration stays: it is the user's, not their account.
    /// Microsoft has no way for an app to end its own sign-in.
    pub fn sign_out_local(&self) -> Result<(), String> {
        {
            // Held across the delete, so that a refresh on its way cannot save the sign-in back.
            let mut state = self.held();
            self.secrets.delete(sign_in_entry(self.mock)).map_err(|error| sentence(&error))?;
            state.sign_in = None;
            state.access = None;
            state.signed_out = false;
            state.unsaved = false;
        }
        self.changed();
        Ok(())
    }

    /// Puts a new sign-in in place: saved, with its access token in memory.
    /// It replaces the old one, which there is no way to end at Microsoft.
    pub(crate) fn adopt(&self, entry: SignInEntry, access: Option<(String, Duration)>) -> Result<(), String> {
        {
            let mut state = self.held();
            self.secrets.save(sign_in_entry(self.mock), USER, &entry.text()).map_err(|error| sentence(&error))?;
            state.access = access.map(|(token, lasts)| Access { sign_in: entry.id.clone(), token, until: Instant::now() + lasts });
            state.signed_out = false;
            state.client_refused = None;
            state.unsaved = false;
            state.sign_in = Some(entry);
        }
        self.changed();
        Ok(())
    }

    /// Microsoft refused the app registration.
    fn client_refused(&self, refusal: ClientRefusal) {
        self.held().client_refused = Some(refusal);
        self.changed();
    }

    /// Microsoft refused the app registration when a new sign-in's code was
    /// exchanged. While an earlier sign-in stands (saved, and not refused),
    /// that is the new sign-in's outcome only: the earlier one is not said to
    /// be refused until a refresh of it is. Without one, it is the lasting
    /// problem, as a refused refresh makes it.
    fn client_refused_at_sign_in(&self, refusal: ClientRefusal) {
        let earlier_stands = is_signed_in(&self.held());
        if !earlier_stands {
            self.client_refused(refusal);
        }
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

    pub fn urls(&self) -> Result<&MicrosoftUrls, MicrosoftFailure> {
        self.urls.as_ref().map_err(|reason| if reason == NO_MOCK { MicrosoftFailure::NoMock } else { MicrosoftFailure::Network(reason.clone()) })
    }

    /// Graph's base for this run, ending in `/v1.0/`.
    pub fn graph_base(&self) -> Result<String, MicrosoftFailure> {
        Ok(self.urls()?.graph.clone())
    }

    pub fn transport(&self) -> &dyn Transport {
        &*self.transport
    }

    pub fn pace(&self) -> Pace {
        self.pace
    }
}

/// A sign-in stands: saved, and Microsoft has not refused it.
fn is_signed_in(state: &State) -> bool {
    state.sign_in.is_some() && !state.signed_out
}

/// A GUID as Microsoft writes one: 8-4-4-4-12 hexadecimal digits, any case.
pub fn is_guid(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => *byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

/// A directory the user pasted, as it is kept: empty is `common`; else
/// `common`, `consumers`, `organizations`, a directory ID or a domain name,
/// in small letters. The error is a sentence.
pub fn check_tenant(tenant: &str) -> Result<String, String> {
    let tenant = tenant.trim().to_ascii_lowercase();
    if tenant.is_empty() {
        return Ok(DEFAULT_TENANT.to_string());
    }
    let word = matches!(tenant.as_str(), "common" | "consumers" | "organizations");
    let domain = (1..=MAX_DOMAIN).contains(&tenant.len())
        && tenant.contains('.')
        && tenant.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'.' || byte == b'-')
        // A name, not a path: no empty label, nothing at either end.
        && !tenant.contains("..")
        && !tenant.starts_with(['.', '-'])
        && !tenant.ends_with(['.', '-']);
    if word || is_guid(&tenant) || domain {
        Ok(tenant)
    } else {
        Err(NOT_A_TENANT.to_string())
    }
}

/// The start of an Application (client) ID and its end, such as `11111111…5555`.
fn hint(id: &str) -> String {
    let characters: Vec<char> = id.chars().collect();
    if characters.len() <= 12 {
        return id.to_string();
    }
    let start: String = characters[..8].iter().collect();
    let end: String = characters[characters.len() - 4..].iter().collect();
    format!("{start}…{end}")
}

#[cfg(test)]
pub(crate) mod testing {
    //! A sign-in in memory and a scripted Microsoft, for the tests here, in
    //! the To Do source and in the Outlook engine.

    use super::*;
    use crate::credentials::MemoryStore;
    use crate::microsoft::http::script::{Script, BASE, QUICK};

    /// The mock's app registration.
    pub const CLIENT_ID: &str = "11111111-2222-4333-8444-555555555555";
    /// The id of the sign-in `store` saves.
    pub const SIGN_IN_ID: &str = "sign-in-1";

    pub fn entry(refresh_token: &str, scope: &str) -> String {
        sign_in(SIGN_IN_ID, refresh_token, scope, Some(Account::Personal)).text()
    }

    pub(crate) fn sign_in(id: &str, refresh_token: &str, scope: &str, account: Option<Account>) -> SignInEntry {
        SignInEntry {
            v: 1,
            id: id.into(),
            refresh_token: refresh_token.into(),
            client_id: CLIENT_ID.into(),
            tenant: DEFAULT_TENANT.into(),
            scope: scope.into(),
            account,
        }
    }

    /// To Do's and the calendar's permissions, as Microsoft writes them.
    pub fn every_scope() -> String {
        [TASKS_SCOPE, CALENDAR_SCOPE, OPENID].join(" ")
    }

    /// A store with the test app registration and, given a refresh token, a sign-in with `scope`.
    pub fn store(sign_in: Option<(&str, &str)>) -> Arc<MemoryStore> {
        let store = Arc::new(MemoryStore::default());
        store.put(client_entry(true), &AppRegistration { client_id: CLIENT_ID.into(), tenant: DEFAULT_TENANT.into() }.text());
        if let Some((refresh_token, scope)) = sign_in {
            store.put(sign_in_entry(true), &entry(refresh_token, scope));
        }
        store
    }

    pub fn auth(store: &Arc<MemoryStore>, script: &Arc<Script>) -> Arc<MicrosoftAuth> {
        Arc::new(MicrosoftAuth::with_transport(store.clone(), true, Ok(MicrosoftUrls::stand_in(BASE)), script.clone(), QUICK))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::http::script::{self, Script, BASE};
    use super::http::{call, call_url, Method, Reply};
    use super::testing::{self, CLIENT_ID, SIGN_IN_ID};
    use super::*;
    use crate::credentials::MemoryStore;

    fn run<T>(future: impl std::future::Future<Output = T>) -> T {
        tauri::async_runtime::block_on(future)
    }

    const TOKEN: &str = "/common/oauth2/v2.0/token";

    #[test]
    fn the_entries_have_their_own_names_in_each_mode() {
        assert_eq!(client_entry(false), "Tickpane: Microsoft app registration");
        assert_eq!(client_entry(true), "Tickpane (mock API): Microsoft app registration");
        assert_eq!(sign_in_entry(false), "Tickpane: Microsoft refresh token");
        assert_eq!(sign_in_entry(true), "Tickpane (mock API): Microsoft refresh token");
    }

    #[test]
    fn one_stand_in_takes_every_microsoft_address_with_the_directory_in_the_path() {
        let urls = MicrosoftUrls::stand_in("http://127.0.0.1:8790/");
        assert_eq!(urls.authorize("common"), "http://127.0.0.1:8790/common/oauth2/v2.0/authorize");
        assert_eq!(urls.token("contoso.onmicrosoft.com"), "http://127.0.0.1:8790/contoso.onmicrosoft.com/oauth2/v2.0/token");
        assert_eq!(urls.graph, "http://127.0.0.1:8790/v1.0/");
        let real = MicrosoftUrls::real();
        assert_eq!(real.authorize("consumers"), "https://login.microsoftonline.com/consumers/oauth2/v2.0/authorize");
        assert_eq!(real.token("common"), "https://login.microsoftonline.com/common/oauth2/v2.0/token");
        assert_eq!(real.graph, "https://graph.microsoft.com/v1.0/");

        assert_eq!(MicrosoftUrls::of(&MockAddresses::default()).unwrap(), real);
        let only_google = MockAddresses { google: Some("http://127.0.0.1:8789".into()), ..MockAddresses::default() };
        assert_eq!(MicrosoftUrls::of(&only_google).unwrap_err(), NO_MOCK);
        let microsoft = MockAddresses { microsoft: Some("http://127.0.0.1:8790".into()), ..MockAddresses::default() };
        assert_eq!(MicrosoftUrls::of(&microsoft).unwrap().graph, "http://127.0.0.1:8790/v1.0/");
    }

    #[test]
    fn a_test_run_without_a_stand_in_for_microsoft_asks_nothing_of_anyone() {
        let script = Arc::new(Script::new());
        let store = testing::store(Some(("refresh-1", TASKS_SCOPE)));
        let auth = MicrosoftAuth::with_transport(store.clone(), true, Err(NO_MOCK.to_string()), script.clone(), script::QUICK);
        let secret = auth.sign_in_secret().unwrap();
        assert!(matches!(run(auth.access_token(&secret, Api::Todo)), Err(ApiError::Network(reason)) if reason == NO_MOCK));
        assert!(matches!(run(call(&auth, &secret, Method::Get, "me/todo/lists", None, &[])), Err(MicrosoftFailure::NoMock)));
        assert!(script.sent().is_empty());
        // And one made the ordinary way in a unit test reaches nothing either.
        let plain = MicrosoftAuth::new(store, true).unwrap();
        assert!(matches!(run(plain.access_token(&secret, Api::Todo)), Err(ApiError::Network(reason)) if reason == "unit tests make no requests to Microsoft"));
    }

    #[test]
    fn granted_scopes_count_with_or_without_the_graph_prefix_in_any_case() {
        assert_eq!(GrantedScopes::of(&testing::every_scope()), GrantedScopes { tasks: true, calendar: true });
        assert_eq!(GrantedScopes::of("Tasks.ReadWrite Calendars.Read openid"), GrantedScopes { tasks: true, calendar: true });
        assert_eq!(GrantedScopes::of("https://GRAPH.microsoft.com/tasks.readwrite"), GrantedScopes { tasks: true, calendar: false });
        assert_eq!(GrantedScopes::of("Calendars.ReadWrite offline_access"), GrantedScopes { tasks: false, calendar: true });
        // A permission only like ours is not ours.
        for other in ["Tasks.Read", "https://graph.microsoft.com/Calendars.Read.Shared", "https://outlook.office.com/Tasks.ReadWrite", "openid profile", ""] {
            assert_eq!(GrantedScopes::of(other), GrantedScopes::default(), "{other}");
        }
        assert!(!GrantedScopes::of_secret("not json").any());
        assert!(GrantedScopes::of_secret(&testing::entry("r", TASKS_SCOPE)).tasks);
        // What is asked for, and what a refresh asks for.
        assert_eq!(GrantedScopes { tasks: true, calendar: true }.asked_scopes(), [OFFLINE_ACCESS, OPENID, TASKS_SCOPE, CALENDAR_SCOPE]);
        assert_eq!(GrantedScopes { tasks: false, calendar: true }.asked_scopes(), [OFFLINE_ACCESS, OPENID, CALENDAR_SCOPE]);
        assert_eq!(GrantedScopes { tasks: true, calendar: false }.refresh_scope(), "https://graph.microsoft.com/Tasks.ReadWrite offline_access");
        assert_eq!(
            GrantedScopes { tasks: true, calendar: true }.refresh_scope(),
            "https://graph.microsoft.com/Tasks.ReadWrite https://graph.microsoft.com/Calendars.Read offline_access"
        );
    }

    #[test]
    fn the_status_shows_the_registration_by_a_hint_and_never_a_token() {
        let store = testing::store(Some(("refresh-1", TASKS_SCOPE)));
        let auth = testing::auth(&store, &Arc::new(Script::new()));
        let status = auth.status();
        assert!(status.client_saved && status.signed_in && status.tasks_allowed && !status.calendar_allowed && !status.signing_in);
        let shown = serde_json::to_string(&status).unwrap();
        assert!(!shown.contains("refresh-1") && !shown.contains(SIGN_IN_ID), "{shown}");
        assert_eq!(
            serde_json::to_value(&status).unwrap(),
            json!({
                "clientSaved": true, "clientIdHint": "11111111…5555", "tenant": "common", "signedIn": true, "tasksAllowed": true,
                "calendarAllowed": false, "account": "personal", "signingIn": false, "problem": null,
                "clientEntry": "Tickpane (mock API): Microsoft app registration", "tokenEntry": "Tickpane (mock API): Microsoft refresh token",
                "calendars": []
            })
        );
        // Nothing saved: "common", no account.
        let none = testing::auth(&Arc::new(MemoryStore::default()), &Arc::new(Script::new()));
        let status = serde_json::to_value(none.status()).unwrap();
        assert_eq!((status["tenant"].clone(), status["account"].clone(), status["clientIdHint"].clone()), (json!("common"), json!(null), json!(null)));
    }

    #[test]
    fn the_app_registration_is_checked_and_cannot_change_while_signed_in() {
        let store = Arc::new(MemoryStore::default());
        let auth = testing::auth(&store, &Arc::new(Script::new()));
        for (id, tenant, problem) in [
            ("", "", CLIENT_ID_FIRST),
            ("   ", "common", CLIENT_ID_FIRST),
            ("1111-2222", "", NOT_A_CLIENT_ID),
            ("11111111-2222-4333-8444-55555555555g", "", NOT_A_CLIENT_ID),
            ("11111111222243338444555555555555", "", NOT_A_CLIENT_ID),
            ("{11111111-2222-4333-8444-555555555555}", "", NOT_A_CLIENT_ID),
            (CLIENT_ID, "my tenant", NOT_A_TENANT),
            (CLIENT_ID, "contoso", NOT_A_TENANT),
            (CLIENT_ID, "..", NOT_A_TENANT),
            (CLIENT_ID, "contoso..com", NOT_A_TENANT),
            (CLIENT_ID, ".contoso.com", NOT_A_TENANT),
            (CLIENT_ID, "contoso.com/../x", NOT_A_TENANT),
            (CLIENT_ID, "contoso_x.com", NOT_A_TENANT),
        ] {
            assert_eq!(auth.save_client(id, tenant).unwrap_err(), problem, "{id:?} {tenant:?}");
        }
        assert_eq!(auth.save_client(CLIENT_ID, &format!("{}.com", "a".repeat(250))).unwrap_err(), NOT_A_TENANT);
        assert!(store.log().is_empty());
        // Spaces around go; any case; an empty directory is "common".
        auth.save_client(" 11111111-2222-4333-8444-55555555AAAA \n", "").unwrap();
        assert_eq!(store.secret(client_entry(true)).as_deref(), Some(r#"{"clientId":"11111111-2222-4333-8444-55555555AAAA","tenant":"common"}"#));
        assert_eq!(store.user(client_entry(true)).as_deref(), Some("Microsoft"));
        for (tenant, kept) in [
            ("Consumers", "consumers"),
            ("organizations", "organizations"),
            (" Contoso.OnMicrosoft.com ", "contoso.onmicrosoft.com"),
            ("72F988BF-86F1-41AF-91AB-2D7CD011DB47", "72f988bf-86f1-41af-91ab-2d7cd011db47"),
        ] {
            auth.save_client(CLIENT_ID, tenant).unwrap();
            assert_eq!(auth.status().tenant, kept);
        }
        assert!(auth.status().client_saved);

        // Signed in: neither changed nor forgotten.
        auth.adopt(testing::sign_in("s", "r", TASKS_SCOPE, None), None).unwrap();
        assert_eq!(auth.save_client(CLIENT_ID, "").unwrap_err(), SIGN_OUT_FIRST);
        assert_eq!(auth.forget_client().unwrap_err(), SIGN_OUT_FIRST);
        auth.sign_out_local().unwrap();
        assert!(store.secret(client_entry(true)).is_some());
        auth.forget_client().unwrap();
        assert!(store.secret(client_entry(true)).is_none() && !auth.status().client_saved);
    }

    #[test]
    fn an_access_token_is_refreshed_once_and_each_new_refresh_token_replaces_the_old_one() {
        let script = Arc::new(Script::new().on(Method::Post, TOKEN, vec![script::access("access-1", "refresh-2"), script::access("access-2", "refresh-3")]));
        let store = testing::store(Some(("refresh-1", TASKS_SCOPE)));
        let auth = testing::auth(&store, &script);
        let secret = auth.sign_in_secret().unwrap();
        assert_eq!(run(auth.access_token(&secret, Api::Todo)).unwrap(), "access-1");
        assert_eq!(run(auth.access_token(&secret, Api::Todo)).unwrap(), "access-1");
        let sent = script.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].form_names(), ["client_id", "grant_type", "refresh_token", "scope"]);
        assert_eq!(sent[0].form("grant_type"), Some("refresh_token"));
        assert_eq!(sent[0].form("refresh_token"), Some("refresh-1"));
        assert_eq!(sent[0].form("client_id"), Some(CLIENT_ID));
        assert_eq!(sent[0].form("scope"), Some("https://graph.microsoft.com/Tasks.ReadWrite offline_access"));
        assert!(sent[0].form("client_secret").is_none() && sent[0].bearer.is_none());
        // The new refresh token is in use and saved, with everything else as it was.
        let saved = store.secret(sign_in_entry(true)).unwrap();
        assert_eq!(saved, testing::entry("refresh-2", TASKS_SCOPE));
        assert!(saved.contains(r#""id":"sign-in-1""#));

        // A 401 elsewhere drops the access token; the next call refreshes with
        // the newest refresh token, though the engine's copy holds the first.
        auth.forget_access(&secret);
        assert_eq!(run(auth.access_token(&secret, Api::Todo)).unwrap(), "access-2");
        assert_eq!(script.sent()[1].form("refresh_token"), Some("refresh-2"));
        assert_eq!(store.secret(sign_in_entry(true)).unwrap(), testing::entry("refresh-3", TASKS_SCOPE));
        // The sign-in in use is what the engine is given from now on.
        assert_eq!(auth.sign_in_secret().unwrap(), testing::entry("refresh-3", TASKS_SCOPE));

        // One that ends within the minute is refreshed before it is used; no new refresh token is fine.
        let short = Arc::new(Script::new().on(
            Method::Post,
            TOKEN,
            vec![script::ok(json!({ "access_token": "brief", "expires_in": 30, "token_type": "Bearer" })), script::ok(json!({ "access_token": "lasting", "expires_in": 3599 }))],
        ));
        let store = testing::store(Some(("refresh-1", TASKS_SCOPE)));
        let auth = testing::auth(&store, &short);
        assert_eq!(run(auth.access_token(&secret, Api::Todo)).unwrap(), "brief");
        assert_eq!(run(auth.access_token(&secret, Api::Todo)).unwrap(), "lasting");
        assert!(store.log().is_empty(), "nothing to save: {:?}", store.log());
    }

    #[test]
    fn a_rotated_refresh_token_that_cannot_be_saved_is_used_and_saved_at_the_next_refresh() {
        let script = Arc::new(Script::new().on(Method::Post, TOKEN, vec![script::access("access-1", "refresh-2"), script::ok(json!({ "access_token": "access-2", "expires_in": 3599 }))]));
        let store = testing::store(Some(("refresh-1", TASKS_SCOPE)));
        let auth = testing::auth(&store, &script);
        let secret = auth.sign_in_secret().unwrap();
        store.fail_saves(true);
        assert_eq!(run(auth.access_token(&secret, Api::Todo)).unwrap(), "access-1");
        // Not saved: the old one stays in Credential Manager (Microsoft does not revoke it by use).
        assert_eq!(store.secret(sign_in_entry(true)).unwrap(), testing::entry("refresh-1", TASKS_SCOPE));
        store.fail_saves(false);
        auth.forget_access(&secret);
        assert_eq!(run(auth.access_token(&secret, Api::Todo)).unwrap(), "access-2");
        // The newest one went out, and is saved now, though this answer brought no new one.
        assert_eq!(script.sent()[1].form("refresh_token"), Some("refresh-2"));
        assert_eq!(store.secret(sign_in_entry(true)).unwrap(), testing::entry("refresh-2", TASKS_SCOPE));
    }

    #[test]
    fn a_refused_refresh_token_signs_microsoft_out_until_the_next_sign_in() {
        for error in ["invalid_grant", "interaction_required", "consent_required"] {
            let script = Arc::new(Script::new().on(Method::Post, TOKEN, vec![script::oauth(400, error, 70008)]));
            let store = testing::store(Some(("refresh-1", &testing::every_scope())));
            let auth = testing::auth(&store, &script);
            let told = Arc::new(std::sync::atomic::AtomicU32::new(0));
            let counter = told.clone();
            auth.on_change(move || {
                counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            });
            let secret = auth.sign_in_secret().unwrap();
            assert!(matches!(run(auth.access_token(&secret, Api::Todo)), Err(ApiError::Unauthorized)), "{error}");
            let status = auth.status();
            assert!(!status.signed_in && !status.tasks_allowed && !status.calendar_allowed && status.account.is_none());
            assert_eq!(status.problem.as_deref(), Some(MICROSOFT_SIGNED_OUT));
            assert_eq!(told.load(std::sync::atomic::Ordering::SeqCst), 1);
            // No more requests for it; the entry stays until a sign-in replaces it or the user signs out.
            assert!(matches!(run(auth.access(&secret)), Err(MicrosoftFailure::SignedOut)));
            assert_eq!(script.sent().len(), 1);
            assert!(store.secret(sign_in_entry(true)).is_some());
            // Signed out by Microsoft, the registration may be changed again.
            auth.save_client(CLIENT_ID, "consumers").unwrap();
            // A new sign-in clears it.
            auth.adopt(testing::sign_in("sign-in-2", "refresh-9", TASKS_SCOPE, Some(Account::Work)), Some(("fresh".into(), Duration::from_secs(3599)))).unwrap();
            let status = auth.status();
            assert!(status.signed_in && status.problem.is_none());
            assert_eq!(status.account, Some(Account::Work));
            assert_eq!(run(auth.access_token(&auth.sign_in_secret().unwrap(), Api::Todo)).unwrap(), "fresh");
            // The old sign-in's secret is no use any more.
            assert!(matches!(run(auth.access(&secret)), Err(MicrosoftFailure::SignedOut)));
        }
    }

    #[test]
    fn a_refused_registration_is_a_sentence_for_settings() {
        let script = Arc::new(Script::new().on(Method::Post, TOKEN, vec![script::oauth(401, "invalid_client", 7000215)]));
        let store = testing::store(Some(("refresh-1", TASKS_SCOPE)));
        let auth = testing::auth(&store, &script);
        let secret = auth.sign_in_secret().unwrap();
        assert!(matches!(run(auth.access_token(&secret, Api::Todo)), Err(ApiError::Setup(message)) if message == MICROSOFT_CLIENT_REFUSED));
        assert_eq!(auth.status().problem.as_deref(), Some(MICROSOFT_CLIENT_REFUSED));
        // The sign-in itself stands.
        assert!(auth.status().signed_in);
        // A redirect set up for the web: Microsoft asks for a secret.
        let web = Arc::new(Script::new().on(Method::Post, TOKEN, vec![script::oauth(401, "invalid_client", 7000218)]));
        let auth = testing::auth(&store, &web);
        assert!(matches!(run(auth.access_token(&secret, Api::Calendar)), Err(ApiError::Setup(message)) if message == MICROSOFT_PUBLIC_CLIENT));
        assert_eq!(auth.status().problem.as_deref(), Some(MICROSOFT_PUBLIC_CLIENT));
        let unauthorized = Arc::new(Script::new().on(Method::Post, TOKEN, vec![script::oauth(400, "unauthorized_client", 700016)]));
        let auth = testing::auth(&store, &unauthorized);
        assert!(matches!(run(auth.access(&secret)), Err(MicrosoftFailure::Client)));
        // Saving the registration again clears the problem.
        let auth = testing::auth(&testing::store(None), &Arc::new(Script::new().on(Method::Post, TOKEN, vec![script::oauth(401, "invalid_client", 1)])));
        auth.adopt(testing::sign_in("s", "r", TASKS_SCOPE, None), None).unwrap();
        let _ = run(auth.access(&auth.sign_in_secret().unwrap()));
        assert!(auth.status().problem.is_some());
        auth.sign_out_local().unwrap();
        auth.save_client(CLIENT_ID, "").unwrap();
        assert!(auth.status().problem.is_none());
    }

    #[test]
    fn a_graph_call_refreshes_once_on_a_401_waits_out_limits_and_sends_its_prefer_headers() {
        let script = Arc::new(
            Script::new()
                .on(Method::Post, TOKEN, vec![script::access("access-1", "refresh-2"), script::access("access-2", "refresh-3")])
                .on(
                    Method::Get,
                    "/v1.0/me/todo/lists",
                    vec![
                        script::error(401, "InvalidAuthenticationToken", "Access token has expired or is not yet valid."),
                        Reply { retry_after: Some("0".into()), ..script::error(429, "TooManyRequests", "Too many") },
                        script::error(503, "ServiceUnavailable", "x"),
                        script::ok(json!({ "value": [] })),
                    ],
                ),
        );
        let store = testing::store(Some(("refresh-1", TASKS_SCOPE)));
        let auth = testing::auth(&store, &script);
        let secret = auth.sign_in_secret().unwrap();
        let answer = run(call(&auth, &secret, Method::Get, "me/todo/lists?$top=100", None, &["odata.maxpagesize=100"])).unwrap();
        assert_eq!(answer.body, json!({ "value": [] }));
        let sent = script.sent();
        let bearers: Vec<Option<&str>> = sent.iter().map(|each| each.bearer.as_deref()).collect();
        assert_eq!(bearers, [None, Some("access-1"), None, Some("access-2"), Some("access-2"), Some("access-2")]);
        assert_eq!(sent[1].path, "/v1.0/me/todo/lists?$top=100");
        assert_eq!(sent[1].prefer, ["odata.maxpagesize=100"]);
        assert!(sent.iter().all(|each| each.path.starts_with('/') && !each.path.contains(BASE)));

        // A second 401 after the fresh token is Unauthorized; four limits in a row give up.
        let script = Arc::new(
            Script::new()
                .on(Method::Post, TOKEN, vec![script::access("a", "r")])
                .on(Method::Get, "/v1.0/me/todo/lists/x/tasks", vec![script::error(401, "InvalidAuthenticationToken", "x")])
                .on(Method::Get, "/v1.0/me/todo/lists/y/tasks", vec![script::error(504, "GatewayTimeout", "x")]),
        );
        let auth = testing::auth(&store, &script);
        let secret = auth.sign_in_secret().unwrap();
        let answer = run(call(&auth, &secret, Method::Get, "me/todo/lists/x/tasks", None, &[]));
        assert!(matches!(answer.map_err(|failure| failure.into_api(Api::Todo)), Err(ApiError::Unauthorized)));
        let answer = run(call(&auth, &secret, Method::Get, "me/todo/lists/y/tasks", None, &[]));
        assert_eq!(answer.unwrap_err(), MicrosoftFailure::RateLimited { seconds: 4 });
        assert_eq!(script.sent().iter().filter(|each| each.path == "/v1.0/me/todo/lists/y/tasks").count(), 4);
    }

    #[test]
    fn a_link_is_followed_only_on_this_run_s_graph() {
        let script = Arc::new(Script::new().on(Method::Post, TOKEN, vec![script::access("a", "r")]).on(Method::Get, "/v1.0/me/todo/lists", vec![script::ok(json!({ "value": [1] }))]));
        let store = testing::store(Some(("refresh-1", TASKS_SCOPE)));
        let auth = testing::auth(&store, &script);
        let secret = auth.sign_in_secret().unwrap();
        let answer = run(call_url(&auth, &secret, &format!("{BASE}/v1.0/me/todo/lists?$skiptoken=x"), &[])).unwrap();
        assert_eq!(answer.body["value"][0], 1);
        for elsewhere in ["https://evil.example/v1.0/me/todo/lists", "https://graph.microsoft.com/v1.0/me/todo/lists", "http://microsoft.test.evil.example/v1.0/x"] {
            assert!(matches!(run(call_url(&auth, &secret, elsewhere, &[])), Err(MicrosoftFailure::Unreadable(_))), "{elsewhere}");
        }
        // Nothing was sent for those, not even a refresh.
        assert_eq!(script.sent().len(), 2);
    }

    #[test]
    fn signing_out_takes_the_sign_in_only_and_a_new_sign_in_replaces_the_old() {
        let store = testing::store(Some(("refresh-1", TASKS_SCOPE)));
        let auth = testing::auth(&store, &Arc::new(Script::new()));
        let next = testing::sign_in("sign-in-2", "refresh-2", &testing::every_scope(), Some(Account::Work));
        auth.adopt(next.clone(), None).unwrap();
        assert_eq!(store.secret(sign_in_entry(true)), Some(next.text()));
        assert_eq!(
            store.secret(sign_in_entry(true)).unwrap(),
            format!(r#"{{"v":1,"id":"sign-in-2","refreshToken":"refresh-2","clientId":"{CLIENT_ID}","tenant":"common","scope":"{}","account":"work"}}"#, testing::every_scope())
        );
        assert!(auth.granted().calendar && auth.granted().tasks);
        assert_eq!(auth.account(), Some(Account::Work));
        auth.sign_out_local().unwrap();
        assert!(store.secret(sign_in_entry(true)).is_none());
        assert!(store.secret(client_entry(true)).is_some());
        assert!(!auth.status().signed_in && auth.sign_in_secret().is_none() && auth.account().is_none());
        // An entry of an older shape or without its id is no sign-in.
        assert!(SignInEntry::read(r#"{"v":1,"refreshToken":"r","clientId":"c","tenant":"common","scope":""}"#).is_none());
        assert!(SignInEntry::read(r#"{"v":2,"id":"x","refreshToken":"r","clientId":"c","tenant":"common","scope":""}"#).is_none());
        assert!(SignInEntry::read(r#"{"v":1,"id":"x","refreshToken":"r","clientId":"c","tenant":"common","scope":""}"#).unwrap().account.is_none());
    }

    #[test]
    fn accounts_are_told_apart_by_the_directory() {
        assert_eq!(Account::of_tenant(PERSONAL_TENANT), Some(Account::Personal));
        assert_eq!(Account::of_tenant("9188040D-6C67-4C5B-B112-36A304B66DAD"), Some(Account::Personal));
        assert_eq!(Account::of_tenant("72f988bf-86f1-41af-91ab-2d7cd011db47"), Some(Account::Work));
        assert_eq!(Account::of_tenant(" "), None);
        assert_eq!(serde_json::to_value(Account::Work).unwrap(), "work");
        assert_eq!((Account::word(Some(Account::Personal)), Account::word(None)), ("personal", "unknown"));
        assert!(is_guid(CLIENT_ID) && !is_guid("11111111-2222-4333-8444-5555555555"));
        assert_eq!(hint(CLIENT_ID), "11111111…5555");
    }
}
