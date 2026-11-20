// A stand-in for Microsoft, for testing Tickpane without a real account: the Microsoft
// identity platform v2.0 (authorize, token), Microsoft Graph v1.0 To Do (lists, tasks, steps,
// delta) and Outlook Calendar (calendars, calendarView, calendarView delta), all on one port.
// Nothing here talks to Microsoft.
//   node mock-microsoft.mjs [port=8790] [demo]
// Listens on 127.0.0.1 only (port 0 picks a free one and prints it). Keeps everything in
// memory. The test app registration is the client id 11111111-2222-4333-8444-555555555555
// (a public client: no secret, one is refused). Any tenant is accepted in the path (common,
// consumers, organizations, a GUID, a domain); /control/tenant?only= makes one matter.
// Ids look like Graph's (AAMk..., base64-ish with = - _, and one task id holds + and /, which
// is how a client's path encoding is tested). Dates are relative to the mock's "today": the
// real date at start, in Europe/Bucharest, moved by /control/clock. With "demo" the data is
// ordinary-looking (plain task names, a few lists, a handful of events this week, three tasks
// done today) for pictures. Names and addresses are example.com ones.
//
// The Tickpane debug build reaches it through TICKPANE_MICROSOFT_API_BASE=<base>:
//   consent page  <base>/{tenant}/oauth2/v2.0/authorize     token  <base>/{tenant}/oauth2/v2.0/token
//   Graph         <base>/v1.0/...
//
// OAuth (as Microsoft's native-app code flow)
//   GET  /{tenant}/oauth2/v2.0/authorize?client_id&response_type=code&redirect_uri&response_mode=query&
//        scope&state&code_challenge&code_challenge_method=S256&prompt=select_account
//        Checks the tenant, client_id, redirect_uri (http://localhost:<port>, no path; 127.0.0.1 gets
//        AADSTS50011 as an HTML page and no redirect, as Microsoft does), response_type=code,
//        response_mode query (or absent), S256 and a known scope that includes offline_access.
//        What it does next is the authorize mode (/control/authorize): the default "approve"
//        answers 302 to <redirect_uri>/?code=..&state=.. (a trailing slash, as Microsoft) at once,
//        so a tester fetches the URL without following and reads the Location header.
//   POST /{tenant}/oauth2/v2.0/token (form). authorization_code: code (single use, 2 minutes
//        real time), client_id, redirect_uri equal, code_verifier (S256 checked); a client_secret
//        is refused (400 invalid_client, AADSTS700025). Answer: token_type, scope (granted,
//        Graph scopes with the https://graph.microsoft.com/ prefix, then openid), expires_in
//        (3599), ext_expires_in, access_token, refresh_token (with offline_access), id_token (with
//        openid; unsigned: {"alg":"none"}, claims tid, aud, ver, sub). refresh_token: a new access
//        token AND a new refresh token; the OLD refresh token keeps working (Microsoft does not
//        revoke on use) unless /control/strict-rotation?on=1. Errors as Microsoft's:
//        {"error":"invalid_grant","error_description":"AADSTS70008: ...","error_codes":[70008],
//        "timestamp","trace_id","correlation_id"}.
//   Access tokens last "access-ttl" seconds in REAL time. Unknown or expired -> 401
//   InvalidAuthenticationToken. To Do needs the Tasks.ReadWrite scope, calendars need
//   Calendars.Read (or ReadWrite); else 403 ErrorAccessDenied. Graph errors have the shape
//   {"error":{"code","message","innerError":{"date","request-id","client-request-id"}}}. Every answer
//   carries a Date header (the mock clock, second precision).
//
// To Do (/v1.0/me/todo/...)
//   GET/POST lists    GET/PATCH/DELETE lists/{l}    ($top default 10, max 100, @odata.nextLink with $skiptoken)
//   GET/POST lists/{l}/tasks    $top, $filter (exactly: status ne 'completed', status eq 'completed',
//        completedDateTime/dateTime ge '...', joined with and; anything else -> 400 BadRequest),
//        $expand=checklistItems. /control/odata?filter=0&expand=0 turns the support off (400
//        BadRequest "Invalid filter clause" / "Parsing OData Select and Expand failed").
//   GET/PATCH/DELETE lists/{l}/tasks/{t}   (404 ErrorItemNotFound)   fields: title (<= 255), body,
//        importance (low|normal|high), status (notStarted|inProgress|completed|waitingOnOthers|
//        deferred), dueDateTime / reminderDateTime / startDateTime {dateTime,timeZone} (kept and
//        answered as written; /control/due-style?utc=1 answers it converted to UTC),
//        completedDateTime (set at completion: midnight of the day, UTC; /control/completed-style?full=1
//        gives the real time), recurrence, categories. A task with `recurrence` that is completed makes
//        a new open task for the next date. Adding into the flaggedEmails list -> 400.
//   GET/POST lists/{l}/tasks/{t}/checklistItems   GET/PATCH/DELETE .../{c}
//   GET lists/{l}/tasks/delta   first round: every task (completed too) in pages by
//        Prefer: odata.maxpagesize (default 10) or $top, then @odata.deltaLink (?$deltatoken=). Later
//        rounds: tasks changed since (a step change counts), deleted ones as {"id","@removed":{"reason":"deleted"}}.
//        $expand=checklistItems allowed. After /control/delta-expire an old token answers 410 syncStateNotFound.
//   Data (default): lists "Tasks" (defaultList, about 120 open tasks: overdue, today, tomorrow, next
//   week, no date; high importance; notes with a link and a Romanian line; a task with three steps,
//   one checked; a recurring one; a due date written in UTC), "Work", "Shopping" (shared),
//   "Flagged email" (flaggedEmails, two), three tasks completed today, one two days ago, one deleted.
//
// Calendar (/v1.0/me/...)
//   GET calendars ($top, $select, nextLink)   GET calendars/{id}   GET calendar
//   GET calendars/{id}/calendarView, calendar/calendarView, calendarView   startDateTime and endDateTime
//        required (400 ErrorInvalidParameter), read with their own offset (UTC without). Occurrences
//        of weekly/daily series are expanded in the event's own IANA zone (wall time stays across
//        daylight saving); exceptions and cancelled occurrences (isCancelled) are shown. Prefer:
//        outlook.timezone="UTC" (default) or an IANA / the Windows names GTB Standard Time, W. Europe
//        Standard Time, GMT Standard Time, Eastern Standard Time, Pacific Standard Time, UTC;
//        Prefer: outlook.body-content-type="text"|"html" (html default); $top (default 10, max 1000),
//        $select, @odata.nextLink. Declined and cancelled events are in the raw answer (the app filters).
//   GET calendarView/delta?startDateTime=&endDateTime=   the default calendar only; the window is
//        fixed by the first request (kept in the token); Prefer: odata.maxpagesize; changes as full
//        events, deleted ones and ones moved out of the window as @removed; deltaLink with $deltatoken;
//        410 syncStateNotFound after /control/delta-expire.
//   Calendars: "Calendar" (default, events in Europe/Bucharest), "Work calendar" (hexColor set),
//   "Birthdays" (all-day, no hexColor, color lightGreen).
//   Events (default data) relative to the real today: timed today and tomorrow, all-day today, a
//   three-day all-day, a weekly (Mon+Thu) series that started three weeks before the nearest
//   daylight-saving change of Europe/Bucharest, a daily series with a cancelled and a moved
//   occurrence, one in America/New_York, one crossing midnight, one declined, one tentative, one
//   cancelled, one with an HTML body and a link, one without a subject, and "Quarterly planning" on
//   both Calendar and Work calendar (same iCalUId and start).
//
// Control endpoints (GET, no auth; answers are JSON), for driving tests
//   /control/state          lists, tasks, calendars, events, the settings below; token counts, never tokens
//   /control/log            each request so far: method, path, query, Prefer headers, body, status;
//                           tokens, codes and verifiers show as ***
//   /control/reset          starting data again; also clears every setting, token, code and the log
//   /control/authorize?mode=  approve (default), deny (error=access_denied, AADSTS65004), wrong-state,
//                           no-refresh, tasks-only, calendar-only, short-scopes (the answer's scope has no
//                           Graph prefix), no-scope (the answer has no scope), web-platform (the token
//                           answers 401 invalid_client AADSTS7000218), page (an HTML page with Allow and
//                           Deny, for a person); work (the id_token's tid is a directory GUID, webLinks
//                           on outlook.office365.com) and personal (tid 9188040d-6c67-4c5b-b112-36a304b66dad,
//                           webLinks on outlook.live.com; the default) choose the account and keep the
//                           other mode. ?account=work|personal can ride along with any mode
//   /control/access-ttl?seconds=N   lifetime of access tokens issued from now on (3599)
//   /control/expire-refresh   every refresh token so far answers invalid_grant
//   /control/strict-rotation?on=1   a used refresh token stops working (default: it keeps working)
//   /control/tenant?only=<tenant>   only that tenant works (others: AADSTS90002); empty = any
//   /control/fail?api=oauth|todo|calendar&mode=&times=1   the next N requests of that API fail. mode: http500,
//                           drop (connection closed), unauthorized, scope (403 ErrorAccessDenied), ratelimit
//                           (429 with Retry-After: 1), unavailable (503 with Retry-After: 1), mailbox
//                           (404 MailboxNotEnabledForRESTAPI), interaction (oauth: interaction_required),
//                           consent (oauth: consent_required). oauth takes http500, drop, unauthorized
//                           (401 invalid_client), ratelimit, interaction, consent; any other mode there
//                           answers 400 invalid_request. clear=1 empties the queue
//   /control/offline?on=1|0   every non-control request is dropped as if the network were down
//   /control/slow?ms=N      delays every answer (not controls) by N milliseconds
//   /control/clock?offset_ms=N   moves the mock clock (dates, timestamps, Date header) by N ms
//   /control/odata?filter=0|1&expand=0|1   whether To Do's $filter / $expand work
//   /control/due-style?utc=1|0   due dates answered converted to UTC (default: as written)
//   /control/completed-style?full=1|0   completedDateTime with the real time (default: midnight)
//   /control/delta-expire   every delta token issued so far (To Do and calendar) answers 410
//   To Do (ids are the plain Graph ids, not Tickpane's composite ones):
//   /control/edit?id=&title=&notes=&due=&status=&importance=   a change made elsewhere (due: a date, +N/-N
//                           days, or empty/none to clear)
//   /control/add?list=&title=&due=&notes=&importance=   a new task (list: id, name or default)
//   /control/delete?id=   /control/complete?id=   /control/add-list?title=   /control/delete-list?id=
//   /control/add-step?task=&title=   /control/check-step?task=&step=
//   Calendar:
//   /control/event-add?cal=&title=&start=&end=&allDay=0|1&tz=   a new event. start/end: an ISO time
//                           (with Z or an offset), a wall time YYYY-MM-DDTHH:MM in tz (default
//                           Europe/Bucharest), or N@HH:MM (N days from today); all-day: a date or N
//                           days from today (end is the day AFTER the last day)
//   /control/event-edit?cal=&id=&title=&start=&end=   /control/event-delete?cal=&id=   (an occurrence id
//                           makes an exception; deleting one removes it)
//   /control/decline?cal=&id=   the user's response becomes declined   /control/cancel?cal=&id=   isCancelled
import http from "node:http";
import crypto from "node:crypto";

const args = process.argv.slice(2);
const DEMO = args.includes("demo");
const portArg = args.find((a) => /^\d+$/.test(a));
const PORT = portArg === undefined ? 8790 : Number(portArg);
const CLIENT_ID = "11111111-2222-4333-8444-555555555555";
const BUC = "Europe/Bucharest";
const GTB = "GTB Standard Time";
const PERSONAL_TID = "9188040d-6c67-4c5b-b112-36a304b66dad";
const WORK_TID = "3f2504e0-4f89-41d3-9a0c-0305e82c3301";
const GRAPH = "https://graph.microsoft.com/";

