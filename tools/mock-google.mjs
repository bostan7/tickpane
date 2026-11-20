// A stand-in for Google, for testing Tickpane without a real account: the OAuth 2.0
// server (consent page, token, revoke), the Google Tasks API v1 and the Google
// Calendar API v3, all on one port. Nothing here talks to Google.
//   node mock-google.mjs [port=8789] [demo]
// Listens on 127.0.0.1 only (port 0 picks a free one and prints it). Keeps
// everything in memory. The OAuth client is "test-client.apps.googleusercontent.com"
// with the secret "test-secret". Ids are derived from fixed seeds, so they are the
// same on every start. Dates are relative to the mock's "today": the real date at
// start, in Europe/Bucharest, moved by /control/clock. With "demo" the data is
// ordinary-looking (plain task names, a few lists, a handful of events this week,
// three tasks done today) for pictures such as the README's.
//
// The Tickpane debug build reaches it through TICKPANE_GOOGLE_API_BASE=<base>:
//   consent page  <base>/o/oauth2/v2/auth     token  <base>/token    revoke  <base>/revoke
//   Tasks API     <base>/tasks/v1/...          Calendar API  <base>/calendar/v3/...
//
// OAuth (as Google's installed-app flow)
//   GET  /o/oauth2/v2/auth?client_id&redirect_uri&response_type=code&scope&
//        code_challenge&code_challenge_method=S256&state&prompt=consent
//        Checks the client, redirect_uri (http://127.0.0.1:<port>, no path), response_type,
//        S256 and a known scope (400 HTML page when wrong). What it does next is the
//        authorize mode (/control/authorize): the default "approve" answers 302 to
//        <redirect_uri>?state=..&code=..&scope=<granted, space separated> at once, so a
//        tester fetches the URL and reads the Location header.
//   POST /token (form)   grant_type=authorization_code: code (single use, 2 minutes,
//        real time), client_id, client_secret, redirect_uri, code_verifier; the PKCE
//        check is real: base64url(SHA-256(verifier)) without padding must equal the
//        challenge. Answer: access_token, expires_in (3599), refresh_token, scope,
//        token_type "Bearer". grant_type=refresh_token: refresh_token, client_id,
//        client_secret -> new access token and scope, no new refresh token.
//        Errors as Google's: {"error":"invalid_grant","error_description":..} 400 (bad or
//        reused code, wrong or missing verifier, unknown/revoked/expired refresh token),
//        {"error":"invalid_client",..} 401 (wrong client id or secret),
//        redirect_uri_mismatch 400, unsupported_grant_type 400.
//   POST /revoke (form token=, or ?token=)  200 {}; revoking a refresh token or an
//        access token revokes the whole sign-in (its refresh token and every access
//        token), as Google does; an unknown or already revoked token is 400 invalid_token.
//   Access tokens last "access-ttl" seconds in REAL time (the mock clock does not age
//   them). An unknown, expired or revoked one gives 401 UNAUTHENTICATED. Scopes are
//   checked per API: Tasks needs .../auth/tasks (GET also takes tasks.readonly);
//   calendarList needs calendar.calendarlist.readonly (or calendar.readonly, calendar);
//   events need calendar.events.readonly (or calendar.readonly, calendar); else 403
//   insufficientPermissions (PERMISSION_DENIED). API errors have Google's shape
//   {"error":{"code","message","errors":[{message,domain,reason}],"status"}}; every
//   answer carries a Date header (the mock clock, second precision).
//
// Tasks API v1 (/tasks/v1/...)   ids are 27 letters/digits like MTIzNDU2Nzg5MDEyMzQ1Njc4OTA
//   GET/POST users/@me/lists   GET/PATCH/DELETE users/@me/lists/{l}   (maxResults <= 100,
//   default 20, nextPageToken)
//   GET/POST lists/{l}/tasks   maxResults (default 20, 1..100, else 400), pageToken,
//        showCompleted (default true), showHidden (false), showDeleted (false), updatedMin,
//        completedMin, completedMax, dueMin, dueMax. Tasks come in position order, children
//        after their parent. An empty page has no "items" key (as Google). Insert takes
//        ?parent= and ?previous= (placed at the top without previous).
//   GET/PATCH/PUT/DELETE lists/{l}/tasks/{t}   PATCH: title (<= 1024 characters), notes
//        (<= 8192), due (the time of day is dropped: always T00:00:00.000Z; null clears),
//        status (needsAction | completed; completed sets "completed" to now, needsAction
//        clears it), completed (null clears). Too long -> 400 invalid "Invalid Value".
//        DELETE answers 204 and keeps the task with deleted:true (visible with
//        showDeleted); deleting a parent deletes its subtasks. GET of a deleted task
//        returns it with deleted:true (modelled from memory).
//   POST lists/{l}/tasks/{t}/move   ?parent= ?previous= ?destinationTasklist=; the subtasks
//        move with it. A task marked repeating (internal flag, shown in /control/state)
//        refuses another list with 400 (the message is the mock's own wording).
//   POST lists/{l}/clear   hides the completed tasks of the list (hidden:true), 204.
//   "@default" stands for the first list. `updated` is set on every change (ms precision,
//   ...Z). `completed` is set and cleared with the status. `position` is 20 digits.
//   Fields: kind, id, etag, title, updated, selfLink, parent, position, notes, status, due,
//   completed, deleted, hidden, links, webViewLink (https://tasks.google.com/task/<id>).
//
// Calendar API v3 (/calendar/v3/...)   calendar ids go in the path percent-encoded
//   (they hold @ and #); the mock decodes them. "primary" is the primary calendar.
//   GET users/me/calendarList   minAccessRole, showDeleted, showHidden, maxResults (<= 250),
//        pageToken, syncToken (changes since, deleted entries as {id, deleted:true};
//        400 together with minAccessRole, 410 once expired). nextSyncToken on the last page.
//   GET calendars/{id}/events   singleEvents (default false: masters with `recurrence` and
//        their changed instances as separate items), timeMin (compared with the event's
//        END, exclusive), timeMax (with its START, exclusive), orderBy=startTime (only
//        with singleEvents, else 400) or updated, q, updatedMin, showDeleted, maxResults
//        (<= 2500, default 250), pageToken, syncToken. Recurrence: FREQ=DAILY|WEEKLY,
//        INTERVAL, BYDAY, COUNT, UNTIL, plus cancelled instances (EXDATE) and modified
//        instances, expanded in the event's own timeZone with daylight saving right (the
//        wall time stays, the UTC instant moves). Instance ids are <seriesId>_<YYYYMMDD>T<HHMMSS>Z
//        (UTC start; all-day series: <seriesId>_<YYYYMMDD>); an instance carries
//        recurringEventId and originalStartTime. A series without timeMax is expanded at
//        most 400 days ahead of the mock's now (Google's own limit is not known), at most
//        20000 instances.
//        Sync: a full read (even a windowed one) ends with nextSyncToken on the last page.
//        An incremental read (syncToken, with at most pageToken/maxResults/singleEvents/
//        showDeleted) returns the events and instances changed since, cancelled ones as
//        {kind, etag, id, status:"cancelled"} (+ recurringEventId, originalStartTime for
//        an instance); a changed series returns all its instances in the 400-day range; a
//        deleted series returns its master as cancelled. With timeMin, timeMax, orderBy, q
//        or updatedMin -> 400 invalid "Sync token cannot be used with other query
//        parameters." After /control/expire-sync a token from before answers 410 GONE
//        (fullSyncRequired); a new full read gives a fresh, valid one.
//   GET calendars/{id}/events/{eventId}   one event or instance.
//   Calendars: "Personal" (primary, tickpane-test@example.com, Europe/Bucharest), "Work"
//   (work-test@group.calendar.google.com, has a summaryOverride), "Holidays"
//   (en.romanian#holiday@group.v.calendar.google.com, reader, all-day only) and a
//   free/busy-only one (events of it answer 403 forbidden).
//   Events (default data), relative to the real today: a timed one today, one tomorrow, an
//   all-day today, a three-day all-day, a weekly (Mon+Thu) series that started three
//   weeks before the nearest daylight-saving change of Europe/Bucharest, a daily series
//   with a cancelled and a moved instance, one in America/New_York, one crossing
//   midnight, one declined by the user (the mock keeps it; the app filters), one
//   tentative, a cancelled one, a working-location one, one with an HTML description and a
//   link, one without a title, and "Quarterly planning" on both Personal and Work (same
//   iCalUID). Attendees use example.com addresses only.
//   Since milestone 15 the list also has "Team (shared)" (team-shared@group.calendar.google.com,
//   accessRole owner but dataOwner colleague@example.com, so NOT owned by the user) and the
//   calendar list entries carry dataOwner on secondary calendars ("Work" is owned: its dataOwner is
//   the primary calendar's id). "Owned" = primary, or accessRole owner with dataOwner = the primary id.
//   Every event carries creator and organizer ({email, displayName?, self}). Added to the data (both
//   modes): on Personal "Design sync" organised by Sam Example with attendees (the user's entry has
//   self:true, accepted), "Planning chat with Alex" (the user's own, with a guest), "Weekly review"
//   (own, repeating weekly from two weeks back, same weekday as today, 17:00), "Day off" (own,
//   all-day), "Focus block" / "Call with Dana" / "Pick up the parcel" (plain own events today and in
//   the next days); on Team (shared) "Team retro" and "Team offsite" (all-day).
//
// Calendar writes (Calendar API v3, since milestone 15)   behave as Google's events.insert/patch/delete
//   POST   calendars/{id}/events          insert: summary, description, location, start, end (required),
//        attendees, transparency, recurrence, optional id. Answers 200 with the event: a new id,
//        status "confirmed", htmlLink, iCalUID, created/updated, creator and organizer self.
//   PATCH  calendars/{id}/events/{eventId}   partial: only the given fields change; inside start/end a
//        key set to null is removed (so {"start":{"date":"2026-11-16","dateTime":null,"timeZone":null}}
//        turns a timed event all-day). On an instance id (<series>_<YYYYMMDDTHHMMSSZ>) it creates or
//        updates the exception of that one occurrence, keeping recurringEventId and originalStartTime;
//        {"status":"cancelled"} cancels just that occurrence. 200 with the event.
//   DELETE calendars/{id}/events/{eventId}   204, empty body. The event is cancelled (reads with a sync
//        token show {id, status:"cancelled"}); on an instance only that occurrence is cancelled. Already
//        deleted: 410 deleted "Resource has been deleted". Unknown: 404 notFound.
//   If-Match (PATCH and DELETE): every event and instance carries an `etag` that changes with every
//        change of it (a write, or /control/event-edit, event-delete, decline: "made elsewhere"). With
//        If-Match naming another etag (a comma list, or "*" for any) the write changes nothing and answers
//        412 conditionNotMet "Precondition Failed" (location If-Match, status FAILED_PRECONDITION).
//        Without If-Match, as before. A 404 or 410 comes before the 412.
//   Checks: a write needs one of the scopes calendar, calendar.events, calendar.events.owned (full URLs),
//        else 403 insufficientPermissions / PERMISSION_DENIED. A reader or free/busy calendar: 403
//        forbidden "You need to have writer access to this calendar." with any scope; with only
//        calendar.events.owned a calendar that is not owned gets the same 403. start and end must both be
//        date or both dateTime (400 invalid "Invalid start time."), the end after the start (400
//        timeRangeEmpty "The specified time range is empty."), insert without start/end 400 required
//        "Missing end time.". sendUpdates (all|externalOnly|none) is validated and logged, not acted on
//        (the mock sends no mail). Each write bumps the data version, so reads with a sync token return
//        it. /control/offline and /control/fail?api=calendar act on writes like on reads.
//   Write log: every write (method, decoded calendar id, event id, sendUpdates or null, ifMatch or null, body, status) is
//        in /control/log and in /control/writes; the mock's stderr gets one line per write with
//        sendUpdates.
//
// Control endpoints (GET, no auth; answers are JSON), for driving tests
//   /control/state            lists, tasks, calendars and events, the settings below, the
//                             nearest daylight-saving day (dstChange); token counts, never tokens
//   /control/log              each API request so far: method, raw path, query, body, status;
//                             tokens, codes, client secrets and verifiers show as ***
//   /control/reset            starting data again; also clears failures, slow, clock, the
//                             authorize mode, access-ttl, every token and code, the log
//   /control/authorize?mode=  what the consent page does: approve (default), deny
//                             (error=access_denied), partial-tasks (grants only the Tasks scope
//                             of those asked), partial-calendar (only the calendar scopes),
//                             calendar-events-only (everything asked but the calendarlist
//                             scope), calendar-read-only (everything asked but calendar.events.owned:
//                             granular consent with the write box unticked; approve grants it),
//                             wrong-state (a different state comes back), no-refresh
//                             (the token answer has no refresh_token), page (an HTML page
//                             with Allow and Deny links, for a person)
//   /control/access-ttl?seconds=N   lifetime of access tokens issued from now on (3599)
//   /control/expire-refresh   every refresh token so far answers invalid_grant
//   /control/fail?api=oauth|tasks|calendar&mode=&times=1
//                             the next N requests of that API fail. mode: http500 (500),
//                             drop (connection closed), unauthorized (401), scope (403
//                             insufficientPermissions), disabled (403 accessNotConfigured,
//                             SERVICE_DISABLED), ratelimit (429 with Retry-After: 1),
//                             ratelimit403 (403 rateLimitExceeded). oauth only has http500,
//                             drop, unauthorized (401 invalid_client), ratelimit; any other
//                             mode there answers 400 invalid_request. clear=1 empties the queue
//                             api=tasks&mode=lost: the next N task inserts (POST lists/{l}/tasks)
//                             are carried out (the task exists, with its `updated`, and shows in
//                             a list with updatedMin / showHidden / showCompleted) and the
//                             connection then drops without an answer; other requests are not
//                             touched and do not use it up. Only for api=tasks
//   /control/offline?on=1|0   on=1 makes every non-control request (OAuth, Tasks, Calendar)
//                             fail as if the network were down (the socket is destroyed, no
//                             answer); on=0 ends it. state shows "offline"
//   /control/slow?ms=N        delays every answer (not controls) by N milliseconds
//   /control/clock?offset_ms=N  moves the mock clock (dates, `updated`, Date header) by N ms
//   Tasks:
//   /control/edit?id=&title=&notes=&due=&status=   a change made elsewhere. due: a date, +N/-N
//                             days from today, or empty/none to clear; status needsAction|completed
//   /control/add?list=&title=&due=&notes=   a new task (list: id, title or @default)
//   /control/delete?id=       soft delete (deleted:true)     /control/complete?id=   completes it
//   /control/move?id=&list=   moves it (and its subtasks) to another list
//   /control/add-list?title=  /control/delete-list?id=   a list appears or goes (its tasks too)
//   Calendar:
//   /control/event-add?cal=&title=&start=&end=&allDay=0|1&tz=&rrule=   a new event. start/end:
//                             an ISO time (with Z or an offset), a wall time YYYY-MM-DDTHH:MM in
//                             tz (default Europe/Bucharest), or N@HH:MM (N days from today); all-day:
//                             a date or N days from today (end is the day AFTER the last day;
//                             default start+1)
//   /control/event-edit?cal=&id=&title=&start=&end=   changes an event, or an instance id
//                             (makes it a modified instance); bumps the sync version and its etag
//                             (answers {ok, ver, etag}), so a write with the etag from before gets 412
//   /control/event-delete?cal=&id=   cancels an event or one instance (like an EXDATE)
//   /control/decline?cal=&id=   the user's own attendee entry becomes declined (added if missing)
//   /control/writes           the Calendar write log (list); /control/writes?clear=1 empties it
//   /control/expire-sync      every sync token issued so far (events and calendarList) answers 410
//   /control/calendar-add?id=&summary=   /control/calendar-rename?id=&name=   /control/calendar-delete?id=
//                             calendar list changes (for calendarList syncToken tests)
import http from "node:http";
import crypto from "node:crypto";