// Windows time zone names the mock knows (Graph knows them all), and the IANA ones.
const WIN = {
  "GTB Standard Time": "Europe/Bucharest",
  "W. Europe Standard Time": "Europe/Berlin",
  "GMT Standard Time": "Europe/London",
  "Eastern Standard Time": "America/New_York",
  "Pacific Standard Time": "America/Los_Angeles",
  "UTC": "UTC",
};
function ianaOf(name) {
  if (typeof name !== "string" || !name) return null;
  if (WIN[name]) return WIN[name];
  if (/Standard Time$/.test(name)) return null;
  try { new Intl.DateTimeFormat("en-US", { timeZone: name }); return name; } catch { return null; }
}
const winOf = (iana) => Object.entries(WIN).find(([, v]) => v === iana)?.[0] ?? iana;

// Scopes. Normalised: lower case, without the Graph prefix.
const CANON = {
  "tasks.readwrite": "Tasks.ReadWrite", "tasks.read": "Tasks.Read", "calendars.read": "Calendars.Read",
  "calendars.readwrite": "Calendars.ReadWrite", "user.read": "User.Read",
};
const OTHER = ["offline_access", "openid", "profile", "email"];
const normScope = (s) => s.replace(/^https:\/\/graph\.microsoft\.com\//i, "").toLowerCase();
const knownScope = (n) => n in CANON || OTHER.includes(n);

// ---------------------------------------------------------------- time helpers
const DAY = 86400000;
const HOURS = 3600000;
const pad = (n, w = 2) => String(n).padStart(w, "0");
let clockOffset = 0;
const now = () => Date.now() + clockOffset;
const realNow = () => Date.now();
const iso = (ms) => new Date(ms).toISOString();
const iso7 = (ms) => iso(ms).replace(/\.(\d{3})Z$/, (_, f) => `.${f}0000Z`);
const wall7 = (wall) => `${wall.slice(0, 19)}.0000000`;

function tzOffsetMs(ms, tz) {
  const f = new Intl.DateTimeFormat("en-US", {
    timeZone: tz, hourCycle: "h23", year: "numeric", month: "2-digit", day: "2-digit",
    hour: "2-digit", minute: "2-digit", second: "2-digit",
  });
  const p = Object.fromEntries(f.formatToParts(new Date(ms)).map((x) => [x.type, x.value]));
  return Date.UTC(p.year, p.month - 1, p.day, p.hour, p.minute, p.second) - Math.floor(ms / 1000) * 1000;
}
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
const wallOf = (ms, tz) => new Date(ms + tzOffsetMs(ms, tz)).toISOString().slice(0, 19);
const dayNum = (s) => Math.floor(Date.parse(`${s}T00:00:00Z`) / DAY);
const dayStr = (n) => new Date(n * DAY).toISOString().slice(0, 10);
const dow = (n) => (n + 4) % 7; // 0 = Sunday
const mondayOf = (n) => n - ((dow(n) + 6) % 7);
const todayStr = () => wallOf(now(), BUC).slice(0, 10);
const dayPlus = (k) => dayStr(dayNum(todayStr()) + k);
const wallAt = (k, h, m = 0) => `${dayPlus(k)}T${pad(h)}:${pad(m)}:00`;
const stampUtc = (ms) => new Date(ms).toISOString().replace(/[-:]/g, "").replace(/\.\d+Z$/, "Z");
const validDay = (s) => /^\d{4}-\d{2}-\d{2}$/.test(s) && dayStr(dayNum(s)) === s;
function dstChangeDay(tz) {
  const base = Math.floor(now() / DAY) * DAY;
  let best = null;
  for (let k = -200; k <= 200; k++) {
    if (tzOffsetMs(base + k * DAY, tz) !== tzOffsetMs(base + (k + 1) * DAY, tz) && (best === null || Math.abs(k) < Math.abs(best))) best = k;
  }
  return best === null ? null : new Date(base + best * DAY).toISOString().slice(0, 10);
}
// A time as Graph clients send it: with an offset or Z, or none (then UTC). A "+" in a query
// string arrives as a space.
function parseGraphTime(s) {
  let t = String(s).trim().replace(/ (\d{2}):?(\d{2})$/, "+$1:$2");
  const m = /^(\d{4}-\d{2}-\d{2})T(\d{2}:\d{2})(:\d{2}(?:\.\d+)?)?(Z|[+-]\d{2}:?\d{2})?$/.exec(t);
  if (!m) return NaN;
  let off = m[4] ?? "Z";
  if (/^[+-]\d{4}$/.test(off)) off = `${off.slice(0, 3)}:${off.slice(3)}`;
  return Date.parse(`${m[1]}T${m[2]}${m[3] ?? ":00"}${off}`);
}

// ---------------------------------------------------------------- ids
// Graph ids: "AAMk..." and base64, ending in "=" (To Do) or "AAA=" (Outlook), 'url-safe' characters
// in Outlook ids. The one id that holds + and / is made on purpose.
function tid(seed, special = false) {
  const h = crypto.createHash("sha1").update(`tickpane-microsoft-mock:${seed}`).digest("base64url");
  let s = `AAMkAG${h.replace(/=+$/, "")}`;
  if (special) s = `${s.slice(0, 12)}+${s.slice(13, 20)}/${s.slice(21)}`;
  return `${s.slice(0, 30)}AAA=`;
}
function eid(seed) {
  const h = [1, 2, 3].map((i) => crypto.createHash("sha256").update(`tickpane-microsoft-mock:event:${seed}:${i}`).digest());
  return `AAMkAD${Buffer.concat([h[0], h[1], h[2].subarray(0, 14)]).toString("base64url")}AAA=`;
}
const rnd = (n) => crypto.randomBytes(n).toString("base64url");
const b64url = (s) => Buffer.from(s).toString("base64url");
const etagOf = (s) => `W/"${crypto.createHash("sha1").update(String(s)).digest("base64").replace(/[+/=]/g, "").slice(0, 22)}"`;
const guid = () => crypto.randomUUID();

// ---------------------------------------------------------------- errors
class HttpError extends Error {
  constructor(status, body, headers = {}) {
    super(`http ${status}`);
    this.status = status;
    this.body = body;
    this.headers = headers;
  }
}
function gErr(status, code, message, headers = {}) {
  return new HttpError(status, { error: { code, message, innerError: { date: iso(now()).slice(0, 19), "request-id": guid(), "client-request-id": guid() } } }, headers);
}
const badRequest = (message = "Bad Request", code = "BadRequest") => gErr(400, code, message);
const itemNotFound = () => gErr(404, "ErrorItemNotFound", "The specified object was not found in the store.");
const unauth = (expired = false) => gErr(401, "InvalidAuthenticationToken", expired ? "Access token has expired or is not yet valid." : "CompactToken parsing failed with error code: 80049217", { "www-authenticate": 'Bearer realm=""' });
const accessDenied = () => gErr(403, "ErrorAccessDenied", "Access is denied. Check credentials and try again.");
function oauthErr(status, error, code, description, headers = {}) {
  return new HttpError(status, {
    error, error_description: `AADSTS${code}: ${description}\r\nTrace ID: ${guid()}\r\nCorrelation ID: ${guid()}\r\nTimestamp: ${iso(now()).slice(0, 19)}Z`,
    error_codes: [code], timestamp: `${iso(now()).slice(0, 19)}Z`, trace_id: guid(), correlation_id: guid(),
  }, headers);
}

// ---------------------------------------------------------------- state
let S;
const bump = () => ++S.ver;

function init() {
  S = {
    ver: 0,
    expiredUpTo: -1,
    lists: [],
    tasks: new Map(),
    tombs: [],
    cals: [],
    events: [],
    evTombs: [],
    seq: 0,
    mode: "approve",
    account: "personal",
    ttl: 3599,
    strict: false,
    tenantOnly: null,
    failQueue: [],
    offline: false,
    slowMs: 0,
    odata: { filter: true, expand: true },
    dueUtc: false,
    completedFull: false,
    codes: new Map(),
    access: new Map(),
    refresh: new Map(),
    secrets: new Set(),
    log: [],
  };
  clockOffset = 0;
  buildTasks();
  buildCalendars();
}

// ---------------------------------------------------------------- To Do data
function addList(name, o = {}) {
  const l = { id: tid(`list:${o.seed ?? S.seq++}`), name, wellknown: o.wellknown ?? "none", isShared: !!o.shared, isOwner: o.owner ?? true };
  S.lists.push(l);
  return l;
}
function addTask(list, title, o = {}) {
  const n = S.seq++;
  const created = now() - (o.createdAgo ?? 3 * DAY) + n * 1000;
  const t = {
    id: tid(`task:${n}`, !!o.special), list: list.id, title, body: { content: o.notes ?? "", contentType: o.html ? "html" : "text" },
    importance: o.importance ?? "normal", status: "notStarted",
    due: o.due ? { dateTime: `${o.due}T00:00:00.0000000`, timeZone: GTB } : (o.dueRaw ?? null),
    completed: null, created, modified: created, steps: [], recurrence: o.recurrence ?? null, ver: 0,
  };
  for (const [i, s] of (o.steps ?? []).entries()) t.steps.push({ id: tid(`step:${n}:${i}`), displayName: s.name, isChecked: !!s.checked, created, checked: s.checked ? created + 1000 : null });
  if (o.done !== undefined) {
    const startOfToday = wallToInstant(`${todayStr()}T00:00:00`, BUC);
    const at = o.doneToday ? Math.max(now() - o.done, startOfToday + 60000 * (1 + (n % 50))) : now() - o.done;
    t.status = "completed";
    t.completed = { dateTime: `${wallOf(at, BUC).slice(0, 10)}T00:00:00.0000000`, timeZone: "UTC" };
    t.modified = at;
  }
  t.ver = bump();
  S.tasks.set(t.id, t);
  return t;
}
const openCount = (list) => [...S.tasks.values()].filter((t) => t.list === list.id && t.status !== "completed").length;
function buildTasks() {
  const names = DEMO ? ["Tasks", "Work", "Shopping", "Home"] : ["Tasks", "Work", "Shopping"];
  const [my, work, shop, home] = names.map((nm, i) => addList(nm, { seed: `fixed:${i}`, wellknown: i === 0 ? "defaultList" : "none", shared: nm === "Shopping" }));
  if (DEMO) {
    addTask(my, "Call the dentist", { due: dayPlus(0) });
    addTask(my, "Pay the electricity bill", { due: dayPlus(-1) });
    addTask(my, "Send the invoice", { due: dayPlus(0), importance: "high" });
    addTask(my, "Water the plants", { due: dayPlus(0) });
    addTask(my, "Plan the team lunch", { due: dayPlus(1) });
    addTask(my, "Buy a birthday gift", { due: dayPlus(2) });
    addTask(my, "Book a table for Saturday", { due: dayPlus(3) });
    addTask(my, "Renew the gym membership", { due: dayPlus(5) });
    addTask(my, "Back up the laptop", { due: dayPlus(7) });
    addTask(my, "Read two chapters");
    addTask(my, "Clean the kitchen");
    addTask(my, "Organise the weekend trip", { due: dayPlus(4), steps: [{ name: "Book the hotel" }, { name: "Pack the bags" }] });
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
  const flagged = addList("Flagged email", { seed: "fixed:flagged", wellknown: "flaggedEmails" });
  addTask(my, "Book a dentist appointment", { due: dayPlus(-7) });
  addTask(my, "Pay the electricity bill", { due: dayPlus(-3), importance: "high" });
  addTask(my, "Renew the library card", { due: dayPlus(-1) });
  addTask(my, "Send the monthly report", { due: dayPlus(0), importance: "high" });
  addTask(my, "Call mum", { due: dayPlus(0) });
  addTask(my, "Water the plants", { due: dayPlus(0) });
  addTask(my, "Prepare slides for Friday", { due: dayPlus(1) });
  addTask(my, "Buy a birthday gift", { due: dayPlus(1) });
  addTask(my, "Book train tickets", { due: dayPlus(7) });
  // a due date the way the apps may store it: local midnight written in UTC
  const utcMidnight = new Date(wallToInstant(`${dayPlus(9)}T00:00:00`, BUC)).toISOString().slice(0, 19);
  addTask(my, "Renew the car insurance", { dueRaw: { dateTime: `${utcMidnight}.0000000`, timeZone: "UTC" } });
  addTask(my, "Sort the photos from the trip");
  addTask(my, "Read the article about sleep", { special: true, notes: "https://example.com/articles/sleep\nNu uita să notezi ideile principale și să sună la birou." });
  addTask(my, "Take out the bins", { due: dayPlus(2), recurrence: { pattern: { type: "weekly", interval: 1, daysOfWeek: ["monday"], firstDayOfWeek: "sunday", index: "first" }, range: { type: "noEnd", startDate: dayPlus(-30), recurrenceTimeZone: GTB } } });
  addTask(my, "Plan the weekend trip", { due: dayPlus(5), notes: "Ask Dan about the car.", steps: [{ name: "Book a hotel", checked: true }, { name: "Pack the bags" }, { name: "Charge the camera" }] });
  addTask(my, "Reply to Dana's message", { done: 2 * HOURS, doneToday: true });
  addTask(my, "Take the vitamins", { done: 4 * HOURS, doneToday: true });
  addTask(my, "Submit the expense report", { done: 3 * HOURS, doneToday: true });
  addTask(my, "Book the flights", { done: 2 * DAY });
  const chores = ["Sort the receipts", "Clean the balcony", "Update the contact list", "Return the parcel", "Wipe the shelves", "Charge the power bank", "Fold the laundry", "Check the tyre pressure", "Order printer ink", "Reply to the neighbour"];
  for (let i = 1; openCount(my) < 120; i++) {
    addTask(my, `${chores[i % chores.length]} (${i})`, { due: i % 5 === 0 ? dayPlus((i % 17) - 4) : undefined });
  }
  addTask(work, "Reply to the vendor email", { due: dayPlus(-2) });
  addTask(work, "Review pull requests", { due: dayPlus(0) });
  addTask(work, "Prepare for the design review", { due: dayPlus(1) });
  addTask(work, "Write the quarterly summary", { due: dayPlus(3), notes: "<p>See the <a href=\"https://example.com/q\">plan</a></p>", html: true });
  addTask(work, "Update the project roadmap");
  addTask(work, "Archive old tickets");
  for (const [i, t] of ["Milk", "Bread", "Coffee beans", "Tomatoes", "Dish soap", "Printer paper"].entries()) addTask(shop, t, { due: i === 3 ? dayPlus(1) : undefined });
  addTask(flagged, "Reply to: Contract for review", { due: dayPlus(1) });
  addTask(flagged, "Follow up: Invoice 1042");
  const gone = addTask(shop, "Cancelled purchase");
  removeTask(gone);
}
function removeTask(t) {
  S.tasks.delete(t.id);
  S.tombs.push({ id: t.id, list: t.list, ver: bump() });
}

// ---------------------------------------------------------------- To Do logic
function dueOut(d) {
  if (!d) return d;
  if (!S.dueUtc || d.timeZone === "UTC") return d;
  const iana = ianaOf(d.timeZone);
  if (!iana) return d;
  return { dateTime: wall7(wallOf(wallToInstant(d.dateTime, iana), "UTC")), timeZone: "UTC" };
}
const stepJson = (s) => ({ id: s.id, displayName: s.displayName, createdDateTime: iso7(s.created), isChecked: s.isChecked, ...(s.checked ? { checkedDateTime: iso7(s.checked) } : {}) });
function taskJson(t, expand) {
  const o = {
    "@odata.etag": etagOf(`${t.id}${t.modified}${t.status}${t.ver}`), importance: t.importance, isReminderOn: !!t.reminder, status: t.status, title: t.title,
    createdDateTime: iso7(t.created), lastModifiedDateTime: iso7(t.modified), hasAttachments: false, categories: t.categories ?? [], id: t.id,
    body: { content: t.body.content, contentType: t.body.contentType },
  };
  if (t.reminder) o.reminderDateTime = t.reminder;
  if (t.start) o.startDateTime = t.start;
  if (t.due) o.dueDateTime = dueOut(t.due);
  if (t.completed) o.completedDateTime = t.completed;
  if (t.recurrence) o.recurrence = t.recurrence;
  if (expand) o.checklistItems = t.steps.map(stepJson);
  return o;
}
const listJson = (l) => ({ "@odata.etag": etagOf(`${l.id}${l.name}`), displayName: l.name, isOwner: l.isOwner, isShared: l.isShared, wellknownListName: l.wellknown, id: l.id });
function getList(id) {
  const l = S.lists.find((x) => x.id === id);
  if (!l) throw itemNotFound();
  return l;
}
function getTask(list, id) {
  const t = S.tasks.get(id);
  if (!t || t.list !== list.id) throw itemNotFound();
  return t;
}
const getStep = (t, id) => t.steps.find((s) => s.id === id) ?? (() => { throw itemNotFound(); })();

const STATUSES = ["notStarted", "inProgress", "completed", "waitingOnOthers", "deferred"];
function checkDateTimeTimeZone(v, name) {
  if (v === null) return null;
  if (!v || typeof v !== "object" || typeof v.dateTime !== "string" || !/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?$/.test(v.dateTime) || !ianaOf(v.timeZone)) {
    throw badRequest(`Invalid ${name}: dateTime and timeZone are needed.`, "invalidRequest");
  }
  return { dateTime: v.dateTime, timeZone: v.timeZone };
}
function nextDue(t) {
  const r = t.recurrence?.pattern;
  const from = t.due ? t.due.dateTime.slice(0, 10) : todayStr();
  const n = dayNum(from);
  const step = Math.max(1, r?.interval ?? 1);
  if (r?.type === "daily") return dayStr(n + step);
  if (r?.type === "weekly") return dayStr(n + 7 * step);
  const d = new Date(`${from}T00:00:00Z`);
  if (r?.type === "absoluteMonthly" || r?.type === "relativeMonthly") d.setUTCMonth(d.getUTCMonth() + step);
  else if (r?.type === "absoluteYearly" || r?.type === "relativeYearly") d.setUTCFullYear(d.getUTCFullYear() + step);
  else return dayStr(n + step);
  return d.toISOString().slice(0, 10);
}
function completeTask(t) {
  const n = now();
  t.status = "completed";
  t.completed = S.completedFull ? { dateTime: iso7(n).slice(0, -1), timeZone: "UTC" } : { dateTime: `${todayStr()}T00:00:00.0000000`, timeZone: "UTC" };
  t.modified = n;
  if (t.recurrence) {
    const next = addTask({ id: t.list }, t.title, { createdAgo: 0, notes: t.body.content, importance: t.importance, recurrence: t.recurrence, steps: t.steps.map((s) => ({ name: s.displayName })) });
    next.body = { ...t.body };
    next.due = { dateTime: `${nextDue(t)}T00:00:00.0000000`, timeZone: t.due?.timeZone ?? GTB };
    next.created = next.modified = n;
    next.ver = bump();
  }
}
function applyTaskFields(t, b, creating = false) {
  if (b === null || typeof b !== "object" || Array.isArray(b)) throw badRequest("Invalid request body.", "invalidRequest");
  if ("title" in b || creating) {
    if (typeof b.title !== "string") throw badRequest("title is required.", "invalidRequest");
    if (b.title.length > 255) throw badRequest("The title is too long (255 characters at most).", "invalidRequest");
    t.title = b.title;
  }
  if ("body" in b) {
    if (b.body === null || typeof b.body !== "object" || typeof (b.body.content ?? "") !== "string") throw badRequest("Invalid body.", "invalidRequest");
    const ct = b.body.contentType ?? "text";
    if (ct !== "text" && ct !== "html") throw badRequest("Invalid body contentType.", "invalidRequest");
    t.body = { content: b.body.content ?? "", contentType: ct };
  }
  if ("importance" in b) {
    if (!["low", "normal", "high"].includes(b.importance)) throw badRequest("Invalid importance.", "invalidRequest");
    t.importance = b.importance;
  }
  if ("dueDateTime" in b) t.due = checkDateTimeTimeZone(b.dueDateTime, "dueDateTime");
  if ("reminderDateTime" in b) t.reminder = checkDateTimeTimeZone(b.reminderDateTime, "reminderDateTime") ?? undefined;
  if ("startDateTime" in b) t.start = checkDateTimeTimeZone(b.startDateTime, "startDateTime") ?? undefined;
  if ("categories" in b) t.categories = Array.isArray(b.categories) ? b.categories.map(String) : [];
  if ("recurrence" in b) {
    if (b.recurrence !== null && (typeof b.recurrence !== "object" || typeof b.recurrence.pattern?.type !== "string")) throw badRequest("Invalid recurrence.", "invalidRequest");
    t.recurrence = b.recurrence;
  }
  if ("completedDateTime" in b) t.completed = checkDateTimeTimeZone(b.completedDateTime, "completedDateTime");
  if ("status" in b) {
    if (!STATUSES.includes(b.status)) throw badRequest("Invalid status.", "invalidRequest");
    if (b.status === "completed" && t.status !== "completed") completeTask(t);
    else if (b.status !== "completed") {
      t.status = b.status;
      if (!("completedDateTime" in b)) t.completed = null;
    }
  }
  t.modified = now();
  t.ver = bump();
}

function parseFilter(s) {
  const preds = [];
  for (const raw of s.split(/\s+and\s+/i)) {
    const c = raw.trim();
    let m = /^status\s+(eq|ne)\s+'completed'$/i.exec(c);
    if (m) {
      const eq = m[1].toLowerCase() === "eq";
      preds.push((t) => (t.status === "completed") === eq);
      continue;
    }
    m = /^completedDateTime\/dateTime\s+ge\s+'([^']+)'$/i.exec(c);
    if (m) {
      const ms = parseGraphTime(m[1]);
      if (Number.isNaN(ms)) throw badRequest("Invalid filter clause", "BadRequest");
      preds.push((t) => !!t.completed && parseGraphTime(t.completed.dateTime.replace(/Z?$/, "")) >= ms);
      continue;
    }
    throw badRequest("Invalid filter clause", "BadRequest");
  }
  return (t) => preds.every((p) => p(t));
}
function parseExpand(q) {
  if (!q.has("$expand")) return false;
  if (!S.odata.expand || q.get("$expand") !== "checklistItems") throw badRequest("Parsing OData Select and Expand failed: Could not find a property named 'x' on type 'microsoft.graph.todoTask'.", "BadRequest");
  return true;
}
function parseTop(q, def, max) {
  if (!q.has("$top")) return def;
  const n = Number(q.get("$top"));
  if (!Number.isInteger(n) || n < 1) throw badRequest("Invalid $top.", "BadRequest");
  return Math.min(n, max);
}
function skipOf(q) {
  if (!q.get("$skiptoken")) return { o: 0 };
  try {
    const j = JSON.parse(Buffer.from(q.get("$skiptoken"), "base64url").toString());
    if (!Number.isInteger(j.o) || j.o < 0) throw new Error("bad");
    return j;
  } catch { throw badRequest("Invalid $skiptoken.", "BadRequest"); }
}
// The query as the client sent it, minus tokens, as a link's query string ($ stays as it is).
function queryString(q, extra = {}, drop = ["$skiptoken", "$deltatoken"]) {
  const parts = [];
  for (const [k, v] of q) if (!drop.includes(k) && !(k in extra)) parts.push(`${k}=${encodeURIComponent(v)}`);
  for (const [k, v] of Object.entries(extra)) if (v !== undefined) parts.push(`${k}=${encodeURIComponent(v)}`);
  return parts.join("&");
}
function pageList(base, pathPart, q, items, size, make) {
  const sk = skipOf(q);
  const slice = items.slice(sk.o, sk.o + size);
  const out = { "@odata.context": `${base}/v1.0/$metadata#${pathPart}`, value: slice.map(make) };
  if (sk.o + size < items.length) out["@odata.nextLink"] = `${base}/v1.0/${pathPart}?${queryString(q, { "$top": String(size), "$skiptoken": b64url(JSON.stringify({ o: sk.o + size })) })}`;
  return out;
}
const preferOf = (req) => {
  const raw = [].concat(req.headers.prefer ?? []).join(",");
  const out = {};
  let cur = "", quoted = false;
  const parts = [];
  for (const ch of raw) {
    if (ch === '"') quoted = !quoted;
    if (ch === "," && !quoted) { parts.push(cur); cur = ""; } else cur += ch;
  }
  parts.push(cur);
  for (const p of parts) {
    const m = /^\s*([^=\s]+)\s*(?:=\s*(.*?))?\s*$/.exec(p);
    if (m) out[m[1].toLowerCase()] = (m[2] ?? "").replace(/^"(.*)"$/, "$1");
  }
  return out;
};

function todoApi(method, segs, q, body, ctx) {
  needScope(ctx.grant, ["tasks.readwrite"]);
  const { base } = ctx;
  const own = (...p) => `me/todo/${p.join("/")}`;
  if (segs[0] !== "lists") throw notFoundPath(segs[0]);
  if (segs.length === 1) {
    if (method === "GET") return [200, pageList(base, "me/todo/lists", q, S.lists, parseTop(q, 10, 100), listJson)];
    if (method === "POST") {
      if (typeof body?.displayName !== "string") throw badRequest("displayName is required.", "invalidRequest");
      const l = addList(body.displayName);
      return [201, listJson(l)];
    }
    throw methodNotAllowed();
  }
  const list = getList(segs[1]);
  if (segs.length === 2) {
    if (method === "GET") return [200, listJson(list)];
    if (method === "PATCH") {
      if (typeof body?.displayName !== "string") throw badRequest("displayName is required.", "invalidRequest");
      list.name = body.displayName;
      return [200, listJson(list)];
    }
    if (method === "DELETE") {
      S.lists = S.lists.filter((x) => x !== list);
      for (const t of [...S.tasks.values()]) if (t.list === list.id) removeTask(t);
      return [204];
    }
    throw methodNotAllowed();
  }
  if (segs[2] !== "tasks") throw notFoundPath(segs[2]);
  const tasksPath = own("lists", enc(list.id), "tasks");
  if (segs.length === 3) {
    if (method === "GET") {
      const expand = parseExpand(q);
      let pred = () => true;
      if (q.has("$filter")) {
        if (!S.odata.filter) throw badRequest("Invalid filter clause", "BadRequest");
        pred = parseFilter(q.get("$filter"));
      }
      const items = [...S.tasks.values()].filter((t) => t.list === list.id && pred(t));
      return [200, pageList(base, tasksPath, q, items, parseTop(q, 10, 100), (t) => taskJson(t, expand))];
    }
    if (method === "POST") {
      if (list.wellknown === "flaggedEmails") throw badRequest("Tasks cannot be added to the Flagged email list.", "invalidRequest");
      const t = { id: tid(`task:${S.seq++}`), list: list.id, title: "", body: { content: "", contentType: "text" }, importance: "normal", status: "notStarted", due: null, completed: null, created: now(), modified: now(), steps: [], recurrence: null, ver: 0 };
      const { status: wanted, completedDateTime: _c, ...fields } = body ?? {};
      applyTaskFields(t, fields, true);
      S.tasks.set(t.id, t);
      if (wanted && wanted !== "notStarted") applyTaskFields(t, { status: wanted });
      t.created = t.modified = now();
      return [201, taskJson(t, false)];
    }
    throw methodNotAllowed();
  }
  if (segs[3] === "delta" && segs.length === 4) {
    if (method !== "GET") throw methodNotAllowed();
    return [200, todoDelta(list, q, ctx)];
  }
  const t = getTask(list, segs[3]);
  if (segs.length === 4) {
    if (method === "GET") return [200, taskJson(t, parseExpand(q))];
    if (method === "PATCH") {
      const copy = { ...t, steps: t.steps };
      const before = S.ver;
      applyTaskFields(copy, body);
      Object.assign(t, copy);
      void before;
      return [200, taskJson(t, false)];
    }
    if (method === "DELETE") { removeTask(t); return [204]; }
    throw methodNotAllowed();
  }
  if (segs[4] !== "checklistItems") throw notFoundPath(segs[4]);
  if (segs.length === 5) {
    if (method === "GET") return [200, { "@odata.context": `${base}/v1.0/$metadata#checklistItems`, value: t.steps.map(stepJson) }];
    if (method === "POST") {
      if (typeof body?.displayName !== "string" || !body.displayName || body.displayName.length > 255) throw badRequest("displayName is required (255 characters at most).", "invalidRequest");
      const s = { id: tid(`step:${S.seq++}`), displayName: body.displayName, isChecked: !!body.isChecked, created: now(), checked: body.isChecked ? now() : null };
      t.steps.push(s);
      t.modified = now(); t.ver = bump();
      return [201, stepJson(s)];
    }
    throw methodNotAllowed();
  }
  const s = getStep(t, segs[5]);
  if (segs.length === 6) {
    if (method === "GET") return [200, stepJson(s)];
    if (method === "PATCH") {
      if (body === null || typeof body !== "object") throw badRequest("Invalid request body.", "invalidRequest");
      if ("displayName" in body) {
        if (typeof body.displayName !== "string" || !body.displayName || body.displayName.length > 255) throw badRequest("displayName is invalid.", "invalidRequest");
        s.displayName = body.displayName;
      }
      if ("isChecked" in body) {
        if (typeof body.isChecked !== "boolean") throw badRequest("isChecked must be true or false.", "invalidRequest");
        s.checked = body.isChecked && !s.isChecked ? now() : body.isChecked ? s.checked : null;
        s.isChecked = body.isChecked;
      }
      t.modified = now(); t.ver = bump();
      return [200, stepJson(s)];
    }
    if (method === "DELETE") {
      t.steps = t.steps.filter((x) => x !== s);
      t.modified = now(); t.ver = bump();
      return [204];
    }
  }
  throw methodNotAllowed();
}
const enc = encodeURIComponent;