const args = process.argv.slice(2);
const DEMO = args.includes("demo");
const portArg = args.find((a) => /^\d+$/.test(a));
const PORT = portArg === undefined ? 8789 : Number(portArg);
const CLIENT_ID = "test-client.apps.googleusercontent.com";
const CLIENT_SECRET = "test-secret";
const BUC = "Europe/Bucharest";
const PRIMARY = "tickpane-test@example.com";
const WORK = "work-test@group.calendar.google.com";
const HOLIDAYS = "en.romanian#holiday@group.v.calendar.google.com";
const BUSY = "colleague-busy@group.calendar.google.com";
const TEAM = "team-shared@group.calendar.google.com";
const COLLEAGUE = "colleague@example.com";

const G = "https://www.googleapis.com/auth/";
const SCOPE = {
  calWrite: G + "calendar.events.owned",
  tasks: G + "tasks",
  tasksRead: G + "tasks.readonly",
  calList: G + "calendar.calendarlist.readonly",
  calEvents: G + "calendar.events.readonly",
};
const TASKS_RW = [SCOPE.tasks];
const TASKS_R = [SCOPE.tasks, SCOPE.tasksRead];
const CAL_LIST = [G + "calendar", G + "calendar.readonly", G + "calendar.calendarlist", SCOPE.calList];
const CAL_EVENTS = [G + "calendar", G + "calendar.readonly", G + "calendar.events", SCOPE.calEvents];
const CAL_WRITE = [G + "calendar", G + "calendar.events", SCOPE.calWrite];
const KNOWN_SCOPES = new Set([...TASKS_R, ...CAL_LIST, ...CAL_EVENTS, ...CAL_WRITE, "openid", "email", "profile"]);

// ---------------------------------------------------------------- time helpers
const DAY = 86400000;
const pad = (n, w = 2) => String(n).padStart(w, "0");
let clockOffset = 0;
const now = () => Date.now() + clockOffset;
const realNow = () => Date.now();
const iso = (ms) => new Date(ms).toISOString(); // ms precision, ...Z

function tzOffsetMs(ms, tz) {
  const f = new Intl.DateTimeFormat("en-US", {
    timeZone: tz, hourCycle: "h23", year: "numeric", month: "2-digit", day: "2-digit",
    hour: "2-digit", minute: "2-digit", second: "2-digit",
  });
  const p = Object.fromEntries(f.formatToParts(new Date(ms)).map((x) => [x.type, x.value]));
  return Date.UTC(p.year, p.month - 1, p.day, p.hour, p.minute, p.second) - Math.floor(ms / 1000) * 1000;
}
// A wall time "YYYY-MM-DDTHH:MM:SS" in a zone -> the instant. Iterates until stable, so a
// wall time on either side of a daylight-saving change finds its own offset.
function wallToInstant(wall, tz) {
  const guess = Date.parse(`${wall.slice(0, 19)}Z`);
  let t = guess - tzOffsetMs(guess, tz);
  for (let i = 0; i < 4; i++) {
    const next = guess - tzOffsetMs(t, tz);
    if (next === t) break;
    t = next;
  }
  return t;
}
const wallOf = (ms, tz) => new Date(ms + tzOffsetMs(ms, tz)).toISOString().slice(0, 19); // YYYY-MM-DDTHH:MM:SS
function withOffset(ms, tz) {
  const off = tzOffsetMs(ms, tz);
  const sign = off < 0 ? "-" : "+";
  const a = Math.abs(off) / 60000;
  return `${wallOf(ms, tz)}${sign}${pad(Math.floor(a / 60))}:${pad(a % 60)}`;
}
const dayNum = (s) => Math.floor(Date.parse(`${s}T00:00:00Z`) / DAY);
const dayStr = (n) => new Date(n * DAY).toISOString().slice(0, 10);
const dow = (n) => (n + 4) % 7; // 0 = Sunday
const mondayOf = (n) => n - ((dow(n) + 6) % 7);
const todayStr = () => wallOf(now(), BUC).slice(0, 10);
const dayPlus = (k) => dayStr(dayNum(todayStr()) + k);
const wallAt = (k, h, m = 0) => `${dayPlus(k)}T${pad(h)}:${pad(m)}:00`;
const stampUtc = (ms) => new Date(ms).toISOString().replace(/[-:]/g, "").replace(/\.\d+Z$/, "Z"); // 20261112T080000Z
const validDay = (s) => /^\d{4}-\d{2}-\d{2}$/.test(s) && dayStr(dayNum(s)) === s;
const RFC3339 = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?(Z|[+-]\d{2}:\d{2})$/;
function parseRfc3339(s) {
  const t = String(s).replace(/ (\d{2}:\d{2})$/, "+$1"); // a "+" in a query string arrives as a space
  if (!RFC3339.test(t)) return NaN;
  return Date.parse(t);
}
// The daylight-saving change of a zone nearest to now: the day (UTC date of the change).
function dstChangeDay(tz) {
  const base = Math.floor(now() / DAY) * DAY;
  let best = null;
  for (let k = -200; k <= 200; k++) {
    if (tzOffsetMs(base + k * DAY, tz) !== tzOffsetMs(base + (k + 1) * DAY, tz) && (best === null || Math.abs(k) < Math.abs(best))) best = k;
  }
  return best === null ? null : new Date(base + best * DAY).toISOString().slice(0, 10);
}

// ---------------------------------------------------------------- ids
// Tasks and list ids: base64 of 20 digits (27 letters and digits), like Google's.
function gid(seed) {
  const h = crypto.createHash("sha1").update(`tickpane-google-mock:${seed}`).digest("hex");
  const digits = (BigInt("0x" + h) % 10n ** 20n).toString().padStart(20, "0");
  return Buffer.from(digits).toString("base64").replace(/=+$/, "");
}
// Event ids: 26 characters a-v and 0-9.
function eid(seed) {
  const h = crypto.createHash("sha256").update(`tickpane-google-mock:event:${seed}`).digest();
  const alphabet = "0123456789abcdefghijklmnopqrstuv";
  let s = "";
  for (let i = 0; i < 26; i++) s += alphabet[h[i] % 32];
  return s;
}
const rnd = (n) => crypto.randomBytes(n).toString("base64url");
const b64url = (s) => Buffer.from(s).toString("base64url");
const etagOf = (s) => `"${crypto.createHash("sha1").update(String(s)).digest("base64").replace(/[+/=]/g, "").slice(0, 16)}"`;

// ---------------------------------------------------------------- errors
class HttpError extends Error {
  constructor(status, body, headers = {}) {
    super(`http ${status}`);
    this.status = status;
    this.body = body;
    this.headers = headers;
  }
}
const GRPC = { 400: "INVALID_ARGUMENT", 401: "UNAUTHENTICATED", 403: "PERMISSION_DENIED", 404: "NOT_FOUND", 410: "GONE", 412: "FAILED_PRECONDITION", 429: "RESOURCE_EXHAUSTED", 500: "INTERNAL" };
function gErr(status, reason, message, extra = {}, headers = {}) {
  return new HttpError(status, {
    error: {
      code: status,
      message,
      errors: [{ message: extra.shortMessage ?? message, domain: extra.domain ?? "global", reason, ...(extra.location ? { location: extra.location, locationType: extra.locationType } : {}) }],
      status: extra.status ?? GRPC[status] ?? "UNKNOWN",
      ...(extra.details ? { details: extra.details } : {}),
    },
  }, headers);
}
const invalid = (message = "Invalid Value") => gErr(400, "invalid", message);
const notFound = () => gErr(404, "notFound", "Not Found");
const unauth = () => gErr(401, "authError", "Request had invalid authentication credentials. Expected OAuth 2 access token, login cookie or other valid authentication credential. See https://developers.google.com/identity/sign-in/web/devconsole-project.",
  { shortMessage: "Invalid Credentials", location: "Authorization", locationType: "header" }, { "www-authenticate": 'Bearer realm="https://accounts.google.com/", error="invalid_token"' });
const noScope = () => gErr(403, "insufficientPermissions", "Request had insufficient authentication scopes.", {
  shortMessage: "Insufficient Permission",
  details: [{ "@type": "type.googleapis.com/google.rpc.ErrorInfo", reason: "ACCESS_TOKEN_SCOPE_INSUFFICIENT", domain: "googleapis.com", metadata: { method: "google.mock" } }],
});
const oauthErr = (status, error, description) => new HttpError(status, { error, error_description: description });

// ---------------------------------------------------------------- state
let S;
const bump = () => ++S.ver;

function init() {
  S = {
    ver: 0,
    expiredUpTo: -1,
    lists: [],
    tasks: new Map(),
    cals: [],
    events: [],
    seq: 0,
    mode: "approve",
    ttl: 3599,
    failQueue: [],
    offline: false,
    slowMs: 0,
    codes: new Map(),
    access: new Map(),
    refresh: new Map(),
    secrets: new Set(),
    log: [],
    writes: [],
  };
  clockOffset = 0;
  buildTasks();
  buildCalendars();
}