function todoDelta(list, q, ctx) {
  const expand = parseExpand(q);
  const prefer = ctx.prefer;
  let size = Number(prefer["odata.maxpagesize"] ?? 10);
  if (!Number.isInteger(size) || size < 1) size = 10;
  size = Math.min(q.has("$top") ? parseTop(q, size, 1000) : size, 1000);
  let since = -1, snap = S.ver, offset = 0;
  const check = (v) => {
    if (v <= S.expiredUpTo) throw gErr(410, "syncStateNotFound", "The sync state generation is not found. The delta token is expired or invalid.");
  };
  if (q.get("$deltatoken")) {
    const j = decodeToken(q.get("$deltatoken"), "td", list.id);
    check(j.v);
    since = j.v;
  } else if (q.get("$skiptoken")) {
    const j = decodeToken(q.get("$skiptoken"), "ts", list.id);
    if (j.since >= 0) check(j.since);
    since = j.since; snap = j.snap; offset = j.o;
  }
  const items = [];
  for (const t of S.tasks.values()) if (t.list === list.id && t.ver > since) items.push({ t });
  if (since >= 0) for (const g of S.tombs) if (g.list === list.id && g.ver > since) items.push({ gone: g.id });
  const slice = items.slice(offset, offset + size);
  const link = `${ctx.base}/v1.0/me/todo/lists/${enc(list.id)}/tasks/delta`;
  const out = {
    "@odata.context": `${ctx.base}/v1.0/$metadata#Collection(todoTask)`,
    value: slice.map((x) => (x.t ? taskJson(x.t, expand) : { id: x.gone, "@removed": { reason: "deleted" } })),
  };
  const rest = queryString(q, {}, ["$skiptoken", "$deltatoken", "$top"]);
  const sep = rest ? `${rest}&` : "";
  if (offset + size < items.length) out["@odata.nextLink"] = `${link}?${sep}$skiptoken=${b64url(JSON.stringify({ k: "ts", l: list.id, since, snap, o: offset + size }))}`;
  else out["@odata.deltaLink"] = `${link}?${sep}$deltatoken=${b64url(JSON.stringify({ k: "td", l: list.id, v: snap, n: rnd(4) }))}`;
  return out;
}
function decodeToken(tok, kind, scope) {
  let j;
  try { j = JSON.parse(Buffer.from(tok, "base64url").toString()); } catch { j = null; }
  if (!j || j.k !== kind || (scope !== undefined && j.l !== scope && kind !== "cd" && kind !== "cs")) throw badRequest("The delta token is not valid.", "BadRequest");
  return j;
}