// ---------------------------------------------------------------- Tasks data
const POS0 = 10n ** 19n + 10n ** 12n;
function addList(title, seed) {
  const l = { id: gid(seed ?? `list:${S.seq++}`), title, updated: iso(now() - 5 * DAY) };
  S.lists.push(l);
  return l;
}
function addTask(list, title, o = {}) {
  const n = S.seq++;
  const t = {
    id: gid(`task:${n}`), list: list.id, title, notes: o.notes ?? "", status: "needsAction",
    due: o.due ? `${o.due}T00:00:00.000Z` : null, completed: null, deleted: !!o.deleted, hidden: !!o.hidden,
    parent: o.parent ?? null, position: POS0 + BigInt(n) * 10n ** 6n, updated: iso(now() - (o.updatedAgo ?? 2 * DAY)),
    links: o.links ?? [], repeating: !!o.repeating,
  };
  if (o.done !== undefined) {
    // done: ms ago; today's ones are kept inside today so a restart at night still says "today"
    const startOfToday = wallToInstant(`${todayStr()}T00:00:00`, BUC);
    const at = o.doneToday ? Math.max(now() - o.done, startOfToday + 60000 * (1 + (n % 50))) : now() - o.done;
    t.status = "completed";
    t.completed = iso(at);
    t.updated = t.completed;
  }
  S.tasks.set(t.id, t);
  return t;
}
const HOURS = 3600000;
function buildTasks() {
  const lists = DEMO ? ["My Tasks", "Work", "Shopping", "Home"] : ["My Tasks", "Work", "Shopping"];
  const [my, work, shop, home] = lists.map((t, i) => addList(t, `list:fixed:${i}`));
  if (DEMO) {
    addTask(my, "Call the dentist", { due: dayPlus(0) });
    addTask(my, "Pay the electricity bill", { due: dayPlus(-1) });
    addTask(my, "Send the invoice", { due: dayPlus(0) });
    addTask(my, "Water the plants", { due: dayPlus(0) });
    addTask(my, "Plan the team lunch", { due: dayPlus(1) });
    addTask(my, "Buy a birthday gift", { due: dayPlus(2) });
    addTask(my, "Book a table for Saturday", { due: dayPlus(3) });
    addTask(my, "Renew the gym membership", { due: dayPlus(5) });
    addTask(my, "Back up the laptop", { due: dayPlus(7) });
    addTask(my, "Read two chapters");
    addTask(my, "Clean the kitchen");
    const trip = addTask(my, "Organise the weekend trip", { due: dayPlus(4) });
    addTask(my, "Book the hotel", { parent: trip.id });
    addTask(my, "Pack the bags", { parent: trip.id });
    addTask(my, "Reply to the landlord", { done: 2 * HOURS, doneToday: true });
    addTask(my, "Morning run", { done: 4 * HOURS, doneToday: true });
    addTask(my, "Submit the timesheet", { done: 3 * HOURS, doneToday: true });
    addTask(work, "Review the proposal", { due: dayPlus(0) });
    addTask(work, "Reply to the client", { due: dayPlus(-1) });
    addTask(work, "Prepare the demo", { due: dayPlus(1) });
    addTask(work, "Update the roadmap", { due: dayPlus(4) });
    addTask(work, "Write the retro notes");
    for (const [i, t] of ["Milk", "Bread", "Coffee beans", "Apples", "Olive oil"].entries()) addTask(shop, t, { due: i === 0 ? dayPlus(1) : undefined });
    addTask(home, "Fix the leaking tap", { due: dayPlus(2) });
    addTask(home, "Hang the new shelf");
    addTask(home, "Replace the hallway bulb");
    return;
  }
  // My Tasks: about 120 open tasks (two pages of 100), dates of every kind
  addTask(my, "Book a dentist appointment", { due: dayPlus(-7) });
  addTask(my, "Pay the electricity bill", { due: dayPlus(-3) });
  addTask(my, "Renew the library card", { due: dayPlus(-1) });
  addTask(my, "Send the monthly report", { due: dayPlus(0) });
  addTask(my, "Call mum", { due: dayPlus(0) });
  addTask(my, "Water the plants", { due: dayPlus(0) });
  addTask(my, "Prepare slides for Friday", { due: dayPlus(1) });
  addTask(my, "Buy a birthday gift", { due: dayPlus(1) });
  addTask(my, "Book train tickets", { due: dayPlus(7) });
  addTask(my, "Renew the car insurance", { due: dayPlus(9) });
  addTask(my, "Sort the photos from the trip");
  addTask(my, "Read the article about sleep", {
    notes: "https://example.com/articles/sleep\nNu uita să notezi ideile principale și să sună la birou.",
    links: [{ type: "email", description: "Re: Weekend plans", link: "https://example.com/mail/thread/weekend-plans" }],
  });
  addTask(my, "Take out the bins", { due: dayPlus(2), repeating: true });
  const trip = addTask(my, "Plan the weekend trip", { due: dayPlus(5), notes: "Ask Dan about the car." });
  addTask(my, "Book a hotel", { parent: trip.id });
  const pack = addTask(my, "Pack the bags", { parent: trip.id });
  addTask(my, "Charge the camera", { parent: pack.id });
  addTask(my, "Reply to Dana's message", { done: 2 * HOURS, doneToday: true });
  addTask(my, "Take the vitamins", { done: 4 * HOURS, doneToday: true });
  addTask(my, "Book the flights", { done: 2 * DAY });
  const chores = ["Sort the receipts", "Clean the balcony", "Update the contact list", "Return the parcel", "Wipe the shelves", "Charge the power bank", "Fold the laundry", "Check the tyre pressure", "Order printer ink", "Reply to the neighbour"];
  for (let i = 1; open(my) < 120; i++) {
    addTask(my, `${chores[i % chores.length]} (${i})`, { due: i % 5 === 0 ? dayPlus((i % 17) - 4) : undefined });
  }
  // Work
  addTask(work, "Reply to the vendor email", { due: dayPlus(-2) });
  addTask(work, "Review pull requests", { due: dayPlus(0) });
  addTask(work, "Prepare for the design review", { due: dayPlus(1) });
  addTask(work, "Write the quarterly summary", { due: dayPlus(3) });
  addTask(work, "Update the project roadmap");
  addTask(work, "Archive old tickets");
  const launch = addTask(work, "Launch checklist", { due: dayPlus(6) });
  addTask(work, "Check the release notes", { parent: launch.id });
  addTask(work, "Tell the support team", { parent: launch.id });
  addTask(work, "Submit the expense report", { done: 3 * HOURS, doneToday: true });
  addTask(work, "Old finished task", { done: 40 * DAY, hidden: true });
  // Shopping
  for (const [i, t] of ["Milk", "Bread", "Coffee beans", "Tomatoes", "Dish soap", "Printer paper"].entries()) addTask(shop, t, { due: i === 3 ? dayPlus(1) : undefined });
  addTask(shop, "Buy batteries", { done: 3 * DAY });
  addTask(shop, "Cancelled purchase", { deleted: true });
}
const open = (list) => [...S.tasks.values()].filter((t) => t.list === list.id && t.status === "needsAction" && !t.deleted).length;

// ---------------------------------------------------------------- Tasks logic
function taskJson(t) {
  const o = {
    kind: "tasks#task", id: t.id, etag: etagOf(t.updated + t.id + t.status), title: t.title, updated: t.updated,
    selfLink: `https://www.googleapis.com/tasks/v1/lists/${t.list}/tasks/${t.id}`,
  };
  if (t.parent) o.parent = t.parent;
  o.position = t.position.toString().padStart(20, "0");
  if (t.notes) o.notes = t.notes;
  o.status = t.status;
  if (t.due) o.due = t.due;
  if (t.completed) o.completed = t.completed;
  if (t.deleted) o.deleted = true;
  if (t.hidden) o.hidden = true;
  o.links = t.links ?? [];
  o.webViewLink = `https://tasks.google.com/task/${t.id}`;
  return o;
}
const listJson = (l) => ({ kind: "tasks#taskList", id: l.id, etag: etagOf(l.updated + l.id + l.title), title: l.title, updated: l.updated, selfLink: `https://www.googleapis.com/tasks/v1/users/@me/lists/${l.id}` });
function getList(id) {
  const l = id === "@default" ? S.lists[0] : S.lists.find((x) => x.id === id);
  if (!l) throw notFound();
  return l;
}
function getTask(list, id) {
  const t = S.tasks.get(id);
  if (!t || t.list !== list.id) throw notFound();
  return t;
}
// Position order, children right after their parent.
function ordered(listId) {
  const all = [...S.tasks.values()].filter((t) => t.list === listId);
  const ids = new Set(all.map((t) => t.id));
  const by = (a, b) => (a.position < b.position ? -1 : a.position > b.position ? 1 : 0);
  const kids = new Map();
  for (const t of all) if (t.parent && ids.has(t.parent)) (kids.get(t.parent) ?? kids.set(t.parent, []).get(t.parent)).push(t);
  const out = [];
  const walk = (t) => { out.push(t); for (const c of (kids.get(t.id) ?? []).sort(by)) walk(c); };
  for (const t of all.filter((t) => !t.parent || !ids.has(t.parent)).sort(by)) walk(t);
  return out;
}
function normDue(v) {
  if (typeof v !== "string") throw invalid();
  const d = v.slice(0, 10); // the time of day is dropped, as Google does
  if (!validDay(d)) throw invalid("Invalid Value");
  return `${d}T00:00:00.000Z`;
}
function applyFields(t, b) {
  if (b === null || typeof b !== "object" || Array.isArray(b)) throw invalid();
  if ("title" in b) {
    if (typeof b.title !== "string" || b.title.length > 1024) throw invalid();
    t.title = b.title;
  }
  if ("notes" in b) {
    if (b.notes !== null && typeof b.notes !== "string") throw invalid();
    if ((b.notes ?? "").length > 8192) throw invalid();
    t.notes = b.notes ?? "";
  }
  if ("due" in b) t.due = b.due === null ? null : normDue(b.due);
  if ("status" in b) {
    if (b.status !== "needsAction" && b.status !== "completed") throw invalid();
    if (b.status === "completed") {
      t.status = "completed";
      t.completed = iso(now());
    } else {
      t.status = "needsAction";
      t.completed = null;
    }
  }
  if ("completed" in b) {
    if (b.completed === null) t.completed = null;
    else {
      const ms = parseRfc3339(b.completed);
      if (Number.isNaN(ms)) throw invalid();
      t.completed = iso(ms);
    }
  }
  t.updated = iso(now());
}
function siblings(listId, parent, exclude) {
  return ordered(listId).filter((t) => (t.parent ?? null) === (parent ?? null) && t.id !== exclude);
}
function positionAfter(listId, parent, previous, exclude) {
  const sibs = siblings(listId, parent, exclude);
  if (!previous) return sibs.length ? sibs[0].position - 10n ** 6n : POS0;
  const i = sibs.findIndex((t) => t.id === previous);
  if (i < 0) throw invalid();
  const p = sibs[i].position;
  const next = sibs[i + 1];
  if (!next) return p + 10n ** 6n;
  const mid = (p + next.position) / 2n;
  return mid > p ? mid : p + 1n;
}
function descendants(t) {
  const out = [];
  for (const c of S.tasks.values()) if (c.parent === t.id && c.list === t.list) out.push(c, ...descendants(c));
  return out;
}
function boolParam(q, name, def) {
  if (!q.has(name)) return def;
  const v = q.get(name);
  if (v !== "true" && v !== "false") throw invalid(`Invalid value for: ${name}`);
  return v === "true";
}
function pageOf(items, q, { def, max }) {
  let size = def;
  if (q.has("maxResults")) {
    size = Number(q.get("maxResults"));
    if (!Number.isInteger(size) || size < 1 || size > max) throw invalid("Invalid value for: maxResults");
  }
  let offset = 0;
  let extra = {};
  if (q.get("pageToken")) {
    try {
      const j = JSON.parse(Buffer.from(q.get("pageToken"), "base64url").toString());
      if (!Number.isInteger(j.o) || j.o < 0) throw new Error("bad");
      offset = j.o;
      extra = j;
    } catch {
      throw invalid("Invalid value for: pageToken");
    }
  }
  const slice = items.slice(offset, offset + size);
  const more = offset + size < items.length;
  return { slice, more, extra, token: (o) => b64url(JSON.stringify({ ...o, o: offset + size })) };
}

function tasksApi(method, segs, q, body, grant) {
  const needRead = () => needScope(grant, TASKS_R);
  const needWrite = () => needScope(grant, TASKS_RW);
  // task lists
  if (segs[0] === "users" && segs[1] === "@me" && segs[2] === "lists") {
    if (segs.length === 3 && method === "GET") {
      needRead();
      const pg = pageOf(S.lists, q, { def: 20, max: 100 });
      const o = { kind: "tasks#taskLists", etag: etagOf("lists" + S.lists.length), items: pg.slice.map(listJson) };
      if (pg.more) o.nextPageToken = pg.token({});
      return [200, o];
    }
    if (segs.length === 3 && method === "POST") {
      needWrite();
      if (typeof body?.title !== "string") throw invalid();
      const l = addList(body.title);
      l.updated = iso(now());
      return [200, listJson(l)];
    }
    if (segs.length === 4) {
      if (method === "GET") { needRead(); return [200, listJson(getList(segs[3]))]; }
      needWrite();
      const l = getList(segs[3]);
      if (method === "PATCH" || method === "PUT") {
        if (typeof body?.title !== "string") throw invalid();
        l.title = body.title;
        l.updated = iso(now());
        return [200, listJson(l)];
      }
      if (method === "DELETE") {
        S.lists = S.lists.filter((x) => x !== l);
        for (const t of [...S.tasks.values()]) if (t.list === l.id) S.tasks.delete(t.id);
        return [204];
      }
    }
    throw notFound();
  }
  if (segs[0] !== "lists" || segs.length < 3) throw notFound();
  const list = getList(segs[1]);
  if (segs.length === 3 && segs[2] === "clear" && method === "POST") {
    needWrite();
    for (const t of S.tasks.values()) if (t.list === list.id && t.status === "completed" && !t.deleted && !t.hidden) { t.hidden = true; t.updated = iso(now()); }
    return [204];
  }
  if (segs[2] !== "tasks") throw notFound();
  if (segs.length === 3 && method === "GET") {
    needRead();
    const showCompleted = boolParam(q, "showCompleted", true);
    const showHidden = boolParam(q, "showHidden", false);
    const showDeleted = boolParam(q, "showDeleted", false);
    const ts = (name) => {
      if (!q.has(name)) return null;
      const ms = parseRfc3339(q.get(name));
      if (Number.isNaN(ms)) throw invalid(`Invalid value for: Invalid format: "${q.get(name)}"`);
      return ms;
    };
    const updatedMin = ts("updatedMin"), completedMin = ts("completedMin"), completedMax = ts("completedMax"), dueMin = ts("dueMin"), dueMax = ts("dueMax");
    let items = ordered(list.id).filter((t) => {
      if (t.deleted && !showDeleted) return false;
      if (t.status === "completed" && !showCompleted) return false;
      if (t.hidden && !showHidden) return false;
      if (updatedMin !== null && Date.parse(t.updated) < updatedMin) return false;
      if (completedMin !== null || completedMax !== null) {
        if (!t.completed) return false;
        const c = Date.parse(t.completed);
        if ((completedMin !== null && c < completedMin) || (completedMax !== null && c > completedMax)) return false;
      }
      if (dueMin !== null || dueMax !== null) {
        if (!t.due) return false;
        const d = Date.parse(t.due);
        if ((dueMin !== null && d < dueMin) || (dueMax !== null && d > dueMax)) return false;
      }
      return true;
    });
    const pg = pageOf(items, q, { def: 20, max: 100 });
    const o = { kind: "tasks#tasks", etag: etagOf(`tasks${list.id}${items.length}`) };
    if (pg.slice.length) o.items = pg.slice.map(taskJson);
    if (pg.more) o.nextPageToken = pg.token({});
    return [200, o];
  }
  if (segs.length === 3 && method === "POST") {
    needWrite();
    const t = addTask(list, "");
    S.tasks.delete(t.id);
    try {
      const parent = q.get("parent") ?? body?.parent ?? null;
      if (parent && !S.tasks.has(parent)) throw notFound();
      if (parent && S.tasks.get(parent).list !== list.id) throw invalid();
      t.parent = parent;
      applyFields(t, { ...(body ?? {}), parent: undefined });
      t.position = positionAfter(list.id, parent, q.get("previous"), null);
    } finally { /* nothing was stored yet */ }
    t.updated = iso(now());
    S.tasks.set(t.id, t);
    return [200, taskJson(t)];
  }
  if (segs.length >= 4) {
    const t = getTask(list, segs[3]);
    if (segs.length === 4) {
      if (method === "GET") { needRead(); return [200, taskJson(t)]; }
      needWrite();
      if (method === "PATCH" || method === "PUT") {
        if (t.deleted) throw notFound();
        const copy = { ...t };
        applyFields(copy, body);
        Object.assign(t, copy);
        return [200, taskJson(t)];
      }
      if (method === "DELETE") {
        for (const x of [t, ...descendants(t)]) { x.deleted = true; x.updated = iso(now()); }
        return [204];
      }
    }
    if (segs.length === 5 && segs[4] === "move" && method === "POST") {
      needWrite();
      if (t.deleted) throw notFound();
      const dest = q.get("destinationTasklist") ? getList(q.get("destinationTasklist")) : list;
      if (dest.id !== list.id && t.repeating) throw invalid("Cannot move a repeating task to another task list.");
      const parent = q.get("parent") ?? null;
      const kids = descendants(t);
      if (parent) {
        const p = S.tasks.get(parent);
        if (!p || p.list !== dest.id) throw notFound();
        if (p === t || kids.includes(p)) throw invalid();
      }
      const pos = positionAfter(dest.id, parent, q.get("previous"), t.id);
      const stamp = iso(now());
      for (const x of [t, ...kids]) { x.list = dest.id; x.updated = stamp; }
      t.parent = parent;
      t.position = pos;
      return [200, taskJson(t)];
    }
  }
  throw notFound();
}

// ---------------------------------------------------------------- Calendar data
const CAL_BASE = {
  [PRIMARY]: { summary: "Personal", timeZone: BUC, backgroundColor: "#9fe1e7", foregroundColor: "#000000", accessRole: "owner", primary: true },
  [WORK]: { summary: "Work Test Calendar", summaryOverride: "Work", timeZone: BUC, backgroundColor: "#f83a22", foregroundColor: "#000000", accessRole: "owner", dataOwner: PRIMARY },
  [HOLIDAYS]: { summary: "Holidays in Romania", timeZone: "Europe/Bucharest", backgroundColor: "#16a765", foregroundColor: "#000000", accessRole: "reader" },
  [TEAM]: { summary: "Team (shared)", timeZone: BUC, backgroundColor: "#fad165", foregroundColor: "#000000", accessRole: "owner", dataOwner: COLLEAGUE },
  [BUSY]: { summary: "Colleague (free/busy)", timeZone: "Europe/London", backgroundColor: "#a47ae2", foregroundColor: "#000000", accessRole: "freeBusyReader" },
};
function addCal(id, o) {
  const c = { id, selected: true, hidden: false, deleted: false, ver: S.ver, updated: iso(now() - 30 * DAY), ...o };
  S.cals.push(c);
  return c;
}
const calById = (id) => S.cals.find((c) => c.id === (id === "primary" ? S.cals.find((x) => x.primary)?.id : id) && !c.deleted);
const ME = (status = "accepted") => ({ email: PRIMARY, self: true, responseStatus: status });
let evSeq = 0;
// Times: `s`/`e` are wall times (YYYY-MM-DDTHH:MM:SS) in `tz`; all-day: `s`/`e` are dates (e exclusive).
function addEvent(calId, o) {
  const cal = S.cals.find((c) => c.id === calId);
  const id = o.id ?? eid(`${calId}:${evSeq++}`);
  const tz = o.tz ?? cal.timeZone;
  const ev = {
    id, cal: calId, status: o.status ?? "confirmed", summary: o.summary, description: o.description, location: o.location,
    allDay: !!o.allDay, tz, rrule: o.rrule ?? null, exceptions: new Map(), attendees: o.attendees, organizer: o.organizer, creator: o.creator, eventType: o.eventType ?? "default",
    transparency: o.transparency, iCalUID: o.iCalUID ?? `${id}@google.com`, created: iso(now() - 20 * DAY), updated: iso(now() - 3 * DAY), ver: S.ver,
  };
  if (ev.allDay) { ev.startDay = o.s; ev.endDay = o.e ?? dayStr(dayNum(o.s) + 1); }
  else { ev.startMs = o.startMs ?? wallToInstant(o.s, tz); ev.endMs = o.endMs ?? wallToInstant(o.e, tz); }
  S.events.push(ev);
  return ev;
}
// Events added in milestone 15 (both modes): organiser/creator, guests, a repeating own event, an own
// all-day event, plain own events, and two on the shared (not owned) Team calendar.
function addM15Events() {
  const SAM = { email: "sam@example.com", displayName: "Sam Example" };
  addEvent(PRIMARY, {
    summary: "Design sync", s: wallAt(1, 10), e: wallAt(1, 10, 45), organizer: { ...SAM, self: false }, creator: { ...SAM, self: false },
    attendees: [{ ...SAM, organizer: true, responseStatus: "accepted" }, ME("accepted"), { email: "alex@example.com", responseStatus: "needsAction" }],
  });
  addEvent(PRIMARY, {
    summary: "Planning chat with Alex", s: wallAt(2, 15), e: wallAt(2, 15, 30),
    attendees: [{ email: PRIMARY, organizer: true, self: true, responseStatus: "accepted" }, { email: "alex@example.com", responseStatus: "needsAction" }],
  });
  addEvent(PRIMARY, { id: eid("series:own-weekly"), summary: "Weekly review", s: wallAt(-14, 17), e: wallAt(-14, 17, 30), rrule: "RRULE:FREQ=WEEKLY" });
  addEvent(PRIMARY, { summary: "Day off", allDay: true, s: dayPlus(4), transparency: "transparent" });
  addEvent(PRIMARY, { summary: "Focus block", s: wallAt(0, 10), e: wallAt(0, 11) });
  addEvent(PRIMARY, { summary: "Call with Dana", s: wallAt(1, 14), e: wallAt(1, 14, 30) });
  addEvent(PRIMARY, { summary: "Pick up the parcel", s: wallAt(3, 12), e: wallAt(3, 12, 30) });
  const colleague = { email: COLLEAGUE, displayName: "Colleague", self: false };
  addEvent(TEAM, { summary: "Team retro", s: wallAt(1, 15), e: wallAt(1, 16), creator: colleague });
  addEvent(TEAM, { summary: "Team offsite", allDay: true, s: dayPlus(6), e: dayPlus(7), creator: colleague });
}
function buildCalendars() {
  for (const [id, base] of Object.entries(CAL_BASE)) if (!DEMO || id !== BUSY) addCal(id, base);
  const change = dstChangeDay(BUC);
  if (DEMO) {
    addEvent(PRIMARY, { summary: "Dentist appointment", s: wallAt(0, 15), e: wallAt(0, 16), location: "Dental clinic" });
    addEvent(PRIMARY, { summary: "Lunch with Maria", s: wallAt(1, 13), e: wallAt(1, 14), location: "Cafe Central" });
    addEvent(PRIMARY, { summary: "Yoga class", s: wallAt(2, 18, 30), e: wallAt(2, 19, 30) });
    addEvent(PRIMARY, { summary: "Dan's birthday", allDay: true, s: dayPlus(3), transparency: "transparent" });
    addEvent(PRIMARY, { summary: "Dinner with friends", s: wallAt(4, 20), e: wallAt(4, 22) });
    const standupStart = dayNum(dayPlus(-14));
    addEvent(WORK, { summary: "Team stand-up", s: `${dayStr(mondayOf(standupStart))}T09:30:00`, e: `${dayStr(mondayOf(standupStart))}T09:45:00`, rrule: "RRULE:FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR" });
    addEvent(WORK, { summary: "Project review", s: wallAt(1, 11), e: wallAt(1, 12), attendees: [ME(), { email: "alex@example.com", responseStatus: "accepted" }] });
    addEvent(WORK, { summary: "Sprint planning", s: wallAt(2, 10), e: wallAt(2, 11, 30) });
    addEvent(WORK, { summary: "1:1 with Sam", s: wallAt(3, 16), e: wallAt(3, 16, 30) });
    addEvent(HOLIDAYS, { summary: "Local holiday", allDay: true, s: dayPlus(5), transparency: "transparent" });
    addM15Events();
    return;
  }
  addEvent(PRIMARY, { summary: "Dentist appointment", s: wallAt(0, 15), e: wallAt(0, 16), location: "Dental clinic, 12 Example Street" });
  addEvent(PRIMARY, { summary: "Lunch with Maria", s: wallAt(1, 13), e: wallAt(1, 14), attendees: [ME(), { email: "maria@example.com", responseStatus: "accepted" }] });
  addEvent(PRIMARY, { summary: "Mum's birthday", allDay: true, s: dayPlus(0), transparency: "transparent" });
  addEvent(WORK, { summary: "Conference in Cluj", allDay: true, s: dayPlus(2), e: dayPlus(5), location: "Cluj-Napoca" });
  // weekly (Monday and Thursday) series, started three weeks before the nearest daylight-saving change
  const startDn = mondayOf(dayNum(change) - 21);
  addEvent(WORK, { id: eid("series:weekly"), summary: "Weekly planning", s: `${dayStr(startDn)}T09:00:00`, e: `${dayStr(startDn)}T09:30:00`, rrule: "RRULE:FREQ=WEEKLY;BYDAY=MO,TH" });
  // daily series with a cancelled (EXDATE) and a moved instance
  const walk = addEvent(PRIMARY, { id: eid("series:walk"), summary: "Morning walk", s: wallAt(-10, 7, 30), e: wallAt(-10, 8), rrule: `RRULE:FREQ=DAILY;UNTIL=${dayPlus(20).replaceAll("-", "")}T200000Z` });
  const stampOf = (k, h, m) => stampUtc(wallToInstant(wallAt(k, h, m), BUC));
  walk.exceptions.set(stampOf(2, 7, 30), { cancelled: true, ver: 0, updated: iso(now() - DAY) });
  walk.exceptions.set(stampOf(3, 7, 30), { startMs: wallToInstant(wallAt(3, 8, 15), BUC), endMs: wallToInstant(wallAt(3, 8, 45), BUC), ver: 0, updated: iso(now() - DAY) });
  // New York
  addEvent(WORK, { summary: "Call with the New York team", tz: "America/New_York", s: wallAt(1, 9), e: wallAt(1, 10) });
  // crossing midnight
  addEvent(PRIMARY, { summary: "Late movie night", s: wallAt(3, 23), e: wallAt(4, 1, 30) });
  // declined by the user (the app filters it, the mock keeps it)
  addEvent(WORK, { summary: "Budget review", s: wallAt(1, 11), e: wallAt(1, 12), attendees: [ME("declined"), { email: "boss@example.com", organizer: true, responseStatus: "accepted" }] });
  // tentative
  addEvent(PRIMARY, { summary: "Coffee with Alex", status: "tentative", s: wallAt(2, 17), e: wallAt(2, 18) });
  // cancelled
  addEvent(WORK, { summary: "Cancelled workshop", status: "cancelled", s: wallAt(2, 14), e: wallAt(2, 16) });
  // working location
  addEvent(PRIMARY, { summary: "Home", eventType: "workingLocation", allDay: true, s: dayPlus(0), transparency: "transparent" });
  // HTML description and a link
  addEvent(WORK, {
    summary: "Release review", s: wallAt(2, 14), e: wallAt(2, 15), location: "Room 4, Main Office",
    description: '<p>Agenda:</p><ul><li>Check the <a href="https://example.com/release-notes">release notes</a></li><li>Plan &amp; owners</li></ul>Bring notes<br>Thanks',
  });
  // no title
  addEvent(PRIMARY, { s: wallAt(4, 12), e: wallAt(4, 12, 30) });
  // the same event on two calendars
  const uid = "quarterly-planning-001@example.com";
  addEvent(PRIMARY, { summary: "Quarterly planning", s: wallAt(1, 16, 30), e: wallAt(1, 17, 30), iCalUID: uid, attendees: [ME(), { email: "team@example.com", responseStatus: "accepted" }] });
  addEvent(WORK, { summary: "Quarterly planning", s: wallAt(1, 16, 30), e: wallAt(1, 17, 30), iCalUID: uid, attendees: [ME(), { email: "team@example.com", responseStatus: "accepted" }] });
  // holidays: all-day only
  addEvent(HOLIDAYS, { summary: "Local holiday", allDay: true, s: dayPlus(3), transparency: "transparent" });
  addEvent(HOLIDAYS, { summary: "Spring fair day", allDay: true, s: dayPlus(20), transparency: "transparent" });
  addM15Events();
}