// ---------------------------------------------------------------- Calendar data
let evSeq = 0;
function addCal(name, o) {
  const c = { id: eid(`cal:${name}`), name, color: o.color ?? "auto", hexColor: o.hexColor ?? "", isDefault: !!o.isDefault };
  S.cals.push(c);
  return c;
}
const defaultCal = () => S.cals.find((c) => c.isDefault);
// Times: s/e are wall times (YYYY-MM-DDTHH:MM:SS) in tz; all-day: s/e are dates (e exclusive).
function addEvent(calId, o) {
  const cal = S.cals.find((c) => c.id === calId);
  const id = o.id ?? eid(`${calId}:${evSeq++}`);
  const tz = o.tz ?? BUC;
  const ev = {
    id, cal: calId, subject: o.subject, body: o.body ?? { contentType: "text", content: "" }, location: o.location ?? "", allDay: !!o.allDay, tz, rrule: o.rrule ?? null,
    exceptions: new Map(), response: o.response ?? "organizer", showAs: o.showAs ?? "busy", isCancelled: !!o.cancelled,
    iCalUId: o.iCalUId ?? `040000008200E00074C5B7101A82E008${crypto.createHash("sha1").update(id).digest("hex").toUpperCase().slice(0, 32)}`,
    created: now() - 20 * DAY, modified: now() - 3 * DAY, ver: S.ver, cal_: cal.id,
  };
  if (ev.allDay) { ev.startDay = o.s; ev.endDay = o.e ?? dayStr(dayNum(o.s) + 1); }
  else { ev.startMs = o.startMs ?? wallToInstant(o.s, tz); ev.endMs = o.endMs ?? wallToInstant(o.e, tz); }
  S.events.push(ev);
  return ev;
}
function buildCalendars() {
  const cal = addCal("Calendar", { isDefault: true, color: "lightBlue", hexColor: "#0078d4" });
  const work = addCal("Work calendar", { color: "lightOrange", hexColor: "#f83a22" });
  const bday = addCal("Birthdays", { color: "lightGreen", hexColor: "" });
  if (DEMO) {
    addEvent(cal.id, { subject: "Dentist appointment", s: wallAt(0, 15), e: wallAt(0, 16), location: "Dental clinic" });
    addEvent(cal.id, { subject: "Lunch with Maria", s: wallAt(1, 13), e: wallAt(1, 14), location: "Cafe Central" });
    addEvent(cal.id, { subject: "Yoga class", s: wallAt(2, 18, 30), e: wallAt(2, 19, 30) });
    addEvent(cal.id, { subject: "Dinner with friends", s: wallAt(4, 20), e: wallAt(4, 22) });
    addEvent(bday.id, { subject: "Dan's birthday", allDay: true, s: dayPlus(3), showAs: "free" });
    const standup = dayNum(dayPlus(-14));
    addEvent(work.id, { subject: "Team stand-up", s: `${dayStr(mondayOf(standup))}T09:30:00`, e: `${dayStr(mondayOf(standup))}T09:45:00`, rrule: { freq: "weekly", interval: 1, byday: [1, 2, 3, 4, 5] } });
    addEvent(work.id, { subject: "Project review", s: wallAt(1, 11), e: wallAt(1, 12) });
    addEvent(work.id, { subject: "Sprint planning", s: wallAt(2, 10), e: wallAt(2, 11, 30) });
    addEvent(work.id, { subject: "1:1 with Sam", s: wallAt(3, 16), e: wallAt(3, 16, 30) });
    return;
  }
  const change = dstChangeDay(BUC);
  addEvent(cal.id, { subject: "Dentist appointment", s: wallAt(0, 15), e: wallAt(0, 16), location: "Dental clinic, 12 Example Street" });
  addEvent(cal.id, { subject: "Lunch with Maria", s: wallAt(1, 13), e: wallAt(1, 14), response: "accepted" });
  addEvent(cal.id, { subject: "Mum's birthday", allDay: true, s: dayPlus(0), showAs: "free" });
  addEvent(work.id, { subject: "Conference in Cluj", allDay: true, s: dayPlus(2), e: dayPlus(5), location: "Cluj-Napoca" });
  const startDn = mondayOf(dayNum(change) - 21);
  addEvent(work.id, { id: eid("series:weekly"), subject: "Weekly planning", s: `${dayStr(startDn)}T09:00:00`, e: `${dayStr(startDn)}T09:30:00`, rrule: { freq: "weekly", interval: 1, byday: [1, 4] } });
  const walk = addEvent(cal.id, { id: eid("series:walk"), subject: "Morning walk", s: wallAt(-10, 7, 30), e: wallAt(-10, 8), rrule: { freq: "daily", interval: 1, untilDay: dayPlus(20) } });
  const stampOf = (k, h, m) => stampUtc(wallToInstant(wallAt(k, h, m), BUC));
  walk.exceptions.set(stampOf(2, 7, 30), { cancelled: true, ver: 0, modified: now() - DAY });
  walk.exceptions.set(stampOf(3, 7, 30), { startMs: wallToInstant(wallAt(3, 8, 15), BUC), endMs: wallToInstant(wallAt(3, 8, 45), BUC), ver: 0, modified: now() - DAY });
  addEvent(work.id, { subject: "Call with the New York team", tz: "America/New_York", s: wallAt(1, 9), e: wallAt(1, 10), response: "accepted" });
  addEvent(cal.id, { subject: "Late movie night", s: wallAt(3, 23), e: wallAt(4, 1, 30) });
  addEvent(work.id, { subject: "Budget review", s: wallAt(1, 11), e: wallAt(1, 12), response: "declined" });
  addEvent(cal.id, { subject: "Coffee with Alex", s: wallAt(2, 17), e: wallAt(2, 18), response: "tentativelyAccepted", showAs: "tentative" });
  addEvent(work.id, { subject: "Cancelled workshop", s: wallAt(2, 14), e: wallAt(2, 16), cancelled: true, response: "accepted" });
  addEvent(work.id, {
    subject: "Release review", s: wallAt(2, 14), e: wallAt(2, 15), location: "Room 4, Main Office",
    body: { contentType: "html", content: '<html><head></head><body><p>Agenda:</p><ul><li>Check the <a href="https://example.com/release-notes">release notes</a></li><li>Plan &amp; owners</li></ul>Bring notes<br>Thanks</body></html>' },
  });
  addEvent(cal.id, { subject: "", s: wallAt(4, 12), e: wallAt(4, 12, 30) });
  const uid = "040000008200E00074C5B7101A82E00800000000QUARTERLY0001";
  addEvent(cal.id, { subject: "Quarterly planning", s: wallAt(1, 16, 30), e: wallAt(1, 17, 30), iCalUId: uid, response: "accepted" });
  addEvent(work.id, { subject: "Quarterly planning", s: wallAt(1, 16, 30), e: wallAt(1, 17, 30), iCalUId: uid, response: "accepted" });
  addEvent(bday.id, { subject: "Dan's birthday", allDay: true, s: dayPlus(3), showAs: "free" });
  addEvent(bday.id, { subject: "Ana's birthday", allDay: true, s: dayPlus(20), showAs: "free" });
}