// ---------------------------------------------------------------- Calendar logic
function calJson(c) {
  const o = {
    kind: "calendar#calendarListEntry", etag: `"${Date.parse(c.updated) * 1000}"`, id: c.id, summary: c.summary,
    ...(c.summaryOverride ? { summaryOverride: c.summaryOverride } : {}), timeZone: c.timeZone, colorId: "9",
    backgroundColor: c.backgroundColor, foregroundColor: c.foregroundColor, selected: c.selected,
    accessRole: c.accessRole, defaultReminders: [],
  };
  if (c.hidden) o.hidden = true;
  if (c.primary) o.primary = true;
  if (c.dataOwner) o.dataOwner = c.dataOwner;
  if (c.accessRole === "owner") o.conferenceProperties = { allowedConferenceSolutionTypes: ["hangoutsMeet"] };
  return o;
}
function parseRrule(s) {
  const r = { freq: "DAILY", interval: 1, byday: null, count: null, until: null };
  for (const part of s.replace(/^RRULE:/, "").split(";")) {
    const [k, v] = part.split("=");
    if (k === "FREQ") r.freq = v;
    else if (k === "INTERVAL") r.interval = Math.max(1, Number(v));
    else if (k === "COUNT") r.count = Number(v);
    else if (k === "UNTIL") r.until = v;
    else if (k === "BYDAY") r.byday = v.split(",").map((d) => ["SU", "MO", "TU", "WE", "TH", "FR", "SA"].indexOf(d.slice(-2)));
  }
  return r;
}
// A view is one thing a client can see: a single event, a series master or one instance.
function viewOf(ev) {
  return { ev, id: ev.id, status: ev.status, summary: ev.summary, description: ev.description, location: ev.location, attendees: ev.attendees, updated: ev.updated, ver: ev.ver, instance: false, allDay: ev.allDay, tz: ev.tz, startMs: ev.startMs, endMs: ev.endMs, startDay: ev.startDay, endDay: ev.endDay };
}
function bounds(v) {
  return v.allDay
    ? [wallToInstant(`${v.startDay}T00:00:00`, v.tz), wallToInstant(`${v.endDay}T00:00:00`, v.tz)]
    : [v.startMs, v.endMs];
}
const startOfView = (v) => bounds(v)[0];
function expand(ev, limitMs) {
  const r = parseRrule(ev.rrule);
  const sdn = ev.allDay ? dayNum(ev.startDay) : dayNum(wallOf(ev.startMs, ev.tz).slice(0, 10));
  const clock = ev.allDay ? null : wallOf(ev.startMs, ev.tz).slice(10);
  const dur = ev.allDay ? dayNum(ev.endDay) - dayNum(ev.startDay) : ev.endMs - ev.startMs;
  const byday = r.byday ?? [dow(sdn)];
  const until = r.until ? (r.until.length === 8 ? { day: dayNum(`${r.until.slice(0, 4)}-${r.until.slice(4, 6)}-${r.until.slice(6, 8)}`) } : { ms: Date.parse(`${r.until.slice(0, 4)}-${r.until.slice(4, 6)}-${r.until.slice(6, 8)}T${r.until.slice(9, 11)}:${r.until.slice(11, 13)}:${r.until.slice(13, 15)}Z`) }) : null;
  const out = [];
  let count = 0;
  const limitDn = Math.floor(limitMs / DAY) + 1;
  for (let dn = sdn; dn <= limitDn && out.length < 20000; dn++) {
    if (r.freq === "DAILY") { if ((dn - sdn) % r.interval !== 0) continue; }
    else if (r.freq === "WEEKLY") {
      if (!byday.includes(dow(dn))) continue;
      if (Math.floor((mondayOf(dn) - mondayOf(sdn)) / 7) % r.interval !== 0) continue;
    } else break;
    const orig = ev.allDay ? null : wallToInstant(`${dayStr(dn)}${clock}`, ev.tz);
    if (until && (until.day !== undefined ? dn > until.day : orig > until.ms)) break;
    if (r.count !== null && count >= r.count) break;
    count++;
    if ((orig ?? dn * DAY) > limitMs) break;
    const stamp = ev.allDay ? dayStr(dn).replaceAll("-", "") : stampUtc(orig);
    const v = { ...viewOf(ev), id: `${ev.id}_${stamp}`, instance: true, stamp, recurringEventId: ev.id, ver: ev.ver };
    v.originalStartTime = ev.allDay ? { date: dayStr(dn) } : { dateTime: withOffset(orig, ev.tz), timeZone: ev.tz };
    if (ev.allDay) { v.startDay = dayStr(dn); v.endDay = dayStr(dn + dur); } else { v.startMs = orig; v.endMs = orig + dur; }
    const x = ev.exceptions.get(stamp);
    if (x) {
      v.exception = x;
      v.ver = x.ver;
      v.updated = x.updated;
      if (x.cancelled) v.status = "cancelled";
      for (const k of ["summary", "description", "location", "attendees"]) if (x[k] !== undefined) v[k] = x[k];
      if (ev.allDay && x.startDay) { v.startDay = x.startDay; v.endDay = x.endDay; }
      if (!ev.allDay && x.startMs !== undefined) { v.startMs = x.startMs; v.endMs = x.endMs; }
    }
    out.push(v);
  }
  return out;
}
function whenJson(v, which) {
  if (v.allDay) return { date: which === "start" ? v.startDay : v.endDay };
  const ms = which === "start" ? v.startMs : v.endMs;
  return { dateTime: withOffset(ms, v.tz), timeZone: v.tz };
}
function eventJson(v) {
  const ev = v.ev;
  const etag = `"${Date.parse(v.updated) * 1000 + (v.ver % 1000)}"`;
  if (v.status === "cancelled") {
    return { kind: "calendar#event", etag, id: v.id, status: "cancelled", ...(v.instance ? { recurringEventId: ev.id, originalStartTime: v.originalStartTime } : {}) };
  }
  const cal = S.cals.find((c) => c.id === ev.cal);
  const o = {
    kind: "calendar#event", etag, id: v.id, status: v.status,
    htmlLink: `https://www.google.com/calendar/event?eid=${b64url(`${v.id} ${ev.cal}`).replace(/=+$/, "")}`,
    created: ev.created, updated: v.updated,
  };
  if (v.summary !== undefined) o.summary = v.summary;
  if (v.description !== undefined) o.description = v.description;
  if (v.location !== undefined) o.location = v.location;
  o.creator = ev.creator ? { ...ev.creator } : { email: PRIMARY, self: true };
  o.organizer = ev.organizer ? { ...ev.organizer } : ev.cal === PRIMARY ? { email: PRIMARY, self: true } : { email: ev.cal, displayName: cal?.summary, self: ev.cal === WORK || ev.cal === TEAM };
  o.start = whenJson(v, "start");
  o.end = whenJson(v, "end");
  if (v.instance) { o.recurringEventId = ev.id; o.originalStartTime = v.originalStartTime; }
  else if (ev.rrule) o.recurrence = [ev.rrule];
  if (ev.transparency) o.transparency = ev.transparency;
  o.iCalUID = ev.iCalUID;
  o.sequence = 0;
  if (v.attendees) o.attendees = v.attendees.map((a) => ({ ...a }));
  if (ev.eventType === "workingLocation") o.workingLocationProperties = { type: "homeOffice", homeOffice: {} };
  o.reminders = { useDefault: true };
  o.eventType = ev.eventType;
  return o;
}
function newToken(kind, calId) {
  return b64url(JSON.stringify({ k: kind, c: calId, v: S.ver, n: rnd(6) }));
}
function checkToken(tok, kind, calId) {
  let j;
  try { j = JSON.parse(Buffer.from(tok, "base64url").toString()); } catch { j = null; }
  if (!j || j.k !== kind || j.c !== calId || !Number.isInteger(j.v)) throw invalid("Invalid sync token value.");
  if (j.v <= S.expiredUpTo) {
    throw gErr(410, "fullSyncRequired", "Sync token is no longer valid, a full sync is required.", { shortMessage: "Sync token is no longer valid, a full sync is required." });
  }
  return j.v;
}
const SYNC_CONFLICT = "Sync token cannot be used with other query parameters.";

function calendarListApi(q) {
  const showDeleted = boolParam(q, "showDeleted", false);
  const showHidden = boolParam(q, "showHidden", false);
  const sync = q.get("syncToken");
  if (sync !== null && q.has("minAccessRole")) throw invalid(SYNC_CONFLICT);
  const since = sync !== null ? checkToken(sync, "cl", "") : null;
  let items = S.cals.filter((c) => (since !== null ? c.ver > since : true) && (since !== null || showDeleted || !c.deleted) && (since !== null || showHidden || !c.hidden || c.deleted));
  if (q.has("minAccessRole")) {
    const rank = { freeBusyReader: 0, reader: 1, writer: 2, owner: 3 };
    const min = rank[q.get("minAccessRole")];
    if (min === undefined) throw invalid("Invalid value for: minAccessRole");
    items = items.filter((c) => rank[c.accessRole] >= min);
  }
  const pg = pageOf(items, q, { def: 100, max: 250 });
  const snap = pg.extra.s ?? S.ver;
  const o = { kind: "calendar#calendarList", etag: etagOf(`cl${S.ver}`), items: pg.slice.map((c) => (c.deleted ? { kind: "calendar#calendarListEntry", etag: `"${Date.parse(c.updated) * 1000}"`, id: c.id, deleted: true } : calJson(c))) };
  if (pg.more) o.nextPageToken = pg.token({ s: snap });
  else o.nextSyncToken = b64url(JSON.stringify({ k: "cl", c: "", v: snap, n: rnd(6) }));
  return o;
}

function eventsApi(cal, q) {
  if (cal.accessRole === "freeBusyReader") throw gErr(403, "forbidden", "Forbidden", { shortMessage: "Forbidden" });
  const singleEvents = boolParam(q, "singleEvents", false);
  const showDeleted = boolParam(q, "showDeleted", false);
  const sync = q.get("syncToken");
  const orderBy = q.get("orderBy");
  if (sync !== null) for (const k of ["timeMin", "timeMax", "orderBy", "q", "updatedMin"]) if (q.has(k)) throw invalid(SYNC_CONFLICT);
  const since = sync !== null ? checkToken(sync, "ev", cal.id) : null;
  if (orderBy !== null && orderBy !== "startTime" && orderBy !== "updated") throw invalid("Invalid value for: orderBy");
  if (orderBy === "startTime" && !singleEvents) throw invalid("The requested ordering is not available for the particular query.");
  const tm = (name) => {
    if (!q.has(name)) return null;
    const ms = parseRfc3339(q.get(name));
    if (Number.isNaN(ms)) throw invalid("Bad Request");
    return ms;
  };
  const timeMin = tm("timeMin"), timeMax = tm("timeMax"), updatedMin = tm("updatedMin");
  const text = q.get("q")?.toLowerCase() ?? null;
  let size = 250;
  if (q.has("maxResults")) {
    size = Number(q.get("maxResults"));
    if (!Number.isInteger(size) || size < 1 || size > 2500) throw invalid("Invalid value for: maxResults");
  }
  const limit = timeMax !== null ? timeMax + 2 * DAY : now() + 400 * DAY;
  const evs = S.events.filter((e) => e.cal === cal.id);
  let views = [];
  if (since !== null) {
    for (const ev of evs) {
      if (!ev.rrule) { if (ev.ver > since) views.push(viewOf(ev)); continue; }
      if (singleEvents) {
        if (ev.ver > since) views.push(...(ev.status === "cancelled" ? [viewOf(ev)] : expand(ev, now() + 400 * DAY)));
        else views.push(...expand(ev, now() + 400 * DAY).filter((v) => v.exception && v.exception.ver > since));
      } else {
        if (ev.ver > since) views.push(viewOf(ev));
        views.push(...expand(ev, now() + 400 * DAY).filter((v) => v.exception && v.exception.ver > since));
      }
    }
  } else {
    for (const ev of evs) {
      const inWindow = (v) => {
        if (timeMin === null && timeMax === null) return true;
        const [s, e] = bounds(v);
        return (timeMin === null || e > timeMin) && (timeMax === null || s < timeMax);
      };
      if (!ev.rrule) { if (inWindow(viewOf(ev))) views.push(viewOf(ev)); continue; }
      const inst = expand(ev, limit);
      if (singleEvents) views.push(...inst.filter(inWindow));
      else {
        if (ev.status !== "cancelled" && inst.some((v) => v.status !== "cancelled" && inWindow(v))) views.push(viewOf(ev));
        else if (ev.status === "cancelled") views.push(viewOf(ev));
        views.push(...inst.filter((v) => v.exception && inWindow(v)));
      }
    }
    if (!showDeleted) views = views.filter((v) => v.status !== "cancelled");
    if (updatedMin !== null) views = views.filter((v) => Date.parse(v.updated) >= updatedMin);
    if (text) views = views.filter((v) => [v.summary, v.description, v.location].some((s) => s?.toLowerCase().includes(text)));
  }
  if (since !== null && !showDeleted && q.get("showDeleted") === "false") views = views.filter((v) => v.status !== "cancelled");
  if (orderBy === "startTime") views.sort((a, b) => startOfView(a) - startOfView(b) || (a.id < b.id ? -1 : 1));
  else if (orderBy === "updated") views.sort((a, b) => Date.parse(a.updated) - Date.parse(b.updated));
  let offset = 0;
  let snap = S.ver;
  if (q.get("pageToken")) {
    try {
      const j = JSON.parse(Buffer.from(q.get("pageToken"), "base64url").toString());
      if (!Number.isInteger(j.o) || j.o < 0) throw new Error("bad");
      offset = j.o;
      snap = j.s ?? snap;
    } catch { throw invalid("Invalid value for: pageToken"); }
  }
  const slice = views.slice(offset, offset + size);
  const o = {
    kind: "calendar#events", etag: etagOf(`ev${cal.id}${S.ver}`), summary: cal.summary, updated: iso(now()), timeZone: cal.timeZone,
    accessRole: cal.accessRole, defaultReminders: [],
  };
  if (offset + size < views.length) o.nextPageToken = b64url(JSON.stringify({ o: offset + size, s: snap }));
  else o.nextSyncToken = b64url(JSON.stringify({ k: "ev", c: cal.id, v: snap, n: rnd(6) }));
  o.items = slice.map(eventJson);
  return o;
}