// ---------------------------------------------------------------- Calendar logic
const calJson = (c) => ({
  id: c.id, name: c.name, color: c.color, hexColor: c.hexColor, isDefaultCalendar: c.isDefault, changeKey: etagOf(c.id).slice(3, -1),
  canShare: c.isDefault, canViewPrivateItems: true, canEdit: true, isRemovable: !c.isDefault, isTallyingResponses: false,
  allowedOnlineMeetingProviders: [], defaultOnlineMeetingProvider: "unknown",
  owner: { name: "Test User", address: "tickpane-test@example.com" },
});
const DOW = ["sunday", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday"];
function viewOf(ev) {
  return {
    ev, id: ev.id, subject: ev.subject, body: ev.body, location: ev.location, allDay: ev.allDay, tz: ev.tz, startMs: ev.startMs, endMs: ev.endMs, startDay: ev.startDay, endDay: ev.endDay,
    response: ev.response, showAs: ev.showAs, isCancelled: ev.isCancelled, iCalUId: ev.iCalUId, ver: ev.ver, modified: ev.modified, type: ev.rrule ? "seriesMaster" : "singleInstance",
  };
}
function bounds(v) {
  return v.allDay ? [wallToInstant(`${v.startDay}T00:00:00`, v.tz), wallToInstant(`${v.endDay}T00:00:00`, v.tz)] : [v.startMs, v.endMs];
}
function expand(ev, limitMs) {
  const r = ev.rrule;
  const sdn = ev.allDay ? dayNum(ev.startDay) : dayNum(wallOf(ev.startMs, ev.tz).slice(0, 10));
  const clock = ev.allDay ? null : wallOf(ev.startMs, ev.tz).slice(10);
  const dur = ev.allDay ? dayNum(ev.endDay) - dayNum(ev.startDay) : ev.endMs - ev.startMs;
  const byday = r.byday ?? [dow(sdn)];
  const out = [];
  let count = 0;
  const limitDn = Math.floor(limitMs / DAY) + 1;
  for (let dn = sdn; dn <= limitDn && out.length < 20000; dn++) {
    if (r.freq === "daily") { if ((dn - sdn) % r.interval !== 0) continue; }
    else {
      if (!byday.includes(dow(dn))) continue;
      if (Math.floor((mondayOf(dn) - mondayOf(sdn)) / 7) % r.interval !== 0) continue;
    }
    if (r.untilDay && dn > dayNum(r.untilDay)) break;
    if (r.count && count >= r.count) break;
    count++;
    const orig = ev.allDay ? dn * DAY : wallToInstant(`${dayStr(dn)}${clock}`, ev.tz);
    if (orig > limitMs) break;
    const stamp = ev.allDay ? dayStr(dn).replaceAll("-", "") : stampUtc(orig);
    const v = { ...viewOf(ev), id: eid(`${ev.id}:${stamp}`), stamp, type: "occurrence", seriesMasterId: ev.id, iCalUId: `${ev.iCalUId}.${stamp}` };
    if (ev.allDay) { v.startDay = dayStr(dn); v.endDay = dayStr(dn + dur); } else { v.startMs = orig; v.endMs = orig + dur; }
    const x = ev.exceptions.get(stamp);
    if (x) {
      v.exception = x;
      v.type = "exception";
      v.ver = x.ver;
      v.modified = x.modified;
      if (x.deleted) v.deleted = true;
      if (x.cancelled) v.isCancelled = true;
      for (const k of ["subject", "location", "response"]) if (x[k] !== undefined) v[k] = x[k];
      if (ev.allDay && x.startDay) { v.startDay = x.startDay; v.endDay = x.endDay; }
      if (!ev.allDay && x.startMs !== undefined) { v.startMs = x.startMs; v.endMs = x.endMs; }
    }
    out.push(v);
  }
  return out;
}
const intersects = (v, ws, we) => { const [s, e] = bounds(v); return s < we && e > ws; };
// Everything of the given calendar that shows in the window: single events and occurrences.
function viewsIn(calId, ws, we) {
  const out = [];
  for (const ev of S.events) {
    if (ev.cal !== calId) continue;
    if (!ev.rrule) { const v = viewOf(ev); if (intersects(v, ws, we)) out.push(v); continue; }
    for (const v of expand(ev, we + 2 * DAY)) if (!v.deleted && intersects(v, ws, we)) out.push(v);
  }
  return out.sort((a, b) => bounds(a)[0] - bounds(b)[0] || (a.id < b.id ? -1 : 1));
}
function recurrenceJson(ev) {
  const r = ev.rrule;
  const pattern = r.freq === "daily"
    ? { type: "daily", interval: r.interval, month: 0, dayOfMonth: 0, firstDayOfWeek: "sunday", index: "first" }
    : { type: "weekly", interval: r.interval, month: 0, dayOfMonth: 0, daysOfWeek: (r.byday ?? []).map((d) => DOW[d]), firstDayOfWeek: "sunday", index: "first" };
  const startDate = ev.allDay ? ev.startDay : wallOf(ev.startMs, ev.tz).slice(0, 10);
  const range = r.untilDay ? { type: "endDate", startDate, endDate: r.untilDay, recurrenceTimeZone: winOf(ev.tz), numberOfOccurrences: 0 } : { type: "noEnd", startDate, endDate: "0001-01-01", recurrenceTimeZone: winOf(ev.tz), numberOfOccurrences: 0 };
  return { pattern, range };
}
function htmlToText(h) {
  return h.replace(/<br\s*\/?>/gi, "\r\n").replace(/<\/(p|li|div)>/gi, "\r\n").replace(/<[^>]+>/g, "")
    .replace(/&amp;/g, "&").replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&quot;/g, '"').replace(/&#39;/g, "'").replace(/&nbsp;/g, " ").replace(/\r\n\s*$/g, "").trim();
}
const escHtml = (s) => String(s).replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
function bodyAs(b, type) {
  const text = b.contentType === "html" ? htmlToText(b.content) : b.content;
  if (type === "text") return { contentType: "text", content: text };
  return { contentType: "html", content: b.contentType === "html" ? b.content : `<html><head></head><body>${escHtml(text).replace(/\n/g, "<br>")}</body></html>` };
}
// opts: { tzName, iana, bodyType }
function eventJson(v, opts) {
  const ev = v.ev;
  const t = (ms, day) => v.allDay ? { dateTime: `${day}T00:00:00.0000000`, timeZone: opts.tzName } : { dateTime: wall7(wallOf(ms, opts.iana)), timeZone: opts.tzName };
  const body = bodyAs(v.body, opts.bodyType);
  const web = `https://${S.account === "work" ? "outlook.office365.com" : "outlook.live.com"}/owa/?itemid=${enc(v.id)}&exvsurl=1&path=/calendar/item`;
  const o = {
    "@odata.etag": etagOf(`${v.id}${v.modified}${v.ver}`), id: v.id, createdDateTime: iso7(ev.created), lastModifiedDateTime: iso7(v.modified), changeKey: etagOf(`${v.id}${v.ver}`).slice(3, -1),
    categories: [], originalStartTimeZone: winOf(ev.tz), originalEndTimeZone: winOf(ev.tz), iCalUId: v.iCalUId, reminderMinutesBeforeStart: 15, isReminderOn: true, hasAttachments: false,
    subject: v.subject, bodyPreview: htmlToText(v.body.contentType === "html" ? v.body.content : escHtml(v.body.content)).slice(0, 255), importance: "normal", sensitivity: "normal",
    isAllDay: v.allDay, isCancelled: !!v.isCancelled, isOrganizer: v.response === "organizer", responseRequested: true, seriesMasterId: v.seriesMasterId ?? null, showAs: v.showAs,
    type: v.type, webLink: web, onlineMeetingUrl: null, isOnlineMeeting: false, onlineMeetingProvider: "unknown", allowNewTimeProposals: true,
    responseStatus: { response: v.response, time: v.response === "organizer" ? "0001-01-01T00:00:00Z" : iso(v.modified).slice(0, 19) + "Z" },
    body, start: t(v.startMs, v.startDay), end: t(v.endMs, v.endDay),
    location: { displayName: v.location ?? "", locationType: "default", uniqueIdType: "unknown", address: {}, coordinates: {} }, locations: v.location ? [{ displayName: v.location, locationType: "default", uniqueIdType: "unknown" }] : [],
    attendees: [], organizer: { emailAddress: { name: "Test User", address: "tickpane-test@example.com" } },
  };
  if (v.type === "seriesMaster") o.recurrence = recurrenceJson(ev);
  return o;
}
function selectOf(q, o) {
  if (!q.get("$select")) return o;
  const keep = new Set(["id", "@odata.etag", ...q.get("$select").split(",").map((s) => s.trim())]);
  return Object.fromEntries(Object.entries(o).filter(([k]) => keep.has(k)));
}
function viewOpts(prefer) {
  const name = prefer["outlook.timezone"] ?? "UTC";
  const iana = ianaOf(name);
  if (!iana) throw gErr(400, "InvalidTimeZone", `The time zone specified in the request, '${name}', is not valid.`);
  const bt = (prefer["outlook.body-content-type"] ?? "html").toLowerCase();
  if (bt !== "html" && bt !== "text") throw badRequest("Invalid outlook.body-content-type.", "ErrorInvalidParameter");
  return { tzName: name, iana, bodyType: bt };
}
function window_(q) {
  if (!q.has("startDateTime") || !q.has("endDateTime")) throw gErr(400, "ErrorInvalidParameter", "The parameters startDateTime and endDateTime are required.");
  const ws = parseGraphTime(q.get("startDateTime")), we = parseGraphTime(q.get("endDateTime"));
  if (Number.isNaN(ws) || Number.isNaN(we)) throw gErr(400, "ErrorInvalidParameter", "The start or end time is not valid.");
  if (we <= ws) throw gErr(400, "ErrorInvalidParameter", "The end time must be after the start time.");
  return [ws, we];
}
const applied = (prefer) => {
  const h = [];
  if (prefer["odata.maxpagesize"]) h.push(`odata.maxpagesize=${prefer["odata.maxpagesize"]}`);
  return h.length ? { "preference-applied": h.join(", ") } : {};
};
function calendarApi(method, segs, q, ctx) {
  needScope(ctx.grant, ["calendars.read", "calendars.readwrite"]);
  if (method !== "GET") throw methodNotAllowed();
  const { base, prefer } = ctx;
  if (segs[0] === "calendars" && segs.length === 1) return [200, pageList(base, "me/calendars", q, S.cals, parseTop(q, 10, 100), (c) => selectOf(q, calJson(c)))];
  let cal, rest;
  if (segs[0] === "calendars") { cal = S.cals.find((c) => c.id === segs[1]); if (!cal) throw itemNotFound(); rest = segs.slice(2); }
  else if (segs[0] === "calendar") { cal = defaultCal(); rest = segs.slice(1); }
  else if (segs[0] === "calendarView") { cal = defaultCal(); rest = segs; }
  else throw notFoundPath(segs[0]);
  if (rest.length === 0) return [200, selectOf(q, calJson(cal))];
  if (rest[0] === "calendarView" && rest.length === 2 && rest[1] === "delta" && segs[0] !== "calendars") return [200, calendarDelta(q, ctx), applied(prefer)];
  if (segs[0] === "calendarView" && segs.length === 2 && segs[1] === "delta") return [200, calendarDelta(q, ctx), applied(prefer)];
  if (rest[0] === "calendarView" && rest.length === 1) {
    const opts = viewOpts(prefer);
    const [ws, we] = window_(q);
    const views = viewsIn(cal.id, ws, we);
    const size = parseTop(q, Number(prefer["odata.maxpagesize"]) || 10, 1000);
    const pathPart = segs[0] === "calendars" ? `me/calendars/${enc(cal.id)}/calendarView` : segs[0] === "calendar" ? "me/calendar/calendarView" : "me/calendarView";
    return [200, pageList(base, pathPart, q, views, size, (v) => selectOf(q, eventJson(v, opts))), applied(prefer)];
  }
  throw notFoundPath(rest[0]);
}
function calendarDelta(q, ctx) {
  const opts = viewOpts(ctx.prefer);
  let size = Number(ctx.prefer["odata.maxpagesize"] ?? 10);
  if (!Number.isInteger(size) || size < 1) size = 10;
  size = Math.min(size, 1000);
  let since = -1, snap = S.ver, offset = 0, ws, we;
  if (q.get("$deltatoken")) {
    const j = decodeToken(q.get("$deltatoken"), "cd");
    if (j.v <= S.expiredUpTo) throw gErr(410, "syncStateNotFound", "The sync state generation is not found. The delta token is expired or invalid.");
    since = j.v; ws = j.ws; we = j.we;
  } else if (q.get("$skiptoken")) {
    const j = decodeToken(q.get("$skiptoken"), "cs");
    if (j.since >= 0 && j.since <= S.expiredUpTo) throw gErr(410, "syncStateNotFound", "The sync state generation is not found. The delta token is expired or invalid.");
    since = j.since; snap = j.snap; offset = j.o; ws = j.ws; we = j.we;
  } else [ws, we] = window_(q);
  const cal = defaultCal();
  const items = [];
  const push = (v) => items.push(v.deleted || !intersects(v, ws, we) ? { removed: v.id } : { v });
  if (since < 0) for (const v of viewsIn(cal.id, ws, we)) items.push({ v });
  else {
    for (const ev of S.events) {
      if (ev.cal !== cal.id) continue;
      if (!ev.rrule) { if (ev.ver > since) push(viewOf(ev)); continue; }
      const occ = expand(ev, we + 2 * DAY);
      if (ev.ver > since) occ.forEach(push);
      else occ.filter((v) => v.exception && v.exception.ver > since).forEach(push);
    }
    for (const g of S.evTombs) if (g.cal === cal.id && g.ver > since) items.push({ removed: g.id });
  }
  const slice = items.slice(offset, offset + size);
  const out = {
    "@odata.context": `${ctx.base}/v1.0/$metadata#Collection(event)`,
    value: slice.map((x) => (x.v ? eventJson(x.v, opts) : { id: x.removed, "@removed": { reason: "deleted" } })),
  };
  const link = `${ctx.base}/v1.0/me/calendarView/delta`;
  if (offset + size < items.length) out["@odata.nextLink"] = `${link}?$skiptoken=${b64url(JSON.stringify({ k: "cs", since, snap, o: offset + size, ws, we }))}`;
  else out["@odata.deltaLink"] = `${link}?$deltatoken=${b64url(JSON.stringify({ k: "cd", v: snap, ws, we, n: rnd(4) }))}`;
  return out;
}
function findEvent(calId, id) {
  const ev = S.events.find((e) => e.cal === calId && e.id === id);
  if (ev) return { ev, view: viewOf(ev) };
  for (const m of S.events) {
    if (m.cal !== calId || !m.rrule) continue;
    const v = expand(m, now() + 400 * DAY).find((x) => x.id === id);
    if (v) return { ev: m, view: v, stamp: v.stamp };
  }
  return null;
}

// ---------------------------------------------------------------- OAuth
function needScope(grant, anyOf) {
  if (!grant.scopes.some((s) => anyOf.includes(s))) throw accessDenied();
}
const esc = escHtml;
function htmlPage(res, status, title, bodyHtml, headers = {}) {
  const b = `<!doctype html><meta charset="utf-8"><title>${esc(title)}</title><body style="font-family:sans-serif;max-width:40em;margin:3em auto">${bodyHtml}</body>`;
  res.writeHead(status, { "content-type": "text/html; charset=utf-8", "content-length": Buffer.byteLength(b), date: new Date(now()).toUTCString(), ...headers });
  res.end(b);
}
function authError(res, code, message) {
  htmlPage(res, 400, `Sign in error`, `<h1>We couldn't sign you in</h1><p>AADSTS${code}: ${esc(message)}</p>`);
}
const GUID_RE = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
function tenantProblem(tenant) {
  const ok = ["common", "consumers", "organizations"].includes(tenant.toLowerCase()) || GUID_RE.test(tenant) || /^[a-z0-9.-]{1,253}$/i.test(tenant) && tenant.includes(".");
  if (!ok || (S.tenantOnly && S.tenantOnly.toLowerCase() !== tenant.toLowerCase())) return [90002, `Tenant '${tenant}' not found. Check to make sure you have the correct tenant ID and are signing into the correct cloud.`];
  return null;
}
function checkAuthRequest(q, tenant) {
  const tp = tenantProblem(tenant);
  if (tp) return tp;
  if (q.get("client_id") !== CLIENT_ID) return [700016, `Application with identifier '${q.get("client_id") ?? ""}' was not found in the directory.`];
  const ru = q.get("redirect_uri") ?? "";
  if (!/^http:\/\/localhost:\d+$/.test(ru)) return [50011, `The redirect URI '${ru}' specified in the request does not match the redirect URIs configured for the application. Use http://localhost:<port> with no path.`];
  if (q.get("response_type") !== "code") return [700054, "response_type 'code' is needed."];
  if (q.has("response_mode") && q.get("response_mode") !== "query") return [70000, "response_mode must be query."];
  if (q.get("code_challenge_method") !== "S256" || !q.get("code_challenge")) return [9000410, "PKCE is needed: code_challenge_method=S256 and code_challenge."];
  const scopes = (q.get("scope") ?? "").split(/\s+/).filter(Boolean).map(normScope);
  if (!scopes.length) return [900144, "The request body must contain the following parameter: 'scope'."];
  if (scopes.some((s) => !knownScope(s))) return [70011, "The provided value for the input parameter 'scope' is not valid."];
  if (!scopes.includes("offline_access")) return [70011, "The scope offline_access is needed."];
  return null;
}
function grantedFor(asked, mode) {
  let set = asked.filter((s) => s !== "offline_access");
  if (mode === "tasks-only") set = set.filter((s) => !s.startsWith("calendars."));
  if (mode === "calendar-only") set = set.filter((s) => !s.startsWith("tasks."));
  return set;
}
const answerScope = (scopes, short) => {
  const graph = scopes.filter((s) => s in CANON).map((s) => (short ? CANON[s] : GRAPH + CANON[s]));
  return [...graph, ...scopes.filter((s) => OTHER.includes(s) && s !== "offline_access")].join(" ");
};
function authLocation(q, mode, tenant) {
  const redirect = `${q.get("redirect_uri")}/`;
  const state = q.get("state") ?? "";
  const stateEnc = encodeURIComponent(state);
  const asked = (q.get("scope") ?? "").split(/\s+/).filter(Boolean).map(normScope);
  if (mode === "deny") return `${redirect}?error=access_denied&error_description=${encodeURIComponent("AADSTS65004: The user declined to consent to access the app.\r\nTrace ID: " + guid())}&state=${stateEnc}`;
  const code = `M.C5_BAY.2.U.${rnd(40)}`;
  S.secrets.add(code);
  S.codes.set(code, {
    clientId: q.get("client_id"), redirect: q.get("redirect_uri"), challenge: q.get("code_challenge"), scopes: grantedFor(asked, mode), asked, created: realNow(), used: false,
    noRefresh: mode === "no-refresh" || !asked.includes("offline_access"), short: mode === "short-scopes", noScope: mode === "no-scope", account: S.account, tenant,
  });
  const shownState = mode === "wrong-state" ? `wrong-${rnd(6)}` : state;
  return `${redirect}?code=${encodeURIComponent(code)}&state=${encodeURIComponent(shownState)}`;
}
function authorizePage(res, url, tenant, sub) {
  const q = url.searchParams;
  const problem = checkAuthRequest(q, tenant);
  if (problem) return authError(res, ...problem);
  const loc = (mode) => ({ location: authLocation(q, mode, tenant), "content-length": 0, date: new Date(now()).toUTCString(), "cache-control": "no-store" });
  if (sub === "allow" || sub === "deny") {
    res.writeHead(302, loc(sub === "deny" ? "deny" : "approve"));
    return res.end();
  }
  if (S.mode === "page") {
    const rest = esc(url.search);
    return htmlPage(res, 200, "Sign in (mock Microsoft)", `<h1>Mock Microsoft sign-in</h1><p>Tickpane asks for:</p><ul>${(q.get("scope") ?? "").split(/\s+/).map((s) => `<li>${esc(s)}</li>`).join("")}</ul><p><a href="/${esc(tenant)}/oauth2/v2.0/authorize/allow${rest}">Allow</a> &nbsp; <a href="/${esc(tenant)}/oauth2/v2.0/authorize/deny${rest}">Deny</a></p>`);
  }
  res.writeHead(302, loc(S.mode));
  res.end();
}
function issueAccess(grant) {
  const tok = `EwB${rnd(90)}`;
  S.secrets.add(tok);
  S.access.set(tok, { grant, expires: realNow() + S.ttl * 1000 });
  return tok;
}
function issueRefresh(grant) {
  const rt = `M.C5${rnd(100)}`;
  S.secrets.add(rt);
  S.refresh.set(rt, { grant, retired: false, expired: false });
  return rt;
}
function idToken(grant) {
  const part = (o) => b64url(JSON.stringify(o));
  const t = Math.floor(now() / 1000);
  const tid_ = grant.account === "work" ? WORK_TID : PERSONAL_TID;
  const tok = `${part({ alg: "none", typ: "JWT" })}.${part({ tid: tid_, aud: grant.clientId, ver: "2.0", iss: `https://login.microsoftonline.com/${tid_}/v2.0`, sub: "mock-subject", iat: t, nbf: t, exp: t + 3600 })}.`;
  S.secrets.add(tok);
  return tok;
}
function tokenAnswer(grant, withRefresh) {
  const out = { token_type: "Bearer" };
  if (!grant.noScope) out.scope = answerScope(grant.scopes, grant.short);
  out.expires_in = S.ttl;
  out.ext_expires_in = S.ttl;
  out.access_token = issueAccess(grant);
  if (withRefresh) out.refresh_token = issueRefresh(grant);
  if (grant.scopes.includes("openid")) out.id_token = idToken(grant);
  return out;
}
function tokenApi(form, tenant) {
  const tp = tenantProblem(tenant);
  if (tp) throw oauthErr(400, "invalid_request", tp[0], tp[1]);
  if (form.client_id !== CLIENT_ID) throw oauthErr(401, "invalid_client", 700016, `Application with identifier '${form.client_id ?? ""}' was not found in the directory.`);
  if (S.mode === "web-platform") throw oauthErr(401, "invalid_client", 7000218, "The request body must contain the following parameter: 'client_assertion' or 'client_secret'.");
  if (form.client_secret || form.client_assertion) throw oauthErr(400, "invalid_client", 700025, "Client is public so neither 'client_assertion' nor 'client_secret' should be presented.");
  if (form.grant_type === "authorization_code") {
    const c = S.codes.get(form.code ?? "");
    if (!c || c.used || realNow() - c.created > 120000 || c.clientId !== form.client_id) throw oauthErr(400, "invalid_grant", 70000, "The provided value for the 'code' parameter is not valid. The code has expired.");
    if (form.redirect_uri !== c.redirect) throw oauthErr(400, "invalid_grant", 50011, "The redirect URI specified in the request does not match the one used to get the code.");
    c.used = true;
    if (!form.code_verifier) throw oauthErr(400, "invalid_grant", 70008, "The code_verifier is missing.");
    if (crypto.createHash("sha256").update(form.code_verifier).digest("base64url") !== c.challenge) throw oauthErr(400, "invalid_grant", 70008, "The code_verifier does not match the code_challenge.");
    const grant = { id: rnd(6), clientId: c.clientId, scopes: c.scopes, short: c.short, noScope: c.noScope, account: c.account };
    return tokenAnswer(grant, !c.noRefresh);
  }
  if (form.grant_type === "refresh_token") {
    const r = S.refresh.get(form.refresh_token ?? "");
    if (!r || r.grant.clientId !== form.client_id) throw oauthErr(400, "invalid_grant", 70000, "The provided value for the 'refresh_token' is not valid.");
    if (r.expired) throw oauthErr(400, "invalid_grant", 700082, "The refresh token has expired due to inactivity.");
    if (r.retired) throw oauthErr(400, "invalid_grant", 70008, "The refresh token was already used and is no longer valid.");
    let scopes = r.grant.scopes;
    if (form.scope) scopes = scopes.filter((s) => form.scope.split(/\s+/).map(normScope).includes(s));
    if (S.strict) r.retired = true;
    return tokenAnswer({ ...r.grant, scopes }, true);
  }
  throw oauthErr(400, "unsupported_grant_type", 70003, "The app returned an unsupported grant type.");
}
function bearer(req) {
  const m = /^Bearer (.+)$/i.exec(req.headers.authorization ?? "");
  const a = m ? S.access.get(m[1]) : null;
  if (!a) throw unauth();
  if (realNow() >= a.expires) throw unauth(true);
  return a.grant;
}

// ---------------------------------------------------------------- failures
function takeFail(api) {
  const f = S.failQueue.find((x) => x.api === api && x.times > 0);
  if (f) f.times--;
  return f ?? null;
}
function failError(api, mode) {
  if (api === "oauth") {
    if (mode === "http500") return new HttpError(500, { error: "server_error", error_description: "AADSTS90033: A transient error has occurred. Please try again." });
    if (mode === "unauthorized") return oauthErr(401, "invalid_client", 700016, "Application was not found in the directory.");
    if (mode === "ratelimit") return new HttpError(429, { error: "temporarily_unavailable", error_description: "AADSTS90100: Too many requests." }, { "retry-after": "1" });
    if (mode === "interaction") return oauthErr(400, "interaction_required", 50076, "Due to a configuration change made by your administrator, you must use multi-factor authentication to access the resource.");
    if (mode === "consent") return oauthErr(400, "consent_required", 65001, "The user or administrator has not consented to use the application.");
    return oauthErr(400, "invalid_request", 900144, "The request body must contain the following parameter.");
  }
  if (mode === "http500") return gErr(500, "generalException", "An internal server error occurred.");
  if (mode === "unauthorized") return unauth(true);
  if (mode === "scope") return accessDenied();
  if (mode === "ratelimit") return gErr(429, "TooManyRequests", "Too many requests.", { "retry-after": "1" });
  if (mode === "unavailable") return gErr(503, "serviceNotAvailable", "The service is temporarily unavailable.", { "retry-after": "1" });
  if (mode === "mailbox") return gErr(404, "MailboxNotEnabledForRESTAPI", "The mailbox is either inactive, soft-deleted, or is hosted on-premise.");
  return gErr(500, "generalException", "An internal server error occurred.");
}
const notFoundPath = (seg) => gErr(404, "ResourceNotFound", `Resource not found for the segment '${seg}'.`);
const methodNotAllowed = () => gErr(405, "methodNotAllowed", "The HTTP method is not allowed for this resource.");

// ---------------------------------------------------------------- http plumbing
function send(res, status, obj, headers = {}) {
  const h = { date: new Date(now()).toUTCString(), "cache-control": "private", ...headers };
  if (status === 204 || obj === undefined) {
    res.writeHead(status, { ...h, "content-length": 0 });
    return res.end();
  }
  const b = JSON.stringify(obj);
  res.writeHead(status, { "content-type": "application/json; charset=utf-8", "content-length": Buffer.byteLength(b), ...h });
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
const SECRET_KEYS = new Set(["access_token", "refresh_token", "token", "code", "client_secret", "client_assertion", "code_verifier", "id_token"]);
function mask(v) {
  if (Array.isArray(v)) return v.map(mask);
  if (v && typeof v === "object") return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, SECRET_KEYS.has(k) ? "***" : mask(x)]));
  return v;
}
function logEntry(req, url, rawBody) {
  const query = mask(Object.fromEntries(url.searchParams));
  let body = null;
  const form = (req.headers["content-type"] ?? "").includes("x-www-form-urlencoded");
  if (rawBody) {
    try { body = mask(form ? Object.fromEntries(new URLSearchParams(rawBody)) : JSON.parse(rawBody)); } catch { body = "(not shown)"; }
  }
  const prefer = [].concat(req.headers.prefer ?? []).join(", ");
  const entry = { n: S.log.length + 1, time: iso(now()), method: req.method, path: url.pathname, query, prefer: prefer || null, body, authorization: req.headers.authorization ? "Bearer ***" : null, status: null };
  for (const k of SECRET_KEYS) {
    const v = url.searchParams.get(k);
    if (v) S.secrets.add(v);
  }
  const bearerTok = /^Bearer (.+)$/i.exec(req.headers.authorization ?? "");
  if (bearerTok) S.secrets.add(bearerTok[1]);
  if (rawBody && form) {
    const f = new URLSearchParams(rawBody);
    for (const k of SECRET_KEYS) if (f.get(k)) S.secrets.add(f.get(k));
  }
  S.log.push(entry);
  return entry;
}
function safeLog() {
  let text = JSON.stringify(S.log);
  for (const s of S.secrets) if (s.length >= 6) text = text.split(JSON.stringify(s).slice(1, -1)).join("***");
  return JSON.parse(text);
}