function findEvent(calId, id) {
  const ev = S.events.find((e) => e.cal === calId && e.id === id);
  if (ev) return { ev, view: viewOf(ev) };
  const m = /^(.+)_(\d{8}(?:T\d{6}Z)?)$/.exec(id);
  if (m) {
    const base = S.events.find((e) => e.cal === calId && e.id === m[1] && e.rrule);
    if (base) {
      const v = expand(base, now() + 400 * DAY).find((x) => x.id === id);
      if (v) return { ev: base, view: v, stamp: m[2] };
    }
  }
  return null;
}
// ---- Calendar writes
const isOwned = (c) => !!c.primary || (c.accessRole === "owner" && c.dataOwner === PRIMARY);
const noWriter = () => gErr(403, "forbidden", "You need to have writer access to this calendar.");
const goneErr = () => gErr(410, "deleted", "Resource has been deleted");
function parseWhen(w, which, tzDefault) {
  const bad = () => gErr(400, "invalid", `Invalid ${which} time.`);
  if (w === null || typeof w !== "object" || Array.isArray(w)) throw bad();
  const hasDate = w.date !== undefined && w.date !== null;
  const hasDt = w.dateTime !== undefined && w.dateTime !== null;
  if (hasDate === hasDt) throw bad();
  if (hasDate) {
    if (typeof w.date !== "string" || !validDay(w.date)) throw bad();
    return { allDay: true, day: w.date };
  }
  const tz = w.timeZone ?? tzDefault;
  if (typeof w.dateTime !== "string" || typeof tz !== "string") throw bad();
  try { new Intl.DateTimeFormat("en-US", { timeZone: tz }); } catch { throw bad(); }
  let ms = parseRfc3339(w.dateTime);
  if (Number.isNaN(ms) && w.timeZone != null) {
    const m = /^(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2})$/.exec(w.dateTime);
    if (m && !Number.isNaN(Date.parse(`${m[1]}Z`))) ms = wallToInstant(m[1], tz);
  }
  if (Number.isNaN(ms)) throw bad();
  return { allDay: false, ms, tz };
}
// start/end objects -> {allDay, startDay,endDay | startMs,endMs, tz}
function resolveTimes(sw, ew, tzDefault) {
  const s = parseWhen(sw, "start", tzDefault);
  const e = parseWhen(ew, "end", s.tz ?? tzDefault);
  if (s.allDay !== e.allDay) throw gErr(400, "invalid", "Invalid start time.");
  const empty = () => gErr(400, "timeRangeEmpty", "The specified time range is empty.");
  if (s.allDay) {
    if (dayNum(e.day) <= dayNum(s.day)) throw empty();
    return { allDay: true, startDay: s.day, endDay: e.day };
  }
  if (e.ms <= s.ms) throw empty();
  return { allDay: false, startMs: s.ms, endMs: e.ms, tz: s.tz };
}
// JSON-merge of a patched start/end into the current one: a key set to null is removed.
function mergeWhen(cur, given) {
  if (given === null || typeof given !== "object" || Array.isArray(given)) return given;
  const out = { ...cur };
  for (const [k, v] of Object.entries(given)) { if (v === null) delete out[k]; else out[k] = v; }
  return out;
}
function normAttendees(arr) {
  if (!Array.isArray(arr)) throw invalid();
  const out = arr.map((a) => {
    if (a === null || typeof a !== "object" || typeof a.email !== "string" || !a.email.includes("@")) throw invalid("Invalid attendee email.");
    const r = { email: a.email };
    if (typeof a.displayName === "string") r.displayName = a.displayName;
    if (a.email === PRIMARY) { r.self = true; if (a.organizer) r.organizer = true; }
    r.responseStatus = typeof a.responseStatus === "string" ? a.responseStatus : a.email === PRIMARY ? "accepted" : "needsAction";
    return r;
  });
  if (out.length && !out.some((a) => a.email === PRIMARY)) out.unshift({ email: PRIMARY, organizer: true, self: true, responseStatus: "accepted" });
  return out;
}
const textField = (b, k) => {
  if (!(k in b)) return undefined;
  if (b[k] !== null && typeof b[k] !== "string") throw invalid();
  return b[k];
};
function checkStatus(b) {
  if ("status" in b && !["confirmed", "tentative", "cancelled"].includes(b.status)) throw invalid("Invalid value for: status");
}
// If-Match on a patch or delete: the event (or instance) must still have one of the etags given
// ("*" matches any), else 412 conditionNotMet "Precondition Failed", as Google answers it.
const preconditionFailed = () => gErr(412, "conditionNotMet", "Precondition Failed", { location: "If-Match", locationType: "header" });
function checkIfMatch(ifMatch, view) {
  if (ifMatch === undefined || ifMatch === null) return;
  const wanted = String(ifMatch).split(",").map((s) => s.trim()).filter(Boolean);
  if (wanted.includes("*")) return;
  if (!wanted.includes(eventJson(view).etag)) throw preconditionFailed();
}
function writeEvent(method, cal, segs, q, grant, body, ifMatch) {
  needScope(grant, CAL_WRITE);
  const c = calById(segs[1]);
  if (!c) throw notFound();
  if (c.accessRole !== "owner" && c.accessRole !== "writer") throw noWriter();
  if (!grant.scope.some((s) => s === G + "calendar" || s === G + "calendar.events") && !isOwned(c)) throw noWriter();
  const su = q.get("sendUpdates");
  if (su !== null && !["all", "externalOnly", "none"].includes(su)) throw invalid("Invalid value for: sendUpdates");
  const stamp = iso(now());
  if (method === "POST") {
    if (body === null || typeof body !== "object" || Array.isArray(body)) throw invalid();
    if (!body.start) throw gErr(400, "required", "Missing end time.");
    if (!body.end) throw gErr(400, "required", "Missing end time.");
    checkStatus(body);
    const r = resolveTimes(body.start, body.end, c.timeZone);
    let id = body.id;
    if (id !== undefined) {
      if (typeof id !== "string" || !/^[a-v0-9]{5,1024}$/.test(id)) throw invalid("Invalid resource id value.");
      if (S.events.some((e) => e.cal === c.id && e.id === id)) throw gErr(409, "duplicate", "The requested identifier already exists.");
    } else {
      const al = "0123456789abcdefghijklmnopqrstuv";
      id = Array.from(crypto.randomBytes(26), (b) => al[b % 32]).join("");
    }
    const rec = Array.isArray(body.recurrence) && typeof body.recurrence[0] === "string" && /^RRULE:/.test(body.recurrence[0]) ? body.recurrence[0] : null;
    const o = { id, summary: textField(body, "summary") ?? undefined, description: textField(body, "description") ?? undefined, location: textField(body, "location") ?? undefined, rrule: rec, transparency: body.transparency === "transparent" ? "transparent" : undefined, status: body.status ?? "confirmed" };
    if (r.allDay) { o.allDay = true; o.s = r.startDay; o.e = r.endDay; } else { o.startMs = r.startMs; o.endMs = r.endMs; o.tz = r.tz; }
    if (body.attendees) o.attendees = normAttendees(body.attendees);
    const ev = addEvent(c.id, o);
    ev.created = ev.updated = stamp;
    ev.organizer = c.id === PRIMARY ? { email: PRIMARY, self: true } : { email: c.id, displayName: c.summary, self: true };
    ev.creator = { email: PRIMARY, self: true };
    ev.ver = bump();
    return [200, eventJson(viewOf(ev))];
  }
  const f = findEvent(c.id, segs[3]);
  if (!f) throw notFound();
  if (method === "DELETE") {
    if (f.stamp) {
      if (f.view.status === "cancelled") throw goneErr();
      checkIfMatch(ifMatch, f.view);
      f.ev.exceptions.set(f.stamp, { ...(f.ev.exceptions.get(f.stamp) ?? {}), cancelled: true, ver: bump(), updated: stamp });
    } else {
      if (f.ev.status === "cancelled") throw goneErr();
      checkIfMatch(ifMatch, f.view);
      f.ev.status = "cancelled";
      f.ev.updated = stamp;
      f.ev.ver = bump();
    }
    return [204];
  }
  // PATCH
  if (body === null || typeof body !== "object" || Array.isArray(body)) throw invalid();
  checkStatus(body);
  const v = f.view;
  if (!f.stamp && f.ev.status === "cancelled" && body.status !== "confirmed") throw goneErr();
  checkIfMatch(ifMatch, v);
  let r = null;
  if (body.start !== undefined || body.end !== undefined) {
    const sw = body.start === undefined ? whenJson(v, "start") : mergeWhen(whenJson(v, "start"), body.start);
    const ew = body.end === undefined ? whenJson(v, "end") : mergeWhen(whenJson(v, "end"), body.end);
    r = resolveTimes(sw, ew, v.tz);
    if ((f.stamp || f.ev.rrule) && r.allDay !== v.allDay) throw gErr(400, "invalid", "Invalid start time.");
  }
  const att = body.attendees === undefined ? undefined : body.attendees === null ? [] : normAttendees(body.attendees);
  const fields = {};
  for (const k of ["summary", "description", "location"]) { const t = textField(body, k); if (t !== undefined) fields[k] = t; }
  const ver = bump();
  if (f.stamp) {
    const x = { ...(f.ev.exceptions.get(f.stamp) ?? {}), ver, updated: stamp };
    for (const [k, t] of Object.entries(fields)) x[k] = t ?? "";
    if (att !== undefined) x.attendees = att;
    if (r) { if (r.allDay) { x.startDay = r.startDay; x.endDay = r.endDay; } else { x.startMs = r.startMs; x.endMs = r.endMs; } }
    if (body.status === "cancelled") x.cancelled = true;
    else if (body.status !== undefined) x.cancelled = false;
    f.ev.exceptions.set(f.stamp, x);
    return [200, eventJson(findEvent(c.id, segs[3]).view)];
  }
  const ev = f.ev;
  for (const [k, t] of Object.entries(fields)) ev[k] = t === null ? undefined : t;
  if (att !== undefined) ev.attendees = att.length ? att : undefined;
  if (body.transparency !== undefined) ev.transparency = body.transparency === "transparent" ? "transparent" : undefined;
  if (body.status !== undefined) ev.status = body.status;
  if (r) {
    ev.allDay = r.allDay;
    if (r.allDay) { ev.startDay = r.startDay; ev.endDay = r.endDay; delete ev.startMs; delete ev.endMs; }
    else { ev.startMs = r.startMs; ev.endMs = r.endMs; ev.tz = r.tz; delete ev.startDay; delete ev.endDay; }
  }
  ev.updated = stamp;
  ev.ver = ver;
  return [200, eventJson(viewOf(ev))];
}
function calendarApi(method, segs, q, grant, body, ifMatch) {
  if (method !== "GET") {
    if (segs[0] === "calendars" && segs[2] === "events" && ((segs.length === 3 && method === "POST") || (segs.length === 4 && (method === "PATCH" || method === "DELETE")))) return writeEvent(method, null, segs, q, grant, body, ifMatch);
    throw notFound();
  }
  if (segs[0] === "users" && segs[1] === "me" && segs[2] === "calendarList") {
    needScope(grant, CAL_LIST);
    if (segs.length === 3) return [200, calendarListApi(q)];
    if (segs.length === 4) {
      const c = calById(segs[3]);
      if (!c) throw notFound();
      return [200, calJson(c)];
    }
    throw notFound();
  }
  if (segs[0] === "calendars" && segs[2] === "events") {
    needScope(grant, CAL_EVENTS);
    const cal = calById(segs[1]);
    if (!cal) throw notFound();
    if (segs.length === 3) return [200, eventsApi(cal, q)];
    if (segs.length === 4) {
      if (cal.accessRole === "freeBusyReader") throw gErr(403, "forbidden", "Forbidden");
      const f = findEvent(cal.id, segs[3]);
      if (!f) throw notFound();
      return [200, eventJson(f.view)];
    }
  }
  throw notFound();
}

// ---------------------------------------------------------------- OAuth
function needScope(grant, anyOf) {
  if (!grant.scope.some((s) => anyOf.includes(s))) throw noScope();
}
function grantedFor(asked, mode) {
  const set = asked.filter((s) => KNOWN_SCOPES.has(s));
  if (mode === "partial-tasks") return set.filter((s) => TASKS_R.includes(s));
  if (mode === "partial-calendar") return set.filter((s) => CAL_LIST.includes(s) || CAL_EVENTS.includes(s));
  if (mode === "calendar-events-only") return set.filter((s) => s !== SCOPE.calList);
  if (mode === "calendar-read-only") return set.filter((s) => s !== SCOPE.calWrite);
  return set;
}
const esc = (s) => String(s).replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
function htmlPage(res, status, title, bodyHtml, headers = {}) {
  const b = `<!doctype html><meta charset="utf-8"><title>${esc(title)}</title><body style="font-family:sans-serif;max-width:40em;margin:3em auto">${bodyHtml}</body>`;
  res.writeHead(status, { "content-type": "text/html; charset=utf-8", "content-length": Buffer.byteLength(b), date: new Date(now()).toUTCString(), ...headers });
  res.end(b);
}
function authError(res, error, message) {
  htmlPage(res, 400, `Error 400: ${error}`, `<h1>Error 400: ${esc(error)}</h1><p>${esc(message)}</p>`);
}
function checkAuthRequest(q) {
  if (q.get("client_id") !== CLIENT_ID) return ["invalid_client", "The OAuth client was not found."];
  if (!/^http:\/\/127\.0\.0\.1:\d+$/.test(q.get("redirect_uri") ?? "")) return ["redirect_uri_mismatch", "redirect_uri must be http://127.0.0.1:<port> without a path."];
  if (q.get("response_type") !== "code") return ["unsupported_response_type", "response_type must be code."];
  if (q.get("code_challenge_method") !== "S256" || !q.get("code_challenge")) return ["invalid_request", "PKCE is required: code_challenge_method=S256 and code_challenge."];
  const scopes = (q.get("scope") ?? "").split(/\s+/).filter(Boolean);
  if (!scopes.length) return ["invalid_request", "Missing required parameter: scope"];
  if (scopes.some((s) => !KNOWN_SCOPES.has(s))) return ["invalid_scope", "Some requested scopes were invalid."];
  return null;
}
function authLocation(q, mode) {
  const redirect = q.get("redirect_uri");
  const state = q.get("state") ?? "";
  const stateEnc = encodeURIComponent(state);
  const asked = (q.get("scope") ?? "").split(/\s+/).filter(Boolean);
  const granted = grantedFor(asked, mode);
  if (mode === "deny" || !granted.length) return `${redirect}?error=access_denied&state=${stateEnc}`;
  const code = `4/0A${rnd(48)}`;
  S.secrets.add(code);
  S.codes.set(code, { clientId: q.get("client_id"), redirect, challenge: q.get("code_challenge"), scope: granted, created: realNow(), used: false, noRefresh: mode === "no-refresh" });
  const shownState = mode === "wrong-state" ? `wrong-${rnd(6)}` : state;
  return `${redirect}?state=${encodeURIComponent(shownState)}&code=${encodeURIComponent(code)}&scope=${encodeURIComponent(granted.join(" "))}`;
}
function authorizePage(req, res, url, sub) {
  const q = url.searchParams;
  const problem = checkAuthRequest(q);
  if (problem) return authError(res, ...problem);
  if (sub === "allow" || sub === "deny") {
    res.writeHead(302, { location: authLocation(q, sub === "deny" ? "deny" : "approve"), "content-length": 0, date: new Date(now()).toUTCString() });
    return res.end();
  }
  if (S.mode === "page") {
    const rest = esc(url.search);
    return htmlPage(res, 200, "Sign in (mock Google)", `<h1>Mock Google sign-in</h1><p>Tickpane asks for:</p><ul>${(q.get("scope") ?? "").split(/\s+/).map((s) => `<li>${esc(s)}</li>`).join("")}</ul><p><a href="/o/oauth2/v2/auth/allow${rest}">Allow</a> &nbsp; <a href="/o/oauth2/v2/auth/deny${rest}">Deny</a></p>`);
  }
  res.writeHead(302, { location: authLocation(q, S.mode), "content-length": 0, date: new Date(now()).toUTCString() });
  res.end();
}
function issueAccess(grant) {
  const tok = `ya29.a0${rnd(60)}`;
  S.secrets.add(tok);
  S.access.set(tok, { grant, expires: realNow() + S.ttl * 1000 });
  return tok;
}
function tokenApi(form) {
  const bad = form.client_id !== CLIENT_ID
    ? oauthErr(401, "invalid_client", "The OAuth client was not found.")
    : form.client_secret !== CLIENT_SECRET ? oauthErr(401, "invalid_client", "Unauthorized") : null;
  if (bad) throw bad;
  if (form.grant_type === "authorization_code") {
    const c = S.codes.get(form.code ?? "");
    if (!c || c.used || realNow() - c.created > 120000 || c.clientId !== form.client_id) throw oauthErr(400, "invalid_grant", "Bad Request");
    if (form.redirect_uri !== c.redirect) throw oauthErr(400, "redirect_uri_mismatch", "Bad Request");
    c.used = true;
    if (!form.code_verifier) throw oauthErr(400, "invalid_grant", "Missing code verifier.");
    const challenge = crypto.createHash("sha256").update(form.code_verifier).digest("base64url");
    if (challenge !== c.challenge) throw oauthErr(400, "invalid_grant", "Invalid code verifier.");
    const grant = { id: rnd(6), clientId: c.clientId, scope: c.scope, revoked: false, expired: false };
    const out = { access_token: issueAccess(grant), expires_in: S.ttl, scope: c.scope.join(" "), token_type: "Bearer" };
    if (!c.noRefresh) {
      const rt = `1//0${rnd(70)}`;
      S.secrets.add(rt);
      S.refresh.set(rt, grant);
      out.refresh_token = rt;
    }
    return out;
  }
  if (form.grant_type === "refresh_token") {
    const g = S.refresh.get(form.refresh_token ?? "");
    if (!g || g.clientId !== form.client_id) throw oauthErr(400, "invalid_grant", "Bad Request");
    if (g.revoked || g.expired) throw oauthErr(400, "invalid_grant", "Token has been expired or revoked.");
    return { access_token: issueAccess(g), expires_in: S.ttl, scope: g.scope.join(" "), token_type: "Bearer" };
  }
  throw oauthErr(400, "unsupported_grant_type", "Invalid grant_type");
}
function revokeApi(token) {
  let g = S.refresh.get(token ?? "") ?? S.access.get(token ?? "")?.grant;
  if (!g || g.revoked) throw oauthErr(400, "invalid_token", "Token expired or revoked");
  g.revoked = true;
  return {};
}
function bearer(req) {
  const m = /^Bearer (.+)$/i.exec(req.headers.authorization ?? "");
  const a = m ? S.access.get(m[1]) : null;
  if (!a || a.grant.revoked || realNow() >= a.expires) throw unauth();
  return a.grant;
}

// ---------------------------------------------------------------- failures
function takeFail(api, isInsert = false) {
  // "lost" waits for a task insert; the other requests pass it by.
  const f = S.failQueue.find((x) => x.api === api && x.times > 0 && (x.mode !== "lost" || isInsert));
  if (f) f.times--;
  return f ?? null;
}
function failError(api, mode) {
  if (api === "oauth") {
    if (mode === "http500") return new HttpError(500, { error: "server_error", error_description: "Internal Server Error" });
    if (mode === "unauthorized") return oauthErr(401, "invalid_client", "Unauthorized");
    if (mode === "ratelimit") return new HttpError(429, { error: "rate_limit_exceeded", error_description: "Too Many Requests" }, { "retry-after": "1" });
    return oauthErr(400, "invalid_request", "Bad Request");
  }
  if (mode === "http500") return gErr(500, "backendError", "Internal Error", { shortMessage: "Backend Error" });
  if (mode === "unauthorized") return unauth();
  if (mode === "scope") return noScope();
  if (mode === "disabled") {
    const name = api === "tasks" ? "Google Tasks API" : "Google Calendar API";
    const svc = api === "tasks" ? "tasks.googleapis.com" : "calendar-json.googleapis.com";
    return gErr(403, "accessNotConfigured", `${name} has not been used in project 123456789012 before or it is disabled. Enable it by visiting https://console.developers.google.com/apis/api/${svc}/overview?project=123456789012 then retry.`, {
      shortMessage: "Access Not Configured", domain: "usageLimits",
      details: [{ "@type": "type.googleapis.com/google.rpc.ErrorInfo", reason: "SERVICE_DISABLED", domain: "googleapis.com", metadata: { service: svc, consumer: "projects/123456789012" } }],
    });
  }
  if (mode === "ratelimit") return gErr(429, "rateLimitExceeded", "Quota exceeded for quota metric 'Queries' and limit 'Queries per minute'.", { status: "RESOURCE_EXHAUSTED" }, { "retry-after": "1" });
  if (mode === "ratelimit403") return gErr(403, "rateLimitExceeded", "Rate Limit Exceeded", { domain: "usageLimits", status: "RESOURCE_EXHAUSTED" });
  return gErr(500, "backendError", "Internal Error");
}

// ---------------------------------------------------------------- http plumbing
function send(res, status, obj, headers = {}) {
  const h = { date: new Date(now()).toUTCString(), "cache-control": "private", ...headers };
  if (status === 204 || obj === undefined) {
    res.writeHead(status, { ...h, "content-length": 0 });
    return res.end();
  }
  const b = JSON.stringify(obj);
  res.writeHead(status, { "content-type": "application/json; charset=UTF-8", "content-length": Buffer.byteLength(b), ...h });
  res.end(b);
}
function readBody(req) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    let n = 0;
    req.on("data", (c) => {
      n += c.length;
      if (n > 4 * 1024 * 1024) { reject(new Error("too large")); req.destroy(); } else chunks.push(c);
    });
    req.on("end", () => resolve(Buffer.concat(chunks).toString("utf8")));
    req.on("error", reject);
  });
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const SECRET_KEYS = new Set(["access_token", "refresh_token", "token", "code", "client_secret", "code_verifier", "id_token"]);
function mask(v) {
  if (Array.isArray(v)) return v.map(mask);
  if (v && typeof v === "object") return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, SECRET_KEYS.has(k) ? "***" : mask(x)]));
  return v;
}
function logEntry(req, url, rawBody) {
  const query = mask(Object.fromEntries(url.searchParams));
  let body = null;
  if (rawBody) {
    const ct = req.headers["content-type"] ?? "";
    try {
      body = mask(ct.includes("x-www-form-urlencoded") ? Object.fromEntries(new URLSearchParams(rawBody)) : JSON.parse(rawBody));
    } catch { body = "(not shown)"; }
  }
  const entry = { n: S.log.length + 1, time: iso(now()), method: req.method, path: url.pathname, query, body, authorization: req.headers.authorization ? "Bearer ***" : null, status: null };
  for (const k of ["code", "code_verifier", "client_secret", "token", "refresh_token", "access_token"]) {
    const v = url.searchParams.get(k);
    if (v) S.secrets.add(v);
  }
  const bearerTok = /^Bearer (.+)$/i.exec(req.headers.authorization ?? "");
  if (bearerTok) S.secrets.add(bearerTok[1]);
  if (rawBody && (req.headers["content-type"] ?? "").includes("x-www-form-urlencoded")) {
    const f = new URLSearchParams(rawBody);
    for (const k of ["code", "code_verifier", "client_secret", "token", "refresh_token", "access_token"]) if (f.get(k)) S.secrets.add(f.get(k));
  }
  S.log.push(entry);
  return entry;
}
// The log as the control endpoint shows it: nothing the mock has issued or seen as a secret.
function safeLog() {
  let text = JSON.stringify(S.log);
  for (const s of [...S.secrets, CLIENT_SECRET]) if (s.length >= 6) text = text.split(JSON.stringify(s).slice(1, -1)).join("***");
  return JSON.parse(text);
}

async function route(req, res) {
  const url = new URL(req.url, "http://127.0.0.1");
  const p = url.pathname;
  if (p.startsWith("/control/")) return control(res, url, p.slice(9));
  const rawBody = await readBody(req);
  const entry = logEntry(req, url, rawBody);
  let dropped = false;
  // Calendar writes also go into the write log (the stderr line shows sendUpdates)
  let writeEntry = null;
  const wm = req.method !== "GET" ? /^\/calendar\/v3\/calendars\/([^/]+)\/events(?:\/([^/]+))?$/.exec(p) : null;
  if (wm && ((req.method === "POST" && !wm[2]) || ((req.method === "PATCH" || req.method === "DELETE") && wm[2]))) {
    let wbody = null;
    try { wbody = rawBody ? JSON.parse(rawBody) : null; } catch { wbody = "(not shown)"; }
    writeEntry = { n: S.writes.length + 1, time: iso(now()), method: req.method, calendarId: decodeURIComponent(wm[1]), eventId: wm[2] ? decodeURIComponent(wm[2]) : null, sendUpdates: url.searchParams.get("sendUpdates"), ifMatch: req.headers["if-match"] ?? null, body: wbody, status: null };
    S.writes.push(writeEntry);
    const we = writeEntry;
    res.on("close", () => console.error(`write ${we.method} calendar=${we.calendarId} event=${we.eventId ?? "(new)"} sendUpdates=${we.sendUpdates ?? "(none given)"} -> ${we.status ?? "dropped"}`));
  }
  if (S.offline) { dropped = true; res.on("close", () => { entry.status = "dropped"; }); return req.socket.destroy(); }
  const writeHead = res.writeHead.bind(res);
  res.writeHead = (s, ...rest) => { entry.status = s; if (writeEntry) writeEntry.status = s; return writeHead(s, ...rest); };
  res.on("close", () => { if (dropped) entry.status = "dropped"; });
  if (S.slowMs) await sleep(S.slowMs);
  const segsOf = (prefix) => p.slice(prefix.length).split("/").filter(Boolean).map((s) => decodeURIComponent(s));
  try {
    if (p === "/o/oauth2/v2/auth" || p === "/o/oauth2/v2/auth/allow" || p === "/o/oauth2/v2/auth/deny") {
      if (req.method !== "GET") throw notFound();
      return authorizePage(req, res, url, p.split("/")[5]);
    }
    if (p === "/token" || p === "/revoke") {
      if (req.method !== "POST") throw new HttpError(405, { error: "invalid_request", error_description: "Use POST." });
      const f = takeFail("oauth");
      if (f) {
        if (f.mode === "drop") { dropped = true; return req.socket.destroy(); }
        const e = failError("oauth", f.mode);
        return send(res, e.status, e.body, e.headers);
      }
      const form = Object.fromEntries(new URLSearchParams(rawBody));
      if (p === "/token") return send(res, 200, tokenApi(form), { "cache-control": "no-store" });
      return send(res, 200, revokeApi(form.token ?? url.searchParams.get("token")), { "cache-control": "no-store" });
    }
    const api = p.startsWith("/tasks/v1/") ? "tasks" : p.startsWith("/calendar/v3/") ? "calendar" : null;
    if (!api) throw notFound();
    const isInsert = api === "tasks" && req.method === "POST" && /^\/tasks\/v1\/lists\/[^/]+\/tasks$/.test(p);
    const f = takeFail(api, isInsert);
    const lostAnswer = f?.mode === "lost";
    if (f && !lostAnswer) {
      if (f.mode === "drop") { dropped = true; return req.socket.destroy(); }
      const e = failError(api, f.mode);
      return send(res, e.status, e.body, e.headers);
    }
    const grant = bearer(req);
    let body = null;
    if (rawBody) {
      try { body = JSON.parse(rawBody); } catch { throw gErr(400, "parseError", "Parse Error"); }
    }
    const [status, obj] = api === "tasks"
      ? tasksApi(req.method, segsOf("/tasks/v1/"), url.searchParams, body, grant)
      : calendarApi(req.method, segsOf("/calendar/v3/"), url.searchParams, grant, body, req.headers["if-match"]);
    if (lostAnswer) { dropped = true; return req.socket.destroy(); }
    send(res, status, obj);
  } catch (e) {
    if (e instanceof HttpError) return send(res, e.status, e.body, e.headers);
    throw e;
  }
}