async function route(req, res) {
  const url = new URL(req.url, "http://127.0.0.1");
  const p = url.pathname;
  if (p.startsWith("/control/")) return control(res, url, p.slice(9));
  const rawBody = await readBody(req);
  const entry = logEntry(req, url, rawBody);
  let dropped = false;
  if (S.offline) { dropped = true; res.on("close", () => { entry.status = "dropped"; }); return req.socket.destroy(); }
  const writeHead = res.writeHead.bind(res);
  res.writeHead = (s, ...rest) => { entry.status = s; return writeHead(s, ...rest); };
  res.on("close", () => { if (dropped) entry.status = "dropped"; });
  if (S.slowMs) await sleep(S.slowMs);
  try {
    const om = /^\/([^/]+)\/oauth2\/v2\.0\/(authorize|token)(?:\/(allow|deny))?$/.exec(p);
    if (om) {
      const tenant = decodeURIComponent(om[1]);
      if (om[2] === "authorize") {
        if (req.method !== "GET") throw new HttpError(405, { error: "invalid_request" });
        return authorizePage(res, url, tenant, om[3]);
      }
      if (req.method !== "POST" || om[3]) throw new HttpError(405, { error: "invalid_request", error_description: "Use POST." });
      const f = takeFail("oauth");
      if (f) {
        if (f.mode === "drop") { dropped = true; return req.socket.destroy(); }
        const e = failError("oauth", f.mode);
        return send(res, e.status, e.body, e.headers);
      }
      const form = Object.fromEntries(new URLSearchParams(rawBody));
      return send(res, 200, tokenApi(form, tenant), { "cache-control": "no-store", pragma: "no-cache" });
    }
    if (!p.startsWith("/v1.0/")) throw gErr(404, "ResourceNotFound", "Resource not found for the segment.");
    const segs = p.slice(6).split("/").filter(Boolean).map((s) => decodeURIComponent(s));
    if (segs[0] !== "me") throw notFoundPath(segs[0] ?? "");
    const api = segs[1] === "todo" ? "todo" : ["calendars", "calendar", "calendarView"].includes(segs[1]) ? "calendar" : null;
    if (!api) throw notFoundPath(segs[1] ?? "");
    const f = takeFail(api);
    if (f) {
      if (f.mode === "drop") { dropped = true; return req.socket.destroy(); }
      const e = failError(api, f.mode);
      return send(res, e.status, e.body, e.headers);
    }
    const grant = bearer(req);
    let body = null;
    if (rawBody) {
      try { body = JSON.parse(rawBody); } catch { throw gErr(400, "invalidRequest", "Invalid JSON in the request body."); }
    }
    const ctx = { grant, prefer: preferOf(req), base: `http://${req.headers.host ?? `127.0.0.1:${PORT}`}` };
    const [status, obj, headers] = api === "todo"
      ? todoApi(req.method, segs.slice(2), url.searchParams, body, ctx)
      : calendarApi(req.method, segs.slice(1), url.searchParams, ctx);
    send(res, status, obj, headers);
  } catch (e) {
    if (e instanceof HttpError) return send(res, e.status, e.body, e.headers);
    throw e;
  }
}

// ---------------------------------------------------------------- controls
function control(res, url, name) {
  try { send(res, 200, controlRun(name, url.searchParams)); } catch (e) { send(res, 400, { error: String(e.message ?? e) }); }
}
function dueParam(s) {
  if (s === null || s === "" || s === "none") return null;
  const day = /^[+-]?\d+$/.test(s) ? dayPlus(Number(s)) : s;
  if (!validDay(day)) throw new Error(`bad date: ${s}`);
  return { dateTime: `${day}T00:00:00.0000000`, timeZone: GTB };
}
function whenParam(s, tz, allDay) {
  if (allDay) {
    if (/^[+-]?\d+$/.test(s)) return dayPlus(Number(s));
    if (validDay(s)) return s;
    throw new Error(`bad date: ${s}`);
  }
  let m = /^([+-]?\d+)@(\d{2}):(\d{2})$/.exec(s);
  if (m) return wallToInstant(wallAt(Number(m[1]), Number(m[2]), Number(m[3])), tz);
  if (/(Z|[+-]\d{2}:?\d{2})$/.test(s) || / \d{2}:\d{2}$/.test(s)) {
    const ms = parseGraphTime(s.length === 16 ? `${s}:00Z` : s);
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
  if (!ref || ref === "default") return S.lists.find((l) => l.wellknown === "defaultList") ?? S.lists[0];
  const l = S.lists.find((x) => x.id === ref || x.name === ref);
  if (!l) throw new Error(`no list ${ref}`);
  return l;
}
function calParam(q) {
  const ref = q.get("cal") ?? "default";
  const c = ref === "default" ? defaultCal() : S.cals.find((x) => x.id === ref || x.name === ref);
  if (!c) throw new Error(`no calendar ${ref}`);
  return c;
}
const onOff = (v) => v === "1" || v === "true";
function controlRun(name, q) {
  const ok = (o = {}) => ({ ok: true, ...o });
  switch (name) {
    case "state": return state();
    case "log": return safeLog();
    case "reset": init(); return ok();
    case "authorize": {
      const mode = q.get("mode") ?? "approve";
      if (mode === "work" || mode === "personal") S.account = mode;
      else {
        if (!["approve", "deny", "wrong-state", "no-refresh", "tasks-only", "calendar-only", "short-scopes", "no-scope", "web-platform", "page"].includes(mode)) throw new Error("unknown mode");
        S.mode = mode;
      }
      if (q.has("account")) {
        if (!["work", "personal"].includes(q.get("account"))) throw new Error("account: work or personal");
        S.account = q.get("account");
      }
      return ok({ mode: S.mode, account: S.account });
    }
    case "access-ttl": {
      const n = Number(q.get("seconds"));
      if (!Number.isFinite(n) || n < 0) throw new Error("seconds must be 0 or more");
      S.ttl = n;
      return ok({ seconds: n });
    }
    case "expire-refresh": for (const r of S.refresh.values()) r.expired = true; return ok();
    case "strict-rotation": S.strict = onOff(q.get("on")); return ok({ strict: S.strict });
    case "tenant": S.tenantOnly = q.get("only") || null; return ok({ only: S.tenantOnly });
    case "fail": {
      if (q.get("clear") === "1") { S.failQueue = []; return ok(); }
      const api = q.get("api"), mode = q.get("mode");
      if (!["oauth", "todo", "calendar"].includes(api)) throw new Error("api: oauth, todo or calendar");
      if (!["http500", "drop", "unauthorized", "scope", "ratelimit", "unavailable", "mailbox", "interaction", "consent"].includes(mode)) throw new Error("unknown mode");
      const times = Number(q.get("times") ?? 1);
      S.failQueue.push({ api, mode, times });
      return ok({ api, mode, times });
    }
    case "offline": S.offline = onOff(q.get("on")); return ok({ offline: S.offline });
    case "slow": S.slowMs = Math.max(0, Number(q.get("ms") ?? 0)); return ok({ ms: S.slowMs });
    case "clock": clockOffset = Number(q.get("offset_ms") ?? 0); return ok({ now: iso(now()) });
    case "odata":
      if (q.has("filter")) S.odata.filter = onOff(q.get("filter"));
      if (q.has("expand")) S.odata.expand = onOff(q.get("expand"));
      return ok({ odata: S.odata });
    case "due-style": S.dueUtc = onOff(q.get("utc")); return ok({ utc: S.dueUtc });
    case "completed-style": S.completedFull = onOff(q.get("full")); return ok({ full: S.completedFull });
    case "delta-expire": S.expiredUpTo = S.ver; bump(); return ok();
    case "edit": {
      const t = findTaskAny(q.get("id"));
      const b = {};
      if (q.has("title")) b.title = q.get("title");
      if (q.has("notes")) b.body = { content: q.get("notes"), contentType: "text" };
      if (q.has("due")) b.dueDateTime = dueParam(q.get("due"));
      if (q.has("status")) b.status = q.get("status");
      if (q.has("importance")) b.importance = q.get("importance");
      applyTaskFields(t, b);
      return ok({ task: taskJson(t, true) });
    }
    case "add": {
      const l = listByRef(q.get("list"));
      const t = addTask(l, q.get("title") ?? "New task", { notes: q.get("notes") ?? "", importance: q.get("importance") ?? "normal", createdAgo: 0 });
      if (q.has("due")) t.due = dueParam(q.get("due"));
      t.created = t.modified = now();
      t.ver = bump();
      return ok({ id: t.id, list: l.id });
    }
    case "delete": removeTask(findTaskAny(q.get("id"))); return ok();
    case "complete": applyTaskFields(findTaskAny(q.get("id")), { status: "completed" }); return ok();
    case "add-list": { const l = addList(q.get("title") ?? "New list"); return ok({ id: l.id }); }
    case "delete-list": {
      const l = listByRef(q.get("id"));
      S.lists = S.lists.filter((x) => x !== l);
      for (const t of [...S.tasks.values()]) if (t.list === l.id) removeTask(t);
      return ok();
    }
    case "add-step": {
      const t = findTaskAny(q.get("task"));
      const s = { id: tid(`step:${S.seq++}`), displayName: q.get("title") ?? "New step", isChecked: false, created: now(), checked: null };
      t.steps.push(s);
      t.modified = now(); t.ver = bump();
      return ok({ id: s.id });
    }
    case "check-step": {
      const t = findTaskAny(q.get("task"));
      const s = getStep(t, q.get("step"));
      s.isChecked = true; s.checked = now();
      t.modified = now(); t.ver = bump();
      return ok();
    }
    case "event-add": {
      const cal = calParam(q);
      const allDay = q.get("allDay") === "1";
      const tz = ianaOf(q.get("tz") ?? "") || BUC;
      const s = whenParam(q.get("start") ?? "+0@10:00", tz, allDay);
      const o = { subject: q.get("title") ?? "New event", allDay, tz };
      if (allDay) { o.s = s; o.e = q.has("end") ? whenParam(q.get("end"), tz, true) : dayStr(dayNum(s) + 1); }
      else { o.startMs = s; o.endMs = q.has("end") ? whenParam(q.get("end"), tz, false) : s + HOURS; }
      const ev = addEvent(cal.id, o);
      ev.created = ev.modified = now();
      ev.ver = bump();
      return ok({ id: ev.id, cal: cal.id });
    }
    case "event-edit": {
      const cal = calParam(q);
      const f = findEvent(cal.id, q.get("id"));
      if (!f) throw new Error("no such event");
      const v = f.view;
      const patch = {};
      if (q.has("title")) patch.subject = q.get("title");
      if (v.allDay) {
        if (q.has("start")) { patch.startDay = whenParam(q.get("start"), v.tz, true); patch.endDay = dayStr(dayNum(patch.startDay) + (dayNum(v.endDay) - dayNum(v.startDay))); }
        if (q.has("end")) patch.endDay = whenParam(q.get("end"), v.tz, true);
      } else {
        if (q.has("start")) { patch.startMs = whenParam(q.get("start"), v.tz, false); patch.endMs = patch.startMs + (v.endMs - v.startMs); }
        if (q.has("end")) patch.endMs = whenParam(q.get("end"), v.tz, false);
      }
      return ok({ ver: patchEvent(f, patch) });
    }
    case "event-delete": {
      const cal = calParam(q);
      const f = findEvent(cal.id, q.get("id"));
      if (!f) throw new Error("no such event");
      const ver = bump();
      if (f.stamp) f.ev.exceptions.set(f.stamp, { ...(f.ev.exceptions.get(f.stamp) ?? {}), deleted: true, ver, modified: now() });
      else {
        const ids = f.ev.rrule ? expand(f.ev, now() + 400 * DAY).map((v) => v.id) : [];
        S.events = S.events.filter((e) => e !== f.ev);
        for (const id of [f.ev.id, ...ids]) S.evTombs.push({ id, cal: cal.id, ver });
      }
      return ok({ ver });
    }
    case "decline": {
      const f = findEvent(calParam(q).id, q.get("id"));
      if (!f) throw new Error("no such event");
      return ok({ ver: patchEvent(f, { response: "declined" }) });
    }
    case "cancel": {
      const f = findEvent(calParam(q).id, q.get("id"));
      if (!f) throw new Error("no such event");
      const ver = bump();
      if (f.stamp) f.ev.exceptions.set(f.stamp, { ...(f.ev.exceptions.get(f.stamp) ?? {}), cancelled: true, ver, modified: now() });
      else { f.ev.isCancelled = true; f.ev.modified = now(); f.ev.ver = ver; }
      return ok({ ver });
    }
    default: throw new Error(`unknown control: ${name}`);
  }
}
function patchEvent(f, patch) {
  const ver = bump();
  if (f.stamp) f.ev.exceptions.set(f.stamp, { ...(f.ev.exceptions.get(f.stamp) ?? {}), ...patch, ver, modified: now() });
  else {
    Object.assign(f.ev, patch);
    f.ev.modified = now();
    f.ev.ver = ver;
  }
  return ver;
}
function state() {
  return {
    now: iso(now()), today: todayStr(), dstChange: dstChangeDay(BUC), authorizeMode: S.mode, account: S.account, accessTtl: S.ttl, strictRotation: S.strict, tenantOnly: S.tenantOnly,
    offline: S.offline, slowMs: S.slowMs, clockOffsetMs: clockOffset, odata: S.odata, dueUtc: S.dueUtc, completedFull: S.completedFull,
    failures: S.failQueue.filter((f) => f.times > 0), version: S.ver, deltaExpiredUpTo: S.expiredUpTo, demo: DEMO,
    client: { id: CLIENT_ID },
    tokens: { accessTokens: S.access.size, refreshTokens: S.refresh.size, codes: S.codes.size },
    lists: S.lists.map((l) => ({ ...listJson(l), open: openCount(l) })),
    tasks: S.lists.flatMap((l) => [...S.tasks.values()].filter((t) => t.list === l.id).map((t) => ({ ...taskJson(t, true), list: l.id }))),
    calendars: S.cals.map((c) => ({ ...calJson(c), events: S.events.filter((e) => e.cal === c.id).map((e) => ({ id: e.id, subject: e.subject, isCancelled: e.isCancelled, response: e.response, recurrence: e.rrule ? recurrenceJson(e) : null, start: e.allDay ? e.startDay : iso(e.startMs), end: e.allDay ? e.endDay : iso(e.endMs), tz: e.tz, exceptions: [...e.exceptions.keys()], iCalUId: e.iCalUId })) })),
  };
}

// ---------------------------------------------------------------- start
init();
const server = http.createServer((req, res) => {
  route(req, res).catch((e) => {
    console.error(e);
    if (!res.headersSent) send(res, 500, { error: { code: "generalException", message: "An internal server error occurred." } });
    else res.end();
  });
});
server.listen(PORT, "127.0.0.1", () => {
  console.log(`Mock Microsoft on http://127.0.0.1:${server.address().port}  (client ${CLIENT_ID}${DEMO ? ", demo data" : ""})`);
});