// ---------------------------------------------------------------- controls
function dueParam(s) {
  if (s === null || s === "" || s === "none") return null;
  if (/^[+-]?\d+$/.test(s)) return `${dayPlus(Number(s))}T00:00:00.000Z`;
  return normDue(s);
}
function whenParam(s, tz, allDay) {
  if (allDay) {
    if (/^[+-]?\d+$/.test(s)) return dayPlus(Number(s));
    if (validDay(s)) return s;
    throw new Error(`bad date: ${s}`);
  }
  let m = /^([+-]?\d+)@(\d{2}):(\d{2})$/.exec(s);
  if (m) return wallToInstant(wallAt(Number(m[1]), Number(m[2]), Number(m[3])), tz);
  if (/(Z|[+-]\d{2}:\d{2})$/.test(s) || / \d{2}:\d{2}$/.test(s)) {
    const ms = parseRfc3339(s.length === 16 ? s + ":00Z" : s);
    if (Number.isNaN(ms)) throw new Error(`bad time: ${s}`);
    return ms;
  }
  m = /^(\d{4}-\d{2}-\d{2}T\d{2}:\d{2})(:\d{2})?$/.exec(s);
  if (m) return wallToInstant(`${m[1]}${m[2] ?? ":00"}`, tz);
  throw new Error(`bad time: ${s}`);
}
function findTaskAny(id) {
  const t = S.tasks.get(id);
  if (!t) throw new Error(`no task ${id}`);
  return t;
}
function listByRef(ref) {
  if (!ref || ref === "@default") return S.lists[0];
  const l = S.lists.find((x) => x.id === ref || x.title === ref);
  if (!l) throw new Error(`no list ${ref}`);
  return l;
}
function calParam(q) {
  const c = calById(q.get("cal") ?? "primary");
  if (!c) throw new Error(`no calendar ${q.get("cal")}`);
  return c;
}
function control(res, url, name) {
  const q = url.searchParams;
  try {
    const out = controlRun(name, q);
    send(res, 200, out);
  } catch (e) {
    send(res, 400, { error: String(e.message ?? e) });
  }
}
function controlRun(name, q) {
  const ok = (o = {}) => ({ ok: true, ...o });
  switch (name) {
    case "state": return state();
    case "log": return safeLog();
    case "writes": {
      if (q.get("clear") === "1") { S.writes = []; return ok(); }
      return S.writes;
    }
    case "reset": init(); return ok();
    case "authorize": {
      const mode = q.get("mode") ?? "approve";
      if (!["approve", "deny", "partial-tasks", "partial-calendar", "calendar-events-only", "calendar-read-only", "wrong-state", "no-refresh", "page"].includes(mode)) throw new Error("unknown mode");
      S.mode = mode;
      return ok({ mode });
    }
    case "access-ttl": {
      const n = Number(q.get("seconds"));
      if (!Number.isFinite(n) || n < 0) throw new Error("seconds must be 0 or more");
      S.ttl = n;
      return ok({ seconds: n });
    }
    case "expire-refresh":
      for (const g of S.refresh.values()) g.expired = true;
      return ok();
    case "fail": {
      if (q.get("clear") === "1") { S.failQueue = []; return ok(); }
      const api = q.get("api"), mode = q.get("mode");
      if (!["oauth", "tasks", "calendar"].includes(api)) throw new Error("api: oauth, tasks or calendar");
      if (!["http500", "drop", "unauthorized", "scope", "disabled", "ratelimit", "ratelimit403", "lost"].includes(mode)) throw new Error("unknown mode");
      if (mode === "lost" && api !== "tasks") throw new Error("lost is only for api=tasks");
      const times = Number(q.get("times") ?? 1);
      S.failQueue.push({ api, mode, times });
      return ok({ api, mode, times });
    }
    case "offline": S.offline = q.get("on") === "1"; return ok({ offline: S.offline });
    case "slow": S.slowMs = Math.max(0, Number(q.get("ms") ?? 0)); return ok({ ms: S.slowMs });
    case "clock": clockOffset = Number(q.get("offset_ms") ?? 0); return ok({ now: iso(now()) });
    case "edit": {
      const t = findTaskAny(q.get("id"));
      const b = {};
      if (q.has("title")) b.title = q.get("title");
      if (q.has("notes")) b.notes = q.get("notes");
      if (q.has("due")) b.due = dueParam(q.get("due"));
      if (q.has("status")) b.status = q.get("status");
      applyFields(t, b);
      return ok({ task: taskJson(t) });
    }
    case "add": {
      const l = listByRef(q.get("list"));
      const t = addTask(l, q.get("title") ?? "New task", { due: undefined, notes: q.get("notes") ?? "" });
      t.position = positionAfter(l.id, null, null, t.id);
      if (q.has("due")) t.due = dueParam(q.get("due"));
      t.updated = iso(now());
      return ok({ id: t.id, list: l.id });
    }
    case "delete": {
      const t = findTaskAny(q.get("id"));
      for (const x of [t, ...descendants(t)]) { x.deleted = true; x.updated = iso(now()); }
      return ok();
    }
    case "complete": { applyFields(findTaskAny(q.get("id")), { status: "completed" }); return ok(); }
    case "move": {
      const t = findTaskAny(q.get("id"));
      const dest = listByRef(q.get("list"));
      const stamp = iso(now());
      for (const x of [t, ...descendants(t)]) { x.list = dest.id; x.updated = stamp; }
      t.parent = null;
      t.position = positionAfter(dest.id, null, null, t.id);
      return ok();
    }
    case "add-list": { const l = addList(q.get("title") ?? "New list"); l.updated = iso(now()); return ok({ id: l.id }); }
    case "delete-list": {
      const l = listByRef(q.get("id"));
      S.lists = S.lists.filter((x) => x !== l);
      for (const t of [...S.tasks.values()]) if (t.list === l.id) S.tasks.delete(t.id);
      return ok();
    }
    case "event-add": {
      const cal = calParam(q);
      const allDay = q.get("allDay") === "1";
      const tz = q.get("tz") || cal.timeZone;
      const s = whenParam(q.get("start") ?? "+0@10:00", tz, allDay);
      const o = { summary: q.get("title") ?? "New event", allDay, tz, rrule: q.get("rrule") || null };
      if (allDay) { o.s = s; o.e = q.has("end") ? whenParam(q.get("end"), tz, true) : dayStr(dayNum(s) + 1); }
      else { o.startMs = s; o.endMs = q.has("end") ? whenParam(q.get("end"), tz, false) : s + HOURS; }
      const ev = addEvent(cal.id, o);
      ev.created = ev.updated = iso(now());
      ev.ver = bump();
      return ok({ id: ev.id, cal: cal.id });
    }
    case "event-edit": {
      const cal = calParam(q);
      const f = findEvent(cal.id, q.get("id"));
      if (!f) throw new Error("no such event");
      const v = f.view;
      const patch = {};
      if (q.has("title")) patch.summary = q.get("title");
      if (v.allDay) {
        if (q.has("start")) { patch.startDay = whenParam(q.get("start"), v.tz, true); patch.endDay = dayStr(dayNum(patch.startDay) + (dayNum(v.endDay) - dayNum(v.startDay))); }
        if (q.has("end")) patch.endDay = whenParam(q.get("end"), v.tz, true);
      } else {
        if (q.has("start")) { patch.startMs = whenParam(q.get("start"), v.tz, false); patch.endMs = patch.startMs + (v.endMs - v.startMs); }
        if (q.has("end")) patch.endMs = whenParam(q.get("end"), v.tz, false);
      }
      const stamp = iso(now());
      const ver = bump();
      if (f.stamp) {
        const x = f.ev.exceptions.get(f.stamp) ?? {};
        f.ev.exceptions.set(f.stamp, { ...x, ...patch, ver, updated: stamp });
      } else {
        const ev = f.ev;
        if (patch.summary !== undefined) ev.summary = patch.summary;
        for (const k of ["startMs", "endMs", "startDay", "endDay"]) if (patch[k] !== undefined) ev[k] = patch[k];
        ev.updated = stamp;
        ev.ver = ver;
      }
      return ok({ ver, etag: eventJson(findEvent(cal.id, q.get("id")).view).etag });
    }
    case "event-delete": {
      const cal = calParam(q);
      const f = findEvent(cal.id, q.get("id"));
      if (!f) throw new Error("no such event");
      const stamp = iso(now());
      const ver = bump();
      if (f.stamp) f.ev.exceptions.set(f.stamp, { ...(f.ev.exceptions.get(f.stamp) ?? {}), cancelled: true, ver, updated: stamp });
      else { f.ev.status = "cancelled"; f.ev.updated = stamp; f.ev.ver = ver; }
      return ok({ ver });
    }
    case "decline": {
      const cal = calParam(q);
      const f = findEvent(cal.id, q.get("id"));
      if (!f) throw new Error("no such event");
      const base = f.view.attendees ? f.view.attendees.map((a) => ({ ...a })) : [];
      const me = base.find((a) => a.self);
      if (me) me.responseStatus = "declined";
      else base.unshift(ME("declined"));
      const stamp = iso(now());
      const ver = bump();
      if (f.stamp) f.ev.exceptions.set(f.stamp, { ...(f.ev.exceptions.get(f.stamp) ?? {}), attendees: base, ver, updated: stamp });
      else { f.ev.attendees = base; f.ev.updated = stamp; f.ev.ver = ver; }
      return ok({ ver });
    }
    case "expire-sync": S.expiredUpTo = S.ver; bump(); return ok();
    case "calendar-add": {
      const id = q.get("id") ?? `extra-${S.seq++}@group.calendar.google.com`;
      const c = addCal(id, { summary: q.get("summary") ?? "Extra calendar", timeZone: BUC, backgroundColor: "#4986e7", foregroundColor: "#000000", accessRole: "reader" });
      c.updated = iso(now());
      c.ver = bump();
      return ok({ id });
    }
    case "calendar-rename": {
      const c = S.cals.find((x) => x.id === q.get("id"));
      if (!c) throw new Error("no such calendar");
      c.summary = q.get("name") ?? c.summary;
      delete c.summaryOverride;
      c.updated = iso(now());
      c.ver = bump();
      return ok();
    }
    case "calendar-delete": {
      const c = S.cals.find((x) => x.id === q.get("id"));
      if (!c) throw new Error("no such calendar");
      c.deleted = true;
      c.updated = iso(now());
      c.ver = bump();
      return ok();
    }
    default: throw new Error(`unknown control: ${name}`);
  }
}
function state() {
  return {
    now: iso(now()), today: todayStr(), dstChange: dstChangeDay(BUC), authorizeMode: S.mode, accessTtl: S.ttl, offline: S.offline, slowMs: S.slowMs, clockOffsetMs: clockOffset,
    failures: S.failQueue.filter((f) => f.times > 0), syncVersion: S.ver, syncExpiredUpTo: S.expiredUpTo, demo: DEMO,
    client: { id: CLIENT_ID },
    tokens: { accessTokens: S.access.size, refreshTokens: S.refresh.size, codes: S.codes.size, revoked: [...new Set([...S.refresh.values()])].filter((g) => g.revoked).length },
    lists: S.lists.map((l) => ({ ...listJson(l), open: open(l) })),
    tasks: S.lists.flatMap((l) => ordered(l.id).map((t) => ({ ...taskJson(t), list: l.id, repeating: t.repeating }))),
    calendars: S.cals.map((c) => ({ ...calJson(c), deleted: c.deleted, events: S.events.filter((e) => e.cal === c.id).map((e) => ({ id: e.id, summary: e.summary ?? null, status: e.status, recurrence: e.rrule, start: whenJson(viewOf(e), "start"), end: whenJson(viewOf(e), "end"), exceptions: [...e.exceptions.keys()], iCalUID: e.iCalUID })) })),
  };
}

// ---------------------------------------------------------------- start
init();
const server = http.createServer((req, res) => {
  route(req, res).catch((e) => {
    console.error(e);
    if (!res.headersSent) send(res, 500, { error: { code: 500, message: "Internal Error", errors: [{ message: "Internal Error", domain: "global", reason: "backendError" }], status: "INTERNAL" } });
    else res.end();
  });
});
server.listen(PORT, "127.0.0.1", () => {
  console.log(`Mock Google on http://127.0.0.1:${server.address().port}  (client ${CLIENT_ID}${DEMO ? ", demo data" : ""})`);
});
