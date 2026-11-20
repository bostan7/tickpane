// Checks tools/mock-google.mjs against the behaviour Tickpane's Google Tasks source and
// calendar rely on: OAuth (PKCE, codes, refresh, revoke, scopes), the Tasks API and
// the Calendar API with sync tokens, the failure modes and the log masking. Prints PASS or
// FAIL for each check and exits non-zero if any failed.
//   node tools/mock-google-check.mjs            starts its own mock on a free port
//   node tools/mock-google-check.mjs http://127.0.0.1:8789   uses a running one (it is
//                                               reset first and again at the end; the demo
//                                               checks need to start their own, so they are skipped)
// (Not named *.test.* on purpose: vitest would pick that up.)
import { spawn } from "node:child_process";
import crypto from "node:crypto";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const external = process.argv.slice(2).find((a) => /^https?:\/\//.test(a));
const children = [];
function start(extra = []) {
  const child = spawn(process.execPath, [path.join(here, "mock-google.mjs"), "0", ...extra], { stdio: ["ignore", "pipe", "inherit"] });
  children.push(child);
  return new Promise((resolve, reject) => {
    child.stdout.on("data", (d) => {
      const m = /on (http:\/\/127\.0\.0\.1:\d+)/.exec(String(d));
      if (m) resolve(m[1]);
    });
    child.on("exit", () => reject(new Error("mock exited early")));
    setTimeout(() => reject(new Error("mock did not start")), 10000);
  });
}

let BASE = "";
const CLIENT = "test-client.apps.googleusercontent.com";
const SECRET = "test-secret";
const REDIRECT = "http://127.0.0.1:51234";
const G = "https://www.googleapis.com/auth/";
const T = G + "tasks";
const CL = G + "calendar.calendarlist.readonly";
const CE = G + "calendar.events.readonly";
const PRIMARY = "tickpane-test@example.com";
const WORK = "work-test@group.calendar.google.com";
const HOLIDAYS = "en.romanian#holiday@group.v.calendar.google.com";
const BUSY = "colleague-busy@group.calendar.google.com";
const TEAM = "team-shared@group.calendar.google.com";
const BUC = "Europe/Bucharest";

let passed = 0;
let failed = 0;
function check(name, ok, detail = "") {
  if (ok) {
    passed++;
    console.log(`PASS  ${name}`);
  } else {
    failed++;
    console.log(`FAIL  ${name}${detail ? "  -> " + detail : ""}`);
  }
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const ctl = async (p) => (await fetch(BASE + "/control/" + p)).json();
const enc = encodeURIComponent;

async function api(method, p, { token, body, headers = {} } = {}) {
  const h = { ...headers };
  if (token) h.authorization = `Bearer ${token}`;
  let payload;
  if (body !== undefined) {
    h["content-type"] = "application/json";
    payload = typeof body === "string" ? body : JSON.stringify(body);
  }
  const r = await fetch(BASE + p, { method, headers: h, body: payload });
  const text = await r.text();
  let json = null;
  try { json = JSON.parse(text); } catch { /* empty or not json */ }
  return { status: r.status, json, headers: r.headers, text };
}
async function form(p, fields) {
  const r = await fetch(BASE + p, { method: "POST", headers: { "content-type": "application/x-www-form-urlencoded" }, body: new URLSearchParams(fields) });
  const text = await r.text();
  let json = null;
  try { json = JSON.parse(text); } catch { /* ignore */ }
  return { status: r.status, json, headers: r.headers, text };
}
const isGErr = (r, status, reason, gstatus) => r.status === status && r.json?.error?.code === status && r.json.error.errors?.[0]?.reason === reason && (gstatus === undefined || r.json.error.status === gstatus) && typeof r.json.error.message === "string";
const isOErr = (r, status, error) => r.status === status && r.json?.error === error && typeof r.json.error_description === "string";

function pkce() {
  const verifier = crypto.randomBytes(48).toString("base64url");
  return { verifier, challenge: crypto.createHash("sha256").update(verifier).digest("base64url") };
}
async function authorize({ scopes = [T, CL, CE], state = "state-1", redirect = REDIRECT, challenge, client = CLIENT, extra = {} } = {}) {
  const q = new URLSearchParams({ client_id: client, redirect_uri: redirect, response_type: "code", scope: scopes.join(" "), code_challenge: challenge, code_challenge_method: "S256", state, ...extra });
  const r = await fetch(`${BASE}/o/oauth2/v2/auth?${q}`, { redirect: "manual" });
  const loc = r.headers.get("location");
  return { status: r.status, loc, params: loc ? new URL(loc).searchParams : null, r };
}
// The whole sign-in: consent page, then the code exchange.
async function signIn(opts = {}) {
  const k = pkce();
  const a = await authorize({ ...opts, challenge: k.challenge });
  const code = a.params?.get("code");
  const t = await form("/token", { grant_type: "authorization_code", code: code ?? "", client_id: CLIENT, client_secret: SECRET, redirect_uri: REDIRECT, code_verifier: k.verifier });
  return { a, k, code, t, access: t.json?.access_token, refresh: t.json?.refresh_token, scope: t.json?.scope };
}
async function fresh() {
  await ctl("reset");
  const s = await signIn();
  return s.access;
}
const state = () => ctl("state");
const isoRe = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z$/;
const idRe = /^[A-Za-z0-9]{20,32}$/;

async function listAll(tok, listId, query) {
  const out = [];
  let pt = "";
  let pages = 0;
  do {
    const r = await api("GET", `/tasks/v1/lists/${listId}/tasks?maxResults=100${query ? "&" + query : ""}${pt ? "&pageToken=" + enc(pt) : ""}`, { token: tok });
    if (r.status !== 200) throw new Error(`list failed ${r.status} ${r.text}`);
    out.push(...(r.json.items ?? []));
    pt = r.json.nextPageToken ?? "";
    pages++;
  } while (pt);
  return { items: out, pages };
}
const evPath = (cal) => `/calendar/v3/calendars/${enc(cal)}/events`;
async function events(tok, cal, query = "") {
  return api("GET", `${evPath(cal)}${query ? "?" + query : ""}`, { token: tok });
}
async function eventsAll(tok, cal, query = "") {
  const out = [];
  let pt = "";
  let last;
  do {
    last = await events(tok, cal, `${query}${pt ? "&pageToken=" + enc(pt) : ""}`);
    if (last.status !== 200) throw new Error(`events failed ${last.status} ${last.text}`);
    out.push(...last.json.items);
    pt = last.json.nextPageToken ?? "";
  } while (pt);
  return { items: out, sync: last.json.nextSyncToken, last };
}
const offsetOf = (dt) => /([+-]\d{2}:\d{2})$/.exec(dt)?.[1];

try {
  BASE = external ?? (await start());
  await ctl("reset");

  // ============================================================ OAuth: consent page
  const k0 = pkce();
  check("consent: wrong client_id -> 400 page", (await authorize({ challenge: k0.challenge, client: "other.apps.googleusercontent.com" })).status === 400);
  check("consent: redirect_uri with a path -> 400", (await authorize({ challenge: k0.challenge, redirect: REDIRECT + "/cb" })).status === 400);
  check("consent: redirect_uri on another host -> 400", (await authorize({ challenge: k0.challenge, redirect: "http://example.com:5000" })).status === 400);
  check("consent: response_type=token -> 400", (await authorize({ challenge: k0.challenge, extra: { response_type: "token" } })).status === 400);
  check("consent: code_challenge_method=plain -> 400", (await authorize({ challenge: k0.challenge, extra: { code_challenge_method: "plain" } })).status === 400);
  check("consent: no code_challenge -> 400", (await authorize({ challenge: "" })).status === 400);
  check("consent: unknown scope -> 400", (await authorize({ challenge: k0.challenge, scopes: ["https://example.com/auth/nothing"] })).status === 400);
  check("consent: no scope -> 400", (await authorize({ challenge: k0.challenge, scopes: [] })).status === 400);
  const ap = await authorize({ challenge: k0.challenge, state: "abc 123&x" });
  check("approve: 302 to the loopback with state, code and scope", ap.status === 302 && ap.loc.startsWith(REDIRECT + "?") && ap.params.get("state") === "abc 123&x" && !!ap.params.get("code") && ap.params.get("scope") === [T, CL, CE].join(" "), ap.loc);
  check("approve: the redirect has no path (http://127.0.0.1:<port>?...)", /^http:\/\/127\.0\.0\.1:\d+\?/.test(ap.loc));
  await ctl("authorize?mode=deny");
  const dn = await authorize({ challenge: k0.challenge, state: "s9" });
  check("deny: error=access_denied with the state", dn.status === 302 && dn.params.get("error") === "access_denied" && dn.params.get("state") === "s9" && !dn.params.get("code"));
  await ctl("authorize?mode=partial-tasks");
  const pt = await authorize({ challenge: k0.challenge });
  check("partial-tasks: only the Tasks scope granted", pt.params.get("scope") === T, pt.params.get("scope"));
  await ctl("authorize?mode=partial-calendar");
  const pc = await authorize({ challenge: k0.challenge });
  check("partial-calendar: only the two calendar scopes granted", pc.params.get("scope") === [CL, CE].join(" "), pc.params.get("scope"));
  await ctl("authorize?mode=calendar-events-only");
  const ce = await authorize({ challenge: k0.challenge });
  check("calendar-events-only: no calendarlist scope", ce.params.get("scope") === [T, CE].join(" "), ce.params.get("scope"));
  await ctl("authorize?mode=partial-tasks");
  const pn = await authorize({ challenge: k0.challenge, scopes: [CL, CE] });
  check("partial-tasks asked only Calendar -> access_denied", pn.params.get("error") === "access_denied");
  await ctl("authorize?mode=wrong-state");
  const ws = await authorize({ challenge: k0.challenge, state: "mine" });
  check("wrong-state: a different state comes back", ws.params.get("state") !== "mine" && !!ws.params.get("code"));
  await ctl("authorize?mode=page");
  const pg = await fetch(`${BASE}/o/oauth2/v2/auth?${new URLSearchParams({ client_id: CLIENT, redirect_uri: REDIRECT, response_type: "code", scope: T, code_challenge: k0.challenge, code_challenge_method: "S256", state: "pp" })}`, { redirect: "manual" });
  const pgText = await pg.text();
  check("page: 200 HTML with Allow and Deny", pg.status === 200 && /text\/html/.test(pg.headers.get("content-type")) && pgText.includes("Allow") && pgText.includes("Deny"));
  const allowHref = /href="([^"]*\/allow[^"]*)"/.exec(pgText)?.[1].replaceAll("&amp;", "&");
  const denyHref = /href="([^"]*\/deny[^"]*)"/.exec(pgText)?.[1].replaceAll("&amp;", "&");
  const al = await fetch(BASE + allowHref, { redirect: "manual" });
  check("page: the Allow link redirects with a code", al.status === 302 && new URL(al.headers.get("location")).searchParams.has("code"));
  const dl = await fetch(BASE + denyHref, { redirect: "manual" });
  check("page: the Deny link redirects with access_denied", dl.status === 302 && new URL(dl.headers.get("location")).searchParams.get("error") === "access_denied");
  check("authorize mode: unknown value -> 400", (await fetch(BASE + "/control/authorize?mode=nope")).status === 400);

  // ============================================================ OAuth: token
  await ctl("reset");
  const s1 = await signIn();
  check("token: code + right verifier -> access and refresh token", s1.t.status === 200 && !!s1.access && !!s1.refresh && s1.t.json.token_type === "Bearer", s1.t.text);
  check("token: expires_in is 3599", s1.t.json.expires_in === 3599);
  check("token: scope lists the three granted scopes", s1.scope === [T, CL, CE].join(" "));
  check("token: Cache-Control no-store and a Date header", s1.t.headers.get("cache-control") === "no-store" && !!s1.t.headers.get("date"));
  const again = await form("/token", { grant_type: "authorization_code", code: s1.code, client_id: CLIENT, client_secret: SECRET, redirect_uri: REDIRECT, code_verifier: s1.k.verifier });
  check("token: a used code -> invalid_grant", isOErr(again, 400, "invalid_grant"));
  const k2 = pkce();
  const a2 = await authorize({ challenge: k2.challenge });
  const badV = await form("/token", { grant_type: "authorization_code", code: a2.params.get("code"), client_id: CLIENT, client_secret: SECRET, redirect_uri: REDIRECT, code_verifier: pkce().verifier });
  check("token: wrong verifier -> invalid_grant", isOErr(badV, 400, "invalid_grant") && /verifier/i.test(badV.json.error_description));
  const retry = await form("/token", { grant_type: "authorization_code", code: a2.params.get("code"), client_id: CLIENT, client_secret: SECRET, redirect_uri: REDIRECT, code_verifier: k2.verifier });
  check("token: a code is spent by a failed verifier too", isOErr(retry, 400, "invalid_grant"));
  const k3 = pkce();
  const a3 = await authorize({ challenge: k3.challenge });
  check("token: missing verifier -> invalid_grant", isOErr(await form("/token", { grant_type: "authorization_code", code: a3.params.get("code"), client_id: CLIENT, client_secret: SECRET, redirect_uri: REDIRECT }), 400, "invalid_grant"));
  const a4 = await authorize({ challenge: k3.challenge });
  check("token: the plain verifier as challenge is not accepted (S256 only)", isOErr(await form("/token", { grant_type: "authorization_code", code: a4.params.get("code"), client_id: CLIENT, client_secret: SECRET, redirect_uri: REDIRECT, code_verifier: k3.challenge }), 400, "invalid_grant"));
  const k5 = pkce();
  const a5 = await authorize({ challenge: k5.challenge });
  check("token: wrong client secret -> 401 invalid_client", isOErr(await form("/token", { grant_type: "authorization_code", code: a5.params.get("code"), client_id: CLIENT, client_secret: "nope", redirect_uri: REDIRECT, code_verifier: k5.verifier }), 401, "invalid_client"));
  check("token: wrong client id -> 401 invalid_client", isOErr(await form("/token", { grant_type: "authorization_code", code: a5.params.get("code"), client_id: "x.apps.googleusercontent.com", client_secret: SECRET, redirect_uri: REDIRECT, code_verifier: k5.verifier }), 401, "invalid_client"));
  check("token: another redirect_uri -> redirect_uri_mismatch", isOErr(await form("/token", { grant_type: "authorization_code", code: a5.params.get("code"), client_id: CLIENT, client_secret: SECRET, redirect_uri: "http://127.0.0.1:1", code_verifier: k5.verifier }), 400, "redirect_uri_mismatch"));
  const ok5 = await form("/token", { grant_type: "authorization_code", code: a5.params.get("code"), client_id: CLIENT, client_secret: SECRET, redirect_uri: REDIRECT, code_verifier: k5.verifier });
  check("token: the failures before the verifier did not spend the code", ok5.status === 200);
  check("token: unknown grant_type -> 400", isOErr(await form("/token", { grant_type: "password", client_id: CLIENT, client_secret: SECRET }), 400, "unsupported_grant_type"));
  check("token: unknown code -> invalid_grant", isOErr(await form("/token", { grant_type: "authorization_code", code: "nope", client_id: CLIENT, client_secret: SECRET, redirect_uri: REDIRECT, code_verifier: "x" }), 400, "invalid_grant"));
  check("token: GET -> 405", (await fetch(BASE + "/token")).status === 405);

  // refresh
  const rf = await form("/token", { grant_type: "refresh_token", refresh_token: s1.refresh, client_id: CLIENT, client_secret: SECRET });
  check("refresh: new access token, same scope, no new refresh token", rf.status === 200 && rf.json.access_token && rf.json.access_token !== s1.access && rf.json.scope === s1.scope && !rf.json.refresh_token && rf.json.expires_in === 3599);
  check("refresh: wrong secret -> 401 invalid_client", isOErr(await form("/token", { grant_type: "refresh_token", refresh_token: s1.refresh, client_id: CLIENT, client_secret: "bad" }), 401, "invalid_client"));
  check("refresh: unknown token -> invalid_grant", isOErr(await form("/token", { grant_type: "refresh_token", refresh_token: "1//nope", client_id: CLIENT, client_secret: SECRET }), 400, "invalid_grant"));
  await ctl("authorize?mode=no-refresh");
  const nr = await signIn();
  check("no-refresh: the token answer has no refresh_token", nr.t.status === 200 && !nr.t.json.refresh_token && !!nr.access);
  await ctl("authorize?mode=approve");
  const s2 = await signIn();
  await ctl("expire-refresh");
  const ex = await form("/token", { grant_type: "refresh_token", refresh_token: s2.refresh, client_id: CLIENT, client_secret: SECRET });
  check("expire-refresh: the refresh token -> invalid_grant (expired or revoked)", isOErr(ex, 400, "invalid_grant") && /expired or revoked/i.test(ex.json.error_description));
  check("expire-refresh: an older refresh token too", isOErr(await form("/token", { grant_type: "refresh_token", refresh_token: s1.refresh, client_id: CLIENT, client_secret: SECRET }), 400, "invalid_grant"));
  check("expire-refresh: a new sign-in works again", (await signIn()).t.status === 200);
  // revoke
  const s3 = await signIn();
  const rv = await form("/revoke", { token: s3.refresh });
  check("revoke: refresh token -> 200", rv.status === 200);
  check("revoke: then refresh -> invalid_grant", isOErr(await form("/token", { grant_type: "refresh_token", refresh_token: s3.refresh, client_id: CLIENT, client_secret: SECRET }), 400, "invalid_grant"));
  check("revoke: its access token is dead too (401)", (await api("GET", "/tasks/v1/users/@me/lists", { token: s3.access })).status === 401);
  check("revoke: a second time -> 400 invalid_token", isOErr(await form("/revoke", { token: s3.refresh }), 400, "invalid_token"));
  check("revoke: unknown token -> 400 invalid_token", isOErr(await form("/revoke", { token: "nope" }), 400, "invalid_token"));
  const s4 = await signIn();
  check("revoke: ?token= in the query works", (await fetch(`${BASE}/revoke?token=${enc(s4.refresh)}`, { method: "POST" })).status === 200);
  const s5 = await signIn();
  await form("/revoke", { token: s5.access });
  check("revoke: revoking an access token revokes the sign-in", isOErr(await form("/token", { grant_type: "refresh_token", refresh_token: s5.refresh, client_id: CLIENT, client_secret: SECRET }), 400, "invalid_grant"));

  // access-ttl
  const s6 = await signIn();
  await ctl("access-ttl?seconds=1");
  const r1 = await form("/token", { grant_type: "refresh_token", refresh_token: s6.refresh, client_id: CLIENT, client_secret: SECRET });
  check("access-ttl: expires_in follows the setting", r1.json.expires_in === 1);
  check("access-ttl: the token works at first", (await api("GET", "/tasks/v1/users/@me/lists", { token: r1.json.access_token })).status === 200);
  await sleep(1300);
  const late = await api("GET", "/tasks/v1/users/@me/lists", { token: r1.json.access_token });
  check("access-ttl: 401 UNAUTHENTICATED after it ran out", isGErr(late, 401, "authError", "UNAUTHENTICATED"));
  check("access-ttl: the earlier 3599 s token still works", (await api("GET", "/tasks/v1/users/@me/lists", { token: s6.access })).status === 200);
  await ctl("access-ttl?seconds=3599");

  // 401 and scopes
  check("no Authorization header -> 401 with WWW-Authenticate", (await api("GET", "/tasks/v1/users/@me/lists")).status === 401 && /Bearer/.test((await api("GET", "/tasks/v1/users/@me/lists")).headers.get("www-authenticate") ?? ""));
  check("unknown bearer -> 401 on Tasks", isGErr(await api("GET", "/tasks/v1/users/@me/lists", { token: "ya29.nope" }), 401, "authError", "UNAUTHENTICATED"));
  check("unknown bearer -> 401 on Calendar", isGErr(await api("GET", "/calendar/v3/users/me/calendarList", { token: "ya29.nope" }), 401, "authError"));
  await ctl("authorize?mode=partial-calendar");
  const calOnly = await signIn();
  const taskOnlyMode = await ctl("authorize?mode=partial-tasks");
  const tasksOnly = await signIn();
  await ctl("authorize?mode=calendar-events-only");
  const evOnly = await signIn({ scopes: [CL, CE] });
  await ctl("authorize?mode=approve");
  const listOnly = await signIn({ scopes: [CL] });
  const tasksReadOnly = await signIn({ scopes: [G + "tasks.readonly"] });
  check("scope: calendar-only token -> Tasks 403 insufficientPermissions", isGErr(await api("GET", "/tasks/v1/users/@me/lists", { token: calOnly.access }), 403, "insufficientPermissions", "PERMISSION_DENIED"));
  check("scope: calendar-only token -> calendarList 200", (await api("GET", "/calendar/v3/users/me/calendarList", { token: calOnly.access })).status === 200);
  check("scope: calendar-only token -> events 200", (await events(calOnly.access, PRIMARY)).status === 200);
  check("scope: tasks-only token -> calendarList 403", isGErr(await api("GET", "/calendar/v3/users/me/calendarList", { token: tasksOnly.access }), 403, "insufficientPermissions"));
  check("scope: tasks-only token -> events 403", isGErr(await events(tasksOnly.access, PRIMARY), 403, "insufficientPermissions"));
  check("scope: tasks-only token -> Tasks 200", (await api("GET", "/tasks/v1/users/@me/lists", { token: tasksOnly.access })).status === 200);
  check("scope: events-only token -> calendarList 403", isGErr(await api("GET", "/calendar/v3/users/me/calendarList", { token: evOnly.access }), 403, "insufficientPermissions"));
  check("scope: events-only token -> events 200", (await events(evOnly.access, PRIMARY)).status === 200);
  check("scope: calendarlist-only token -> events 403", isGErr(await events(listOnly.access, PRIMARY), 403, "insufficientPermissions"));
  check("scope: tasks.readonly reads but cannot write", (await api("GET", "/tasks/v1/users/@me/lists", { token: tasksReadOnly.access })).status === 200 && (await api("POST", "/tasks/v1/lists/@default/tasks", { token: tasksReadOnly.access, body: { title: "x" } })).status === 403);

  // ============================================================ Tasks
  const tok = await fresh();
  const L = await api("GET", "/tasks/v1/users/@me/lists", { token: tok });
  check("lists: kind, three lists in order", L.status === 200 && L.json.kind === "tasks#taskLists" && L.json.items.map((l) => l.title).join() === "My Tasks,Work,Shopping");
  const [myL, workL, shopL] = L.json.items;
  check("lists: ids are 20-32 letters and digits", L.json.items.every((l) => idRe.test(l.id)));
  check("lists: fields kind, etag, updated, selfLink", L.json.items.every((l) => l.kind === "tasks#taskList" && l.etag && isoRe.test(l.updated) && l.selfLink.endsWith(`/users/@me/lists/${l.id}`)));
  check("lists: Date header present", !!L.headers.get("date"));
  check("lists: maxResults=2 pages with nextPageToken", (await api("GET", "/tasks/v1/users/@me/lists?maxResults=2", { token: tok })).json.nextPageToken !== undefined);
  check("lists: maxResults=101 -> 400", isGErr(await api("GET", "/tasks/v1/users/@me/lists?maxResults=101", { token: tok }), 400, "invalid", "INVALID_ARGUMENT"));
  check("lists: maxResults=0 -> 400", (await api("GET", "/tasks/v1/users/@me/lists?maxResults=0", { token: tok })).status === 400);
  const defaultTasks = await api("GET", "/tasks/v1/lists/@default/tasks", { token: tok });
  check("tasks: default page size is 20 with a nextPageToken", defaultTasks.json.items.length === 20 && !!defaultTasks.json.nextPageToken && defaultTasks.json.kind === "tasks#tasks");
  check("tasks: @default is the first list", (await api("GET", `/tasks/v1/lists/${myL.id}/tasks`, { token: tok })).json.items[0].id === defaultTasks.json.items[0].id);
  const open = await listAll(tok, myL.id, "showCompleted=false&showHidden=false&showDeleted=false");
  check("tasks: 120 open tasks over two pages of 100", open.items.length === 120 && open.pages === 2, `${open.items.length} in ${open.pages}`);
  check("tasks: no duplicate ids across pages", new Set(open.items.map((t) => t.id)).size === 120);
  check("tasks: the first page of 100 has a nextPageToken, the last has none", (await api("GET", `/tasks/v1/lists/${myL.id}/tasks?maxResults=100&showCompleted=false`, { token: tok })).json.nextPageToken !== undefined);
  check("tasks: ids are 20-32 letters and digits", open.items.every((t) => idRe.test(t.id)));
  check("tasks: every open task has kind, etag, title, updated, selfLink, position, status, links, webViewLink", open.items.every((t) => t.kind === "tasks#task" && t.etag && typeof t.title === "string" && isoRe.test(t.updated) && t.selfLink.includes(`/lists/${myL.id}/tasks/${t.id}`) && /^\d{20}$/.test(t.position) && t.status === "needsAction" && Array.isArray(t.links) && t.webViewLink === `https://tasks.google.com/task/${t.id}`));
  check("tasks: open tasks have no completed/deleted/hidden", open.items.every((t) => !t.completed && !t.deleted && !t.hidden));
  check("tasks: due is always midnight UTC with milliseconds", open.items.filter((t) => t.due).length > 10 && open.items.filter((t) => t.due).every((t) => /^\d{4}-\d{2}-\d{2}T00:00:00\.000Z$/.test(t.due)));
  const st0 = await state();
  const today = st0.today;
  const dayShift = (s, k) => new Date(Date.parse(s + "T00:00:00Z") + k * 86400000).toISOString().slice(0, 10);
  const dueDays = new Set(open.items.filter((t) => t.due).map((t) => t.due.slice(0, 10)));
  check("tasks: there are overdue, today, tomorrow and next-week tasks", dueDays.has(dayShift(today, -3)) && dueDays.has(today) && dueDays.has(dayShift(today, 1)) && dueDays.has(dayShift(today, 7)));
  check("tasks: some have no date", open.items.some((t) => !t.due));
  check("tasks: a note with a link and a Romanian line", open.items.some((t) => t.notes?.includes("https://example.com/") && /[ăîșț]/.test(t.notes)));
  const parent = open.items.find((t) => t.title === "Plan the weekend trip");
  const subs = open.items.filter((t) => t.parent === parent.id);
  const nested = open.items.filter((t) => subs.some((s) => s.id === t.parent));
  check("tasks: a parent with two subtasks and a nested one", subs.length === 2 && nested.length === 1);
  const idx = (id) => open.items.findIndex((t) => t.id === id);
  check("tasks: children come right after their parent", idx(subs[0].id) === idx(parent.id) + 1);
  const withLinks = open.items.find((t) => t.links.length);
  check("tasks: links entries have type, description, link", withLinks?.links[0].type === "email" && !!withLinks.links[0].link);
  const everything = await listAll(tok, myL.id, "");
  check("tasks: showCompleted defaults to true (completed tasks come too)", everything.items.some((t) => t.status === "completed") && everything.items.length === 123, String(everything.items.length));
  const completed = everything.items.filter((t) => t.status === "completed");
  check("tasks: a completed task has a completed time, ...Z", completed.every((t) => isoRe.test(t.completed)));
  const hiddenW = await listAll(tok, workL.id, "showCompleted=true&showHidden=true");
  const shownW = await listAll(tok, workL.id, "showCompleted=true");
  check("tasks: showHidden=true adds the hidden completed task", hiddenW.items.some((t) => t.hidden && t.title === "Old finished task") && !shownW.items.some((t) => t.title === "Old finished task"));
  const delS = await listAll(tok, shopL.id, "showDeleted=true");
  const noDelS = await listAll(tok, shopL.id, "");
  check("tasks: showDeleted=true adds the deleted task (deleted:true)", delS.items.some((t) => t.deleted === true && t.title === "Cancelled purchase") && !noDelS.items.some((t) => t.title === "Cancelled purchase"));
  const midnight = `${today}T00:00:00.000Z`;
  const cmin = (await Promise.all([myL, workL, shopL].map((l) => listAll(tok, l.id, `showCompleted=true&showHidden=true&completedMin=${enc(dayShift(today, -1) + "T22:00:00.000Z")}`)))).flatMap((r) => r.items);
  check("tasks: completedMin finds the three tasks completed today", cmin.length === 3 && cmin.every((t) => t.status === "completed"), String(cmin.length));
  const cmax = await listAll(tok, myL.id, `showCompleted=true&completedMax=${enc(dayShift(today, -1) + "T22:00:00.000Z")}`);
  check("tasks: completedMax finds the one done days ago", cmax.items.length === 1 && cmax.items[0].title === "Book the flights");
  const nowIso = st0.now;
  check("tasks: updatedMin in the future returns nothing", (await api("GET", `/tasks/v1/lists/${myL.id}/tasks?updatedMin=${enc(new Date(Date.parse(nowIso) + 60000).toISOString())}`, { token: tok })).json.items === undefined);
  check("tasks: updatedMin in the past returns tasks", (await listAll(tok, myL.id, `updatedMin=${enc(new Date(Date.parse(nowIso) - 30 * 86400000).toISOString())}`)).items.length > 100);
  check("tasks: bad updatedMin -> 400", (await api("GET", `/tasks/v1/lists/${myL.id}/tasks?updatedMin=yesterday`, { token: tok })).status === 400);
  check("tasks: dueMin/dueMax filter by due", (await listAll(tok, myL.id, `dueMin=${enc(dayShift(today, 7) + "T00:00:00.000Z")}&dueMax=${enc(dayShift(today, 7) + "T00:00:00.000Z")}`)).items.every((t) => t.due.startsWith(dayShift(today, 7))));
  check("tasks: showCompleted=maybe -> 400", (await api("GET", `/tasks/v1/lists/${myL.id}/tasks?showCompleted=maybe`, { token: tok })).status === 400);
  check("tasks: maxResults=101 -> 400", (await api("GET", `/tasks/v1/lists/${myL.id}/tasks?maxResults=101`, { token: tok })).status === 400);
  check("tasks: a bad pageToken -> 400", (await api("GET", `/tasks/v1/lists/${myL.id}/tasks?pageToken=zzz`, { token: tok })).status === 400);
  check("tasks: unknown list -> 404 notFound", isGErr(await api("GET", "/tasks/v1/lists/nope/tasks", { token: tok }), 404, "notFound", "NOT_FOUND"));
  check("tasks: unknown path -> 404", (await api("GET", "/tasks/v1/whatever", { token: tok })).status === 404);

  // writes
  const ins = await api("POST", `/tasks/v1/lists/${myL.id}/tasks`, { token: tok, body: { title: "Write the mock check", due: "2026-12-24T15:30:00.000Z", notes: "with notes" } });
  check("insert: returns the task with a dateless due (T00:00:00.000Z)", ins.status === 200 && ins.json.due === "2026-12-24T00:00:00.000Z" && ins.json.title === "Write the mock check" && ins.json.notes === "with notes" && ins.json.status === "needsAction" && idRe.test(ins.json.id));
  check("insert: lands at the top of the list", (await api("GET", `/tasks/v1/lists/${myL.id}/tasks?maxResults=1`, { token: tok })).json.items[0].id === ins.json.id);
  const tid = ins.json.id;
  const tp = `/tasks/v1/lists/${myL.id}/tasks/${tid}`;
  const sub = await api("POST", `/tasks/v1/lists/${myL.id}/tasks?parent=${tid}`, { token: tok, body: { title: "A subtask" } });
  check("insert: ?parent= makes a subtask", sub.json.parent === tid);
  const sub2 = await api("POST", `/tasks/v1/lists/${myL.id}/tasks?parent=${tid}&previous=${sub.json.id}`, { token: tok, body: { title: "Second subtask" } });
  check("insert: ?previous= places it after that sibling", sub2.json.position > sub.json.position && sub2.json.position.length === 20);
  const g1 = await api("GET", tp, { token: tok });
  check("get: one task", g1.status === 200 && g1.json.id === tid);
  const p1 = await api("PATCH", tp, { token: tok, body: { title: "Renamed", due: "2026-12-25T23:59:00Z" } });
  check("patch: title and due (time dropped)", p1.status === 200 && p1.json.title === "Renamed" && p1.json.due === "2026-12-25T00:00:00.000Z");
  check("patch: updated moves forward", Date.parse(p1.json.updated) >= Date.parse(ins.json.updated) && isoRe.test(p1.json.updated));
  check("patch: due null clears it", (await api("PATCH", tp, { token: tok, body: { due: null } })).json.due === undefined);
  check("patch: a bad due -> 400", (await api("PATCH", tp, { token: tok, body: { due: "soon" } })).status === 400);
  const p2 = await api("PATCH", tp, { token: tok, body: { status: "completed" } });
  check("patch: status completed sets completed", p2.json.status === "completed" && isoRe.test(p2.json.completed));
  const p3 = await api("PATCH", tp, { token: tok, body: { status: "needsAction", completed: null } });
  check("patch: status needsAction clears completed", p3.json.status === "needsAction" && p3.json.completed === undefined);
  check("patch: a bad status -> 400", (await api("PATCH", tp, { token: tok, body: { status: "done" } })).status === 400);
  check("patch: title of 1024 characters is fine", (await api("PATCH", tp, { token: tok, body: { title: "a".repeat(1024) } })).status === 200);
  check("patch: title of 1025 characters -> 400", isGErr(await api("PATCH", tp, { token: tok, body: { title: "a".repeat(1025) } }), 400, "invalid"));
  check("patch: notes of 8192 characters are fine", (await api("PATCH", tp, { token: tok, body: { notes: "n".repeat(8192) } })).status === 200);
  check("patch: notes of 8193 characters -> 400", isGErr(await api("PATCH", tp, { token: tok, body: { notes: "n".repeat(8193) } }), 400, "invalid"));
  check("patch: notes null clears them", (await api("PATCH", tp, { token: tok, body: { notes: null } })).json.notes === undefined);
  check("insert: a title of 1025 characters -> 400", (await api("POST", `/tasks/v1/lists/${myL.id}/tasks`, { token: tok, body: { title: "t".repeat(1025) } })).status === 400);
  check("patch: bad JSON -> 400 parseError", isGErr(await api("PATCH", tp, { token: tok, body: "{nope" }), 400, "parseError"));
  // move
  const mv1 = await api("POST", `${tp}/move?previous=${open.items[0].id}`, { token: tok });
  check("move: within the list (after a sibling)", mv1.status === 200 && mv1.json.position > open.items[0].position && !mv1.json.parent, mv1.text);
  const mv2 = await api("POST", `${tp}/move?parent=${open.items[0].id}`, { token: tok });
  check("move: under another parent", mv2.json.parent === open.items[0].id);
  const mv3 = await api("POST", `${tp}/move`, { token: tok });
  check("move: without parent makes it top level again", mv3.json.parent === undefined);
  const mv4 = await api("POST", `${tp}/move?destinationTasklist=${workL.id}`, { token: tok });
  check("move: to another list", mv4.status === 200 && (await api("GET", `/tasks/v1/lists/${workL.id}/tasks/${tid}`, { token: tok })).status === 200 && (await api("GET", tp, { token: tok })).status === 404);
  const subMoved = await api("GET", `/tasks/v1/lists/${workL.id}/tasks/${sub.json.id}`, { token: tok });
  check("move: its subtasks move with it", subMoved.status === 200 && subMoved.json.parent === tid);
  const rep = open.items.find((t) => t.title === "Take out the bins");
  check("move: the repeating task to another list -> 400", isGErr(await api("POST", `/tasks/v1/lists/${myL.id}/tasks/${rep.id}/move?destinationTasklist=${workL.id}`, { token: tok }), 400, "invalid"));
  check("move: the repeating task inside its list is fine", (await api("POST", `/tasks/v1/lists/${myL.id}/tasks/${rep.id}/move`, { token: tok })).status === 200);
  check("move: to an unknown list -> 404", (await api("POST", `/tasks/v1/lists/${workL.id}/tasks/${tid}/move?destinationTasklist=nope`, { token: tok })).status === 404);
  // delete
  const wtp = `/tasks/v1/lists/${workL.id}/tasks/${tid}`;
  const del = await api("DELETE", wtp, { token: tok });
  check("delete: 204 with no body", del.status === 204 && del.text === "");
  check("delete: gone from the default listing", !(await listAll(tok, workL.id, "")).items.some((t) => t.id === tid));
  const delList = await listAll(tok, workL.id, "showDeleted=true");
  check("delete: listed with showDeleted (deleted:true), subtasks too", delList.items.find((t) => t.id === tid)?.deleted === true && delList.items.find((t) => t.id === sub.json.id)?.deleted === true);
  check("delete: patching a deleted task -> 404", (await api("PATCH", wtp, { token: tok, body: { title: "x" } })).status === 404);
  // lists writes
  const nl = await api("POST", "/tasks/v1/users/@me/lists", { token: tok, body: { title: "Errands" } });
  check("lists: insert", nl.status === 200 && nl.json.title === "Errands" && idRe.test(nl.json.id));
  check("lists: patch the title", (await api("PATCH", `/tasks/v1/users/@me/lists/${nl.json.id}`, { token: tok, body: { title: "Errands 2" } })).json.title === "Errands 2");
  check("lists: delete", (await api("DELETE", `/tasks/v1/users/@me/lists/${nl.json.id}`, { token: tok })).status === 204 && (await api("GET", `/tasks/v1/lists/${nl.json.id}/tasks`, { token: tok })).status === 404);
  // clear
  const toClear = await api("POST", `/tasks/v1/lists/${shopL.id}/tasks`, { token: tok, body: { title: "Clear me", status: "completed" } });
  check("clear: 204 and the completed ones become hidden", (await api("POST", `/tasks/v1/lists/${shopL.id}/clear`, { token: tok })).status === 204 && !(await listAll(tok, shopL.id, "showCompleted=true")).items.some((t) => t.id === toClear.json.id) && (await listAll(tok, shopL.id, "showCompleted=true&showHidden=true")).items.find((t) => t.id === toClear.json.id)?.hidden === true);

  // task controls (a change made elsewhere)
  const stT = await state();
  check("state: tasks and lists are shown, no tokens in clear", stT.lists.length === 3 && stT.tasks.length > 120 && !JSON.stringify(stT).includes(tok) && stT.tokens.accessTokens > 0);
  const upd0 = new Date(Date.now() - 1000).toISOString();
  const ce1 = await ctl(`edit?id=${rep.id}&title=${enc("Changed elsewhere")}&due=%2B3&notes=hello`);
  const rd = (await api("GET", `/tasks/v1/lists/${myL.id}/tasks/${rep.id}`, { token: tok })).json;
  check("control edit: title, due (+3 days), notes", ce1.ok && rd.title === "Changed elsewhere" && rd.due.startsWith(dayShift(today, 3)) && rd.notes === "hello");
  check("control edit: shows with updatedMin", (await listAll(tok, myL.id, `showCompleted=true&updatedMin=${enc(upd0)}`)).items.some((t) => t.id === rep.id));
  await ctl(`edit?id=${rep.id}&status=completed`);
  check("control edit: status completed", (await api("GET", `/tasks/v1/lists/${myL.id}/tasks/${rep.id}`, { token: tok })).json.status === "completed");
  await ctl(`edit?id=${rep.id}&due=none`);
  check("control edit: due=none clears", (await api("GET", `/tasks/v1/lists/${myL.id}/tasks/${rep.id}`, { token: tok })).json.due === undefined);
  const added = await ctl(`add?list=${enc("Work")}&title=${enc("From control")}&due=0`);
  const addedT = (await api("GET", `/tasks/v1/lists/${workL.id}/tasks/${added.id}`, { token: tok })).json;
  check("control add: a task in the named list with today's date", added.ok && addedT.title === "From control" && addedT.due.startsWith(today));
  await ctl(`complete?id=${added.id}`);
  check("control complete", (await api("GET", `/tasks/v1/lists/${workL.id}/tasks/${added.id}`, { token: tok })).json.status === "completed");
  await ctl(`move?id=${added.id}&list=${shopL.id}`);
  check("control move: to another list", (await api("GET", `/tasks/v1/lists/${shopL.id}/tasks/${added.id}`, { token: tok })).status === 200);
  await ctl(`delete?id=${added.id}`);
  check("control delete: soft delete", (await api("GET", `/tasks/v1/lists/${shopL.id}/tasks/${added.id}`, { token: tok })).json.deleted === true);
  const nlc = await ctl("add-list?title=Later");
  check("control add-list / delete-list", (await api("GET", `/tasks/v1/lists/${nlc.id}/tasks`, { token: tok })).status === 200 && (await ctl(`delete-list?id=${nlc.id}`)).ok && (await api("GET", `/tasks/v1/lists/${nlc.id}/tasks`, { token: tok })).status === 404);
  check("control: unknown id -> 400 error", (await fetch(BASE + "/control/edit?id=nope")).status === 400);

  // ============================================================ Calendar list
  const ctok = await fresh();
  const cl = await api("GET", "/calendar/v3/users/me/calendarList?minAccessRole=reader&maxResults=250", { token: ctok });
  check("calendarList: kind and four entries (the free/busy one is left out)", cl.status === 200 && cl.json.kind === "calendar#calendarList" && cl.json.items.map((c) => c.id).join() === [PRIMARY, WORK, HOLIDAYS, TEAM].join(), cl.json.items?.map((c) => c.id).join());
  const clAll = await api("GET", "/calendar/v3/users/me/calendarList", { token: ctok });
  check("calendarList: without minAccessRole the free/busy one is there", clAll.json.items.length === 5 && clAll.json.items.find((c) => c.id === BUSY)?.accessRole === "freeBusyReader");
  const e0 = cl.json.items[0];
  check("calendarList: entry fields", e0.kind === "calendar#calendarListEntry" && e0.summary === "Personal" && e0.primary === true && e0.timeZone === BUC && /^#[0-9a-f]{6}$/.test(e0.backgroundColor) && /^#[0-9a-f]{6}$/.test(e0.foregroundColor) && e0.accessRole === "owner" && e0.selected === true);
  const wk = cl.json.items[1];
  check("calendarList: summaryOverride on Work", wk.summaryOverride === "Work" && wk.summary !== "Work");
  check("calendarList: Holidays is a reader", cl.json.items[2].accessRole === "reader");
  check("calendarList: nextSyncToken on the only page", typeof cl.json.nextSyncToken === "string" && cl.json.nextPageToken === undefined);
  const clPaged = await api("GET", "/calendar/v3/users/me/calendarList?maxResults=3", { token: ctok });
  check("calendarList: paging has nextPageToken and no nextSyncToken on page one", clPaged.json.items.length === 3 && !!clPaged.json.nextPageToken && !clPaged.json.nextSyncToken);
  const clPaged2 = await api("GET", `/calendar/v3/users/me/calendarList?maxResults=3&pageToken=${enc(clPaged.json.nextPageToken)}`, { token: ctok });
  check("calendarList: the last page has nextSyncToken", clPaged2.json.items.length === 2 && !!clPaged2.json.nextSyncToken && !clPaged2.json.nextPageToken);
  const clInc = await api("GET", `/calendar/v3/users/me/calendarList?syncToken=${enc(cl.json.nextSyncToken)}`, { token: ctok });
  check("calendarList: an incremental read with no change is empty with a new token", clInc.status === 200 && clInc.json.items.length === 0 && !!clInc.json.nextSyncToken);
  check("calendarList: syncToken with minAccessRole -> 400", isGErr(await api("GET", `/calendar/v3/users/me/calendarList?minAccessRole=reader&syncToken=${enc(cl.json.nextSyncToken)}`, { token: ctok }), 400, "invalid"));
  await ctl(`calendar-add?id=${enc("extra@group.calendar.google.com")}&summary=Extra`);
  const clInc2 = await api("GET", `/calendar/v3/users/me/calendarList?syncToken=${enc(clInc.json.nextSyncToken)}`, { token: ctok });
  check("calendarList: a new calendar comes in the incremental read", clInc2.json.items.length === 1 && clInc2.json.items[0].id === "extra@group.calendar.google.com");
  await ctl(`calendar-delete?id=${enc("extra@group.calendar.google.com")}`);
  const clInc3 = await api("GET", `/calendar/v3/users/me/calendarList?syncToken=${enc(clInc2.json.nextSyncToken)}`, { token: ctok });
  check("calendarList: a deleted one comes as {id, deleted:true}", clInc3.json.items.length === 1 && clInc3.json.items[0].deleted === true);
  await ctl(`calendar-rename?id=${enc(WORK)}&name=Renamed`);
  const clInc4 = await api("GET", `/calendar/v3/users/me/calendarList?syncToken=${enc(clInc3.json.nextSyncToken)}`, { token: ctok });
  check("calendarList: a renamed one comes again", clInc4.json.items[0]?.summary === "Renamed");
  await ctl("expire-sync");
  const clGone = await api("GET", `/calendar/v3/users/me/calendarList?syncToken=${enc(clInc4.json.nextSyncToken)}`, { token: ctok });
  check("calendarList: 410 GONE fullSyncRequired after expire-sync", isGErr(clGone, 410, "fullSyncRequired", "GONE") && /full sync is required/.test(clGone.json.error.message));
  check("calendarList: a full read after the 410 gives a working token", (await api("GET", `/calendar/v3/users/me/calendarList?syncToken=${enc((await api("GET", "/calendar/v3/users/me/calendarList", { token: ctok })).json.nextSyncToken)}`, { token: ctok })).status === 200);
  check("calendarList: a made-up syncToken -> 400", (await api("GET", "/calendar/v3/users/me/calendarList?syncToken=garbage", { token: ctok })).status === 400);
  check("calendar: percent-encoded ids (@ # .) are decoded", (await events(ctok, HOLIDAYS)).status === 200 && (await events(ctok, WORK)).status === 200);
  check("calendar: 'primary' is the primary calendar", (await events(ctok, "primary")).json.summary === "Personal");
  check("calendar: unknown calendar -> 404", isGErr(await events(ctok, "nobody@example.com"), 404, "notFound"));
  check("calendar: the free/busy one's events -> 403 forbidden", isGErr(await events(ctok, BUSY), 403, "forbidden"));
  check("calendar: unknown path -> 404", (await api("GET", "/calendar/v3/nothing", { token: ctok })).status === 404);

  // ============================================================ Events
  const stC = await state();
  const T0 = stC.today;
  const dst = stC.dstChange;
  const winMin = new Date(Date.parse(stC.now) - 2 * 86400000).toISOString();
  const winMax = new Date(Date.parse(stC.now) + 12 * 86400000).toISOString();
  const win = `singleEvents=true&timeMin=${enc(winMin)}&timeMax=${enc(winMax)}&maxResults=250`;
  const pe = await eventsAll(ctok, PRIMARY, win);
  const we = await eventsAll(ctok, WORK, win);
  const he = await eventsAll(ctok, HOLIDAYS, win);
  const byTitle = (items, t) => items.filter((e) => e.summary === t);
  check("events: kind, timeZone, accessRole, updated, items", pe.last.json.kind === "calendar#events" && pe.last.json.timeZone === BUC && pe.last.json.accessRole === "owner" && !!pe.last.json.updated && Array.isArray(pe.last.json.items));
  check("events: nextSyncToken on the last (here only) page of a windowed read", typeof pe.sync === "string" && pe.sync.length > 8);
  const dentist = byTitle(pe.items, "Dentist appointment")[0];
  check("events: timed event today, start.dateTime with offset and timeZone", dentist.start.dateTime.startsWith(`${T0}T15:00:00`) && /[+-]\d{2}:\d{2}$/.test(dentist.start.dateTime) && dentist.start.timeZone === BUC && dentist.end.dateTime.startsWith(`${T0}T16:00:00`));
  check("events: id uses only a-v and digits", /^[a-v0-9]{26}$/.test(dentist.id) || /^[a-v0-9]{26}_/.test(dentist.id));
  check("events: htmlLink is https://www.google.com/calendar/event?eid=...", dentist.htmlLink.startsWith("https://www.google.com/calendar/event?eid=") && dentist.htmlLink.length > 50);
  check("events: kind, status, created, updated, iCalUID, eventType", dentist.kind === "calendar#event" && dentist.status === "confirmed" && isoRe.test(dentist.created) && isoRe.test(dentist.updated) && dentist.iCalUID.endsWith("@google.com") && dentist.eventType === "default" && !!dentist.etag);
  check("events: location", dentist.location === "Dental clinic, 12 Example Street");
  const tomorrow = byTitle(pe.items, "Lunch with Maria")[0];
  check("events: a timed event tomorrow with attendees (self flag)", tomorrow.start.dateTime.startsWith(`${dayShift(T0, 1)}T13:00:00`) && tomorrow.attendees.some((a) => a.self === true && a.email === PRIMARY && a.responseStatus === "accepted"));
  const birthday = byTitle(pe.items, "Mum's birthday")[0];
  check("events: all-day today uses {date} only, end is the next day, transparent", birthday.start.date === T0 && birthday.end.date === dayShift(T0, 1) && !birthday.start.dateTime && birthday.transparency === "transparent");
  const conf = byTitle(we.items, "Conference in Cluj")[0];
  check("events: a three-day all-day event (end exclusive, +2 to +5)", conf.start.date === dayShift(T0, 2) && conf.end.date === dayShift(T0, 5));
  const ny = byTitle(we.items, "Call with the New York team")[0];
  check("events: the New York event is in America/New_York with its own offset", ny.start.timeZone === "America/New_York" && /-0[45]:00$/.test(ny.start.dateTime) && ny.start.dateTime.startsWith(`${dayShift(T0, 1)}T09:00:00`));
  const lateEv = byTitle(pe.items, "Late movie night")[0];
  check("events: one crossing midnight ends on the next day", lateEv.start.dateTime.startsWith(`${dayShift(T0, 3)}T23:00:00`) && lateEv.end.dateTime.startsWith(`${dayShift(T0, 4)}T01:30:00`));
  const declined = byTitle(we.items, "Budget review")[0];
  check("events: the declined event is in the data (the app filters it)", declined?.attendees.find((a) => a.self)?.responseStatus === "declined");
  check("events: a tentative event has status tentative", byTitle(pe.items, "Coffee with Alex")[0]?.status === "tentative");
  check("events: the cancelled event is left out by default", byTitle(we.items, "Cancelled workshop").length === 0);
  const wl = pe.items.find((e) => e.eventType === "workingLocation");
  check("events: a working-location event with eventType workingLocation", wl?.summary === "Home" && !!wl.workingLocationProperties && wl.start.date === T0);
  const rel = byTitle(we.items, "Release review")[0];
  check("events: the HTML description, location", rel.description.includes("<a href=\"https://example.com/release-notes\">") && rel.description.includes("&amp;") && rel.location === "Room 4, Main Office");
  const untitled = pe.items.find((e) => e.summary === undefined && e.start.dateTime?.startsWith(`${dayShift(T0, 4)}T12:00`));
  check("events: one without a summary key", !!untitled && !("summary" in untitled));
  const q1 = byTitle(pe.items, "Quarterly planning")[0], q2 = byTitle(we.items, "Quarterly planning")[0];
  check("events: Quarterly planning is on two calendars with one iCalUID and start", q1.iCalUID === q2.iCalUID && q1.start.dateTime === q2.start.dateTime && q1.id !== q2.id);
  check("events: Holidays has only all-day events", he.items.length >= 1 && he.items.every((e) => e.start.date && !e.start.dateTime));
  // time window rules
  const mine = await ctl(`event-add?cal=${enc(PRIMARY)}&title=${enc("Window probe")}&start=${enc("2.5@10:00")}`);
  check("control event-add: a relative wall time is rejected nicely", mine.ok === undefined);
  const ea = await ctl(`event-add?cal=${enc(PRIMARY)}&title=${enc("Window probe")}&start=1@10:00&end=1@11:00`);
  const probe = (await events(ctok, PRIMARY, `singleEvents=true&q=${enc("Window probe")}`)).json.items[0];
  const pStart = Date.parse(probe.start.dateTime), pEnd = Date.parse(probe.end.dateTime);
  const inWin = async (extra) => (await events(ctok, PRIMARY, `singleEvents=true&q=${enc("Window probe")}&${extra}`)).json.items.length;
  check("event-add: 10:00-11:00 tomorrow, id a-v/digits", ea.ok && /^[a-v0-9]{26}$/.test(ea.id) && probe.id === ea.id && pEnd - pStart === 3600000);
  check("timeMin is compared with the END: timeMin == end excludes it", (await inWin(`timeMin=${enc(new Date(pEnd).toISOString())}`)) === 0);
  check("timeMin is compared with the END: timeMin inside the event includes it", (await inWin(`timeMin=${enc(new Date(pEnd - 60000).toISOString())}`)) === 1);
  check("timeMax is compared with the START: timeMax == start excludes it", (await inWin(`timeMax=${enc(new Date(pStart).toISOString())}`)) === 0);
  check("timeMax is compared with the START: timeMax inside the event includes it", (await inWin(`timeMax=${enc(new Date(pStart + 60000).toISOString())}`)) === 1);
  check("timeMin with a +02:00 offset (a '+' arriving as space) is understood", (await inWin(`timeMin=${enc(new Date(pEnd - 60000).toISOString().slice(0, 19) + "+00:00")}`)) === 1);
  check("timeMin that is not RFC3339 -> 400", (await events(ctok, PRIMARY, "timeMin=2026-11-12")).status === 400);
  // weekly series across the daylight-saving change
  const dMin = new Date(Date.parse(dst + "T00:00:00Z") - 14 * 86400000).toISOString();
  const dMax = new Date(Date.parse(dst + "T00:00:00Z") + 14 * 86400000).toISOString();
  const wkEv = (await eventsAll(ctok, WORK, `singleEvents=true&orderBy=startTime&timeMin=${enc(dMin)}&timeMax=${enc(dMax)}&q=${enc("Weekly planning")}`)).items;
  const before = wkEv.filter((e) => e.start.dateTime.slice(0, 10) <= dst && Date.parse(e.start.dateTime) < Date.parse(dst + "T00:00:00Z"));
  const after = wkEv.filter((e) => Date.parse(e.start.dateTime) >= Date.parse(dst + "T04:00:00Z"));
  check("weekly series: instances on both sides of the daylight-saving change", before.length >= 3 && after.length >= 3, `${before.length}/${after.length} around ${dst}`);
  check("weekly series: always 09:00 on the wall clock, on Mondays and Thursdays", wkEv.every((e) => e.start.dateTime.slice(11, 19) === "09:00:00" && [1, 4].includes(new Date(e.start.dateTime.slice(0, 10) + "T00:00:00Z").getUTCDay())));
  const offB = new Set(before.map((e) => offsetOf(e.start.dateTime))), offA = new Set(after.map((e) => offsetOf(e.start.dateTime)));
  check("weekly series: one offset before, another after", offB.size === 1 && offA.size === 1 && [...offB][0] !== [...offA][0], `${[...offB]} vs ${[...offA]}`);
  const utcH = (e) => new Date(e.start.dateTime).getUTCHours();
  check("weekly series: the UTC hour moves by one with the offset", Math.abs(utcH(before[0]) - utcH(after[0])) === 1);
  check("weekly series: ids are <series>_<YYYYMMDD>T<HHMMSS>Z in UTC and match the start", wkEv.every((e) => /^[a-v0-9]{26}_\d{8}T\d{6}Z$/.test(e.id) && e.id.endsWith("_" + new Date(e.start.dateTime).toISOString().replace(/[-:]/g, "").replace(/\.\d+Z/, "Z"))));
  check("weekly series: recurringEventId and originalStartTime on instances, no recurrence", wkEv.every((e) => e.recurringEventId === e.id.split("_")[0] && e.originalStartTime?.dateTime === e.start.dateTime && !e.recurrence));
  check("weekly series: orderBy=startTime sorts", wkEv.every((e, i) => i === 0 || Date.parse(wkEv[i - 1].start.dateTime) <= Date.parse(e.start.dateTime)));
  // daily series with EXDATE and a moved instance
  const walkAll = (await eventsAll(ctok, PRIMARY, `singleEvents=true&orderBy=startTime&showDeleted=true&timeMin=${enc(winMin)}&timeMax=${enc(winMax)}&q=${enc("Morning walk")}`)).items;
  const walks = walkAll.filter((e) => e.status !== "cancelled");
  const gone = walkAll.filter((e) => e.status === "cancelled");
  const dayOfWalk = (e) => e.originalStartTime.dateTime.slice(0, 10);
  check("daily series: an instance every day in the window (one is cancelled)", walks.length >= 11 && gone.length === 1, `${walks.length} + ${gone.length}`);
  check("daily series: EXDATE leaves day +2 out by default", !(await eventsAll(ctok, PRIMARY, `singleEvents=true&timeMin=${enc(winMin)}&timeMax=${enc(winMax)}&q=${enc("Morning walk")}`)).items.some((e) => dayOfWalk(e) === dayShift(T0, 2)));
  check("daily series: the cancelled instance is minimal with recurringEventId and originalStartTime", gone[0].status === "cancelled" && dayOfWalk(gone[0]) === dayShift(T0, 2) && !!gone[0].recurringEventId && !gone[0].summary);
  const moved = walks.find((e) => dayOfWalk(e) === dayShift(T0, 3));
  check("daily series: the moved instance starts at 08:15 but keeps originalStartTime 07:30", moved.start.dateTime.slice(11, 16) === "08:15" && moved.originalStartTime.dateTime.slice(11, 16) === "07:30" && moved.id.includes("_"));
  check("daily series: the series ends after UNTIL (+20 days)", (await eventsAll(ctok, PRIMARY, `singleEvents=true&timeMin=${enc(new Date(Date.parse(stC.now) + 19 * 86400000).toISOString())}&timeMax=${enc(new Date(Date.parse(stC.now) + 40 * 86400000).toISOString())}&q=${enc("Morning walk")}`)).items.length <= 2);
  // non expanded
  const raw = (await eventsAll(ctok, PRIMARY, `timeMin=${enc(winMin)}&timeMax=${enc(winMax)}`)).items;
  const master = raw.find((e) => e.summary === "Morning walk" && e.recurrence);
  check("singleEvents=false: the series master has recurrence and no instance ids", master?.recurrence?.[0].startsWith("RRULE:FREQ=DAILY") && !master.recurringEventId);
  check("singleEvents=false: the modified instance comes as its own item", raw.some((e) => e.recurringEventId === master.id && e.start.dateTime.slice(11, 16) === "08:15"));
  check("orderBy=startTime without singleEvents -> 400", (await events(ctok, PRIMARY, "orderBy=startTime")).status === 400);
  check("orderBy=garbage -> 400", (await events(ctok, PRIMARY, "singleEvents=true&orderBy=name")).status === 400);
  check("q matches summary text", (await events(ctok, PRIMARY, "q=dentist")).json.items.length === 1);
  check("updatedMin in the future returns nothing", (await events(ctok, PRIMARY, `updatedMin=${enc(new Date(Date.now() + 60000).toISOString())}`)).json.items.length === 0);
  check("events: showDeleted=true brings the cancelled event (minimal)", (await events(ctok, WORK, "showDeleted=true")).json.items.some((e) => e.status === "cancelled" && !e.summary));
  const one = await api("GET", `${evPath(PRIMARY)}/${dentist.id}`, { token: ctok });
  check("get one event by id", one.status === 200 && one.json.summary === "Dentist appointment");
  check("get one instance by id", (await api("GET", `${evPath(PRIMARY)}/${moved.id}`, { token: ctok })).json.start.dateTime.slice(11, 16) === "08:15");
  check("get an unknown event -> 404", (await api("GET", `${evPath(PRIMARY)}/zzzz`, { token: ctok })).status === 404);
  // paging
  const pg1 = await events(ctok, PRIMARY, "singleEvents=true&maxResults=3&timeMin=" + enc(winMin) + "&timeMax=" + enc(winMax));
  check("events paging: nextPageToken and no nextSyncToken on a middle page", pg1.json.items.length === 3 && !!pg1.json.nextPageToken && pg1.json.nextSyncToken === undefined);
  const unpaged = await eventsAll(ctok, PRIMARY, "singleEvents=true&maxResults=250&timeMin=" + enc(winMin) + "&timeMax=" + enc(winMax));
  const paged = await eventsAll(ctok, PRIMARY, "singleEvents=true&maxResults=3&timeMin=" + enc(winMin) + "&timeMax=" + enc(winMax));
  check("events paging: all pages together equal the unpaged read, nextSyncToken on the last", paged.items.length === unpaged.items.length && new Set(paged.items.map((e) => e.id)).size === unpaged.items.length && !!paged.sync && paged.last.json.nextPageToken === undefined);
  check("events: maxResults=2501 -> 400", (await events(ctok, PRIMARY, "maxResults=2501")).status === 400);
  check("events: maxResults=2500 is fine", (await events(ctok, PRIMARY, "maxResults=2500")).status === 200);
  const open400 = (await eventsAll(ctok, PRIMARY, "singleEvents=true&maxResults=2500")).items.filter((e) => e.summary === "Morning walk");
  check("events: a series without timeMax is expanded (the daily one ends at UNTIL)", open400.length >= 25 && open400.length <= 40, String(open400.length));
  const openWk = (await eventsAll(ctok, WORK, `singleEvents=true&maxResults=2500&q=${enc("Weekly planning")}`)).items;
  const lastWk = openWk.map((e) => Date.parse(e.start.dateTime)).sort((a, b) => a - b).pop();
  check("events: an open-ended series stops about 400 days ahead", lastWk > Date.parse(stC.now) + 380 * 86400000 && lastWk <= Date.parse(stC.now) + 402 * 86400000);

  // sync tokens
  const full = await eventsAll(ctok, PRIMARY, "singleEvents=true&maxResults=250");
  check("sync: a full read ends with nextSyncToken", !!full.sync);
  const inc0 = await events(ctok, PRIMARY, `singleEvents=true&syncToken=${enc(full.sync)}`);
  check("sync: nothing changed -> no items and a new nextSyncToken", inc0.status === 200 && inc0.json.items.length === 0 && !!inc0.json.nextSyncToken);
  const dent = (await events(ctok, PRIMARY, "q=dentist")).json.items[0];
  await ctl(`event-edit?cal=${enc(PRIMARY)}&id=${dent.id}&title=${enc("Dentist (moved)")}&start=${enc("0@16:00")}`);
  const inc1 = await events(ctok, PRIMARY, `singleEvents=true&syncToken=${enc(inc0.json.nextSyncToken)}`);
  check("sync: event-edit comes in the incremental read, only that one", inc1.json.items.length === 1 && inc1.json.items[0].summary === "Dentist (moved)" && inc1.json.items[0].start.dateTime.slice(11, 16) === "16:00" && inc1.json.items[0].end.dateTime.slice(11, 16) === "17:00", JSON.stringify(inc1.json.items?.map((e) => e.summary)));
  const inc1b = await events(ctok, PRIMARY, `singleEvents=true&syncToken=${enc(inc1.json.nextSyncToken)}`);
  check("sync: and not again with the newer token", inc1b.json.items.length === 0);
  await ctl(`event-delete?cal=${enc(PRIMARY)}&id=${dent.id}`);
  const inc2 = await events(ctok, PRIMARY, `singleEvents=true&syncToken=${enc(inc1b.json.nextSyncToken)}`);
  check("sync: event-delete comes as status cancelled with the id", inc2.json.items.length === 1 && inc2.json.items[0].id === dent.id && inc2.json.items[0].status === "cancelled");
  const walkInst = (await eventsAll(ctok, PRIMARY, `singleEvents=true&timeMin=${enc(winMin)}&timeMax=${enc(winMax)}&q=${enc("Morning walk")}`)).items;
  const inst5 = walkInst.find((e) => dayOfWalk(e) === dayShift(T0, 5));
  await ctl(`event-edit?cal=${enc(PRIMARY)}&id=${inst5.id}&start=${enc("5@09:00")}`);
  const inc3 = await events(ctok, PRIMARY, `singleEvents=true&syncToken=${enc(inc2.json.nextSyncToken)}`);
  check("sync: editing one instance returns that instance, moved", inc3.json.items.length === 1 && inc3.json.items[0].id === inst5.id && inc3.json.items[0].start.dateTime.slice(11, 16) === "09:00" && inc3.json.items[0].originalStartTime.dateTime.slice(11, 16) === "07:30");
  const inst6 = walkInst.find((e) => dayOfWalk(e) === dayShift(T0, 6));
  await ctl(`event-delete?cal=${enc(PRIMARY)}&id=${inst6.id}`);
  const inc4 = await events(ctok, PRIMARY, `singleEvents=true&syncToken=${enc(inc3.json.nextSyncToken)}`);
  check("sync: deleting one instance (EXDATE) comes as a cancelled instance with recurringEventId", inc4.json.items.length === 1 && inc4.json.items[0].id === inst6.id && inc4.json.items[0].status === "cancelled" && inc4.json.items[0].recurringEventId === inst6.recurringEventId && !!inc4.json.items[0].originalStartTime);
  check("sync: the deleted instance is now missing from a full read", !(await eventsAll(ctok, PRIMARY, `singleEvents=true&timeMin=${enc(winMin)}&timeMax=${enc(winMax)}&q=${enc("Morning walk")}`)).items.some((e) => e.id === inst6.id));
  await ctl(`event-edit?cal=${enc(PRIMARY)}&id=${inst6.recurringEventId}&title=${enc("Morning stroll")}`);
  const inc5 = await events(ctok, PRIMARY, `singleEvents=true&maxResults=2500&syncToken=${enc(inc4.json.nextSyncToken)}`);
  check("sync: editing a series returns its instances", inc5.json.items.length > 20 && inc5.json.items.filter((e) => e.status !== "cancelled").every((e) => e.summary === "Morning stroll" || e.summary === undefined));
  const added2 = await ctl(`event-add?cal=${enc(PRIMARY)}&title=${enc("Added later")}&start=2@12:00`);
  const inc6 = await events(ctok, PRIMARY, `singleEvents=true&maxResults=2500&syncToken=${enc(inc5.json.nextSyncToken)}`);
  check("sync: event-add comes as one new event", inc6.json.items.length === 1 && inc6.json.items[0].id === added2.id && inc6.json.items[0].summary === "Added later");
  await ctl(`decline?cal=${enc(PRIMARY)}&id=${added2.id}`);
  const inc7 = await events(ctok, PRIMARY, `singleEvents=true&syncToken=${enc(inc6.json.nextSyncToken)}`);
  check("sync: decline adds the user's own attendee entry as declined", inc7.json.items.length === 1 && inc7.json.items[0].attendees.some((a) => a.self && a.responseStatus === "declined"));
  const syncPaged = await events(ctok, PRIMARY, `singleEvents=true&maxResults=2&syncToken=${enc(full.sync)}`);
  check("sync: an incremental read pages too (nextPageToken, no nextSyncToken on the first page)", syncPaged.json.items.length === 2 && !!syncPaged.json.nextPageToken && !syncPaged.json.nextSyncToken);
  const syncPaged2 = await events(ctok, PRIMARY, `singleEvents=true&maxResults=2000&syncToken=${enc(full.sync)}&pageToken=${enc(syncPaged.json.nextPageToken)}`);
  check("sync: the last incremental page has nextSyncToken", !!syncPaged2.json.nextSyncToken && !syncPaged2.json.nextPageToken);
  for (const extra of [`timeMin=${enc(winMin)}`, `timeMax=${enc(winMax)}`, "orderBy=updated", "q=dentist", `updatedMin=${enc(winMin)}`]) {
    const r = await events(ctok, PRIMARY, `singleEvents=true&syncToken=${enc(inc7.json.nextSyncToken)}&${extra}`);
    check(`sync: syncToken with ${extra.split("=")[0]} -> 400 invalid`, isGErr(r, 400, "invalid", "INVALID_ARGUMENT") && /Sync token cannot be used with other query parameters/.test(r.json.error.message));
  }
  check("sync: a token of another calendar -> 400", (await events(ctok, WORK, `singleEvents=true&syncToken=${enc(inc7.json.nextSyncToken)}`)).status === 400);
  check("sync: a made-up token -> 400", (await events(ctok, PRIMARY, "syncToken=garbage")).status === 400);
  await ctl("expire-sync");
  const gone2 = await events(ctok, PRIMARY, `singleEvents=true&syncToken=${enc(inc7.json.nextSyncToken)}`);
  check("sync: 410 GONE with reason fullSyncRequired after expire-sync", isGErr(gone2, 410, "fullSyncRequired", "GONE") && gone2.json.error.message === "Sync token is no longer valid, a full sync is required.");
  const fresh2 = await eventsAll(ctok, PRIMARY, "singleEvents=true&maxResults=250");
  const okAgain = await events(ctok, PRIMARY, `singleEvents=true&syncToken=${enc(fresh2.sync)}`);
  check("sync: a full read after the 410 gives a token that works", okAgain.status === 200 && okAgain.json.items.length === 0);
  const aw = await ctl(`event-add?cal=${enc(WORK)}&title=${enc("All day extra")}&allDay=1&start=3&end=5`);
  const awEv = (await api("GET", `${evPath(WORK)}/${aw.id}`, { token: ctok })).json;
  check("control event-add: all-day with day offsets", awEv.start.date === dayShift(T0, 3) && awEv.end.date === dayShift(T0, 5));
  const ar = await ctl(`event-add?cal=${enc(PRIMARY)}&title=${enc("Every Friday")}&start=${enc(dayShift(T0, 1) + "T08:00")}&rrule=${enc("RRULE:FREQ=WEEKLY;INTERVAL=2;COUNT=3")}`);
  const arAll = (await eventsAll(ctok, PRIMARY, `singleEvents=true&q=${enc("Every Friday")}`)).items;
  check("control event-add: rrule with INTERVAL=2 and COUNT=3 gives three instances two weeks apart", arAll.length === 3 && Date.parse(arAll[1].start.dateTime) - Date.parse(arAll[0].start.dateTime) === 14 * 86400000 && ar.ok);
  const ev404 = await ctl(`event-edit?cal=${enc(PRIMARY)}&id=nope`);
  check("control event-edit: an unknown id is an error", ev404.error !== undefined);

  // ============================================================ failures, slow, clock
  const ft = await fresh();
  for (const [api_, mode, status, reason] of [["tasks", "http500", 500, "backendError"], ["tasks", "unauthorized", 401, "authError"], ["tasks", "scope", 403, "insufficientPermissions"], ["tasks", "disabled", 403, "accessNotConfigured"], ["tasks", "ratelimit", 429, "rateLimitExceeded"], ["tasks", "ratelimit403", 403, "rateLimitExceeded"], ["calendar", "http500", 500, "backendError"], ["calendar", "disabled", 403, "accessNotConfigured"]]) {
    await ctl(`fail?api=${api_}&mode=${mode}&times=1`);
    const path_ = api_ === "tasks" ? "/tasks/v1/users/@me/lists" : "/calendar/v3/users/me/calendarList";
    const r = await api("GET", path_, { token: ft });
    check(`fail ${api_} ${mode}: ${status} ${reason}`, isGErr(r, status, reason), r.text.slice(0, 150));
    if (mode === "ratelimit") check("fail ratelimit: Retry-After: 1", r.headers.get("retry-after") === "1");
    if (mode === "disabled") check(`fail ${api_} disabled: SERVICE_DISABLED in details`, r.json.error.details?.[0]?.reason === "SERVICE_DISABLED");
    check(`fail ${api_} ${mode}: only once`, (await api("GET", path_, { token: ft })).status === 200);
  }
  await ctl("fail?api=tasks&mode=http500&times=2");
  const f1 = (await api("GET", "/tasks/v1/users/@me/lists", { token: ft })).status;
  const f2 = (await api("GET", "/tasks/v1/users/@me/lists", { token: ft })).status;
  const f3 = (await api("GET", "/tasks/v1/users/@me/lists", { token: ft })).status;
  check("fail times=2: two failures then success", f1 === 500 && f2 === 500 && f3 === 200);
  await ctl("fail?api=tasks&mode=http500&times=1");
  check("fail tasks does not touch Calendar", (await api("GET", "/calendar/v3/users/me/calendarList", { token: ft })).status === 200);
  await ctl("fail?clear=1");
  check("fail clear=1 empties the queue", (await api("GET", "/tasks/v1/users/@me/lists", { token: ft })).status === 200);
  await ctl("fail?api=calendar&mode=drop&times=1");
  let dropped = false;
  try { await fetch(BASE + "/calendar/v3/users/me/calendarList", { headers: { authorization: `Bearer ${ft}` } }); } catch { dropped = true; }
  check("fail drop: the connection is closed without an answer", dropped);
  check("fail drop: the next request works", (await api("GET", "/calendar/v3/users/me/calendarList", { token: ft })).status === 200);
  await ctl("fail?api=oauth&mode=http500&times=1");
  check("fail oauth http500: the token endpoint answers 500", (await form("/token", { grant_type: "refresh_token", refresh_token: "x", client_id: CLIENT, client_secret: SECRET })).status === 500);
  await ctl("fail?api=oauth&mode=unauthorized&times=1");
  check("fail oauth unauthorized: 401 invalid_client", isOErr(await form("/token", { grant_type: "refresh_token", refresh_token: "x", client_id: CLIENT, client_secret: SECRET }), 401, "invalid_client"));
  await ctl("fail?api=oauth&mode=ratelimit&times=1");
  check("fail oauth ratelimit: 429 with Retry-After", (await form("/revoke", { token: "x" })).status === 429);
  await ctl("fail?api=oauth&mode=drop&times=1");
  let oDropped = false;
  try { await form("/token", { grant_type: "refresh_token" }); } catch { oDropped = true; }
  check("fail oauth drop: the connection is closed", oDropped);
  check("fail: unknown api or mode -> 400", (await fetch(BASE + "/control/fail?api=x&mode=http500")).status === 400 && (await fetch(BASE + "/control/fail?api=tasks&mode=x")).status === 400);
  await ctl("slow?ms=400");
  const t0 = Date.now();
  await api("GET", "/tasks/v1/users/@me/lists", { token: ft });
  const took = Date.now() - t0;
  check("slow: an API answer takes at least 400 ms", took >= 380, `${took} ms`);
  const t1 = Date.now();
  await ctl("state");
  check("slow: controls are not delayed", Date.now() - t1 < 300);
  await ctl("slow?ms=0");
  const t2 = Date.now();
  await api("GET", "/tasks/v1/users/@me/lists", { token: ft });
  check("slow: ms=0 switches it off", Date.now() - t2 < 300);
  const d0 = Date.parse((await api("GET", "/tasks/v1/users/@me/lists", { token: ft })).headers.get("date"));
  await ctl(`clock?offset_ms=${3 * 86400000}`);
  const d1 = Date.parse((await api("GET", "/tasks/v1/users/@me/lists", { token: ft })).headers.get("date"));
  check("clock: the Date header moves with the offset", d1 - d0 > 2.9 * 86400000 && d1 - d0 < 3.1 * 86400000);
  check("clock: the token does not age with the mock clock", (await api("GET", "/tasks/v1/users/@me/lists", { token: ft })).status === 200);
  const cs = await state();
  check("clock: state.today moves by three days", cs.today === dayShift(T0, 3));
  const ins2 = await api("POST", "/tasks/v1/lists/@default/tasks", { token: ft, body: { title: "Future" } });
  check("clock: `updated` follows the mock clock", Date.parse(ins2.json.updated) - Date.now() > 2.9 * 86400000);
  await ctl("clock?offset_ms=0");

  // ============================================================ log masking
  await ctl("reset");
  const ls = await signIn();
  const rr = await form("/token", { grant_type: "refresh_token", refresh_token: ls.refresh, client_id: CLIENT, client_secret: SECRET });
  await api("GET", `/tasks/v1/lists/@default/tasks?maxResults=1`, { token: rr.json.access_token });
  await api("POST", "/tasks/v1/lists/@default/tasks", { token: rr.json.access_token, body: { title: "Logged task", access_token: "should-not-show-either" } });
  await events(rr.json.access_token, PRIMARY, "maxResults=1");
  await form("/revoke", { token: ls.refresh });
  const log = await ctl("log");
  const text = JSON.stringify(log);
  check("log: entries have method, path, query, body, status", log.length >= 7 && log.every((e) => e.method && e.path && "query" in e && "body" in e && e.status !== undefined));
  check("log: no access token in clear", !text.includes(ls.access) && !text.includes(rr.json.access_token));
  check("log: no refresh token in clear", !text.includes(ls.refresh));
  check("log: no authorization code in clear", !text.includes(ls.code));
  check("log: no client secret in clear", !text.includes(SECRET));
  check("log: no code verifier in clear", !text.includes(ls.k.verifier));
  check("log: secrets show as ***", text.includes('"***"') && text.includes("Bearer ***"));
  const tokenEntry = log.find((e) => e.path === "/token" && e.body?.grant_type === "authorization_code");
  check("log: the exchange shows grant_type, client_id, redirect_uri but code/client_secret/code_verifier are ***", tokenEntry.body.client_id === CLIENT && tokenEntry.body.redirect_uri === REDIRECT && tokenEntry.body.code === "***" && tokenEntry.body.client_secret === "***" && tokenEntry.body.code_verifier === "***");
  check("log: revoke shows token ***", log.find((e) => e.path === "/revoke").body.token === "***");
  check("log: the Tasks JSON body is shown, secret-named keys masked", log.find((e) => e.method === "POST" && e.path.includes("/tasks/")).body.title === "Logged task" && log.find((e) => e.method === "POST" && e.path.includes("/tasks/")).body.access_token === "***");
  check("log: the consent request is logged with its query (no secrets in it)", log.some((e) => e.path === "/o/oauth2/v2/auth" && e.query.client_id === CLIENT && e.query.code_challenge_method === "S256"));
  check("log: the status of each request is recorded", log.find((e) => e.path === "/revoke").status === 200 && log.some((e) => e.status === 302));
  check("log: calendar paths stay percent-encoded as the client sent them", log.some((e) => e.path === `/calendar/v3/calendars/${enc(PRIMARY)}/events`));
  check("log: control requests are not logged", !log.some((e) => e.path.startsWith("/control/")));
  const stateText = JSON.stringify(await state());
  check("state: shows no token, code or secret", !stateText.includes(ls.access) && !stateText.includes(ls.refresh) && !stateText.includes(SECRET));
  await ctl("reset");
  check("reset: the log is empty again (only the reset's own effects)", (await ctl("log")).length === 0);
  check("reset: old tokens are gone (401)", (await api("GET", "/tasks/v1/users/@me/lists", { token: rr.json.access_token })).status === 401);
  check("reset: refresh tokens are gone (invalid_grant)", isOErr(await form("/token", { grant_type: "refresh_token", refresh_token: ls.refresh, client_id: CLIENT, client_secret: SECRET }), 400, "invalid_grant"));
  const stReset = await state();
  check("reset: mode, ttl, slow, failures, clock are back to defaults", stReset.authorizeMode === "approve" && stReset.accessTtl === 3599 && stReset.slowMs === 0 && stReset.failures.length === 0 && stReset.clockOffsetMs === 0);
  check("reset: ids are the same as at the start (a restart gives the same ones)", (await api("GET", "/tasks/v1/users/@me/lists", { token: (await signIn()).access })).json.items[0].id === myL.id);
  check("control: unknown endpoint -> 400", (await fetch(BASE + "/control/nope")).status === 400);
  check("the mock listens on 127.0.0.1 only", /^http:\/\/127\.0\.0\.1:\d+$/.test(BASE));
  check("a path outside the APIs -> 404", (await fetch(BASE + "/nothing")).status === 404);

  // ============================================================ demo data (own instance)
  if (external) {
    console.log("SKIP  demo data checks (they start their own mock)");
  } else {
    const demoBase = await start(["demo"]);
    const saved = BASE;
    BASE = demoBase;
    const dt = (await signIn()).access;
    const dl = (await api("GET", "/tasks/v1/users/@me/lists", { token: dt })).json.items;
    check("demo: a few lists with plain names", dl.length >= 3 && dl.map((l) => l.title).includes("My Tasks") && dl.map((l) => l.title).includes("Shopping"), dl.map((l) => l.title).join());
    const dtasks = (await Promise.all(dl.map((l) => listAll(dt, l.id, "showCompleted=true")))).flatMap((r) => r.items);
    check("demo: a modest number of tasks, ordinary titles", dtasks.length >= 20 && dtasks.length <= 45 && dtasks.every((t) => /^[A-Z][A-Za-z' ]+$/.test(t.title)), String(dtasks.length));
    check("demo: three tasks completed today", dtasks.filter((t) => t.status === "completed" && Date.now() - Date.parse(t.completed) < 86400000).length === 3 && dtasks.filter((t) => t.status === "completed").length === 3);
    const dToday = (await ctl("state")).today;
    check("demo: some tasks due today, tomorrow and overdue", dtasks.some((t) => t.due?.startsWith(dToday)) && dtasks.some((t) => t.due && t.due.slice(0, 10) < dToday && t.status === "needsAction") && dtasks.some((t) => t.due?.startsWith(dayShift(dToday, 1))));
    const dEvents = (await Promise.all([PRIMARY, WORK, HOLIDAYS].map((c) => eventsAll(dt, c, `singleEvents=true&timeMin=${enc(new Date(Date.now() - 86400000).toISOString())}&timeMax=${enc(new Date(Date.now() + 8 * 86400000).toISOString())}`)))).flatMap((r) => r.items);
    check("demo: a handful of ordinary events this week, none cancelled or odd", dEvents.length >= 8 && dEvents.length <= 30 && dEvents.every((e) => e.status === "confirmed" && e.eventType === "default" && e.summary && !e.attendees?.some((a) => a.responseStatus === "declined")), String(dEvents.length));
    check("demo: the state says demo", (await ctl("state")).demo === true);
    BASE = saved;
  }
  // --- milestone 15: Calendar writes (insert, patch, delete), scopes, the write log, new demo data
  {
    await ctl("reset");
    await ctl("authorize?mode=approve");
    const CW = G + "calendar.events.owned";
    const full = await signIn({ scopes: [T, CL, CE, CW] });
    const wt = full.access;
    check("approve grants the write scope when asked", full.scope.split(" ").includes(CW), full.scope);
    const today = (await state()).today;
    const dd = (k) => new Date(Date.parse(today + "T00:00:00Z") + k * 86400000).toISOString().slice(0, 10);
    const item = (cal, id) => `${evPath(cal)}/${enc(id)}`;
    const wr = (method, cal, id, body, su = "none", tok = wt) => api(method, `${id ? item(cal, id) : evPath(cal)}${su ? "?sendUpdates=" + su : ""}`, { token: tok, body });
    const timed = (d, hm, tz = BUC) => ({ dateTime: `${d}T${hm}:00`, timeZone: tz });

    // calendar list: owned or not
    const cls = (await api("GET", "/calendar/v3/users/me/calendarList", { token: wt })).json.items;
    const calOf = (id) => cls.find((c) => c.id === id);
    check("calendarList: Team (shared) is owner role but its dataOwner is somebody else", calOf(TEAM)?.accessRole === "owner" && calOf(TEAM).dataOwner === "colleague@example.com" && calOf(TEAM).summary === "Team (shared)");
    check("calendarList: Work is owned (dataOwner is the user), Personal is primary without dataOwner", calOf(WORK).dataOwner === PRIMARY && calOf(PRIMARY).primary === true && calOf(PRIMARY).dataOwner === undefined);
    check("calendarList: Holidays stays a reader", calOf(HOLIDAYS).accessRole === "reader");

    // organizer, creator, attendees on the new demo data
    const win = `singleEvents=true&timeMin=${enc(new Date(Date.now() - 86400000).toISOString())}&timeMax=${enc(new Date(Date.now() + 10 * 86400000).toISOString())}`;
    const pw = (await eventsAll(wt, PRIMARY, win)).items;
    const named = (t) => pw.find((e) => e.summary === t);
    check("events: every event has an organizer and a creator with an email", pw.length > 8 && pw.every((e) => e.organizer?.email && e.creator?.email && typeof e.organizer.self === "boolean"));
    const dsync = named("Design sync");
    check("events: a meeting organised by someone else (organizer.self false) with the user's own entry self:true accepted", dsync?.organizer.self === false && dsync.organizer.email === "sam@example.com" && dsync.attendees.some((a) => a.self === true && a.email === PRIMARY && a.responseStatus === "accepted") && dsync.attendees.length >= 3);
    const chat = named("Planning chat with Alex");
    check("events: the user's own event with a guest", chat?.organizer.self === true && chat.attendees.some((a) => a.email === "alex@example.com") && chat.attendees.some((a) => a.self));
    const weekly = pw.filter((e) => e.summary === "Weekly review");
    check("events: an own weekly repeating event with instance ids <series>_<stamp>, recurringEventId and originalStartTime", weekly.length >= 1 && weekly.every((e) => /^[a-v0-9]{26}_\d{8}T\d{6}Z$/.test(e.id) && e.id.startsWith(e.recurringEventId + "_") && !!e.originalStartTime?.dateTime && e.organizer.self === true));
    check("events: an own all-day event and plain own events today and in the next days", pw.some((e) => e.summary === "Day off" && e.start.date) && named("Focus block")?.start.dateTime.startsWith(today) && !!named("Call with Dana") && !!named("Pick up the parcel"));
    const team = (await eventsAll(wt, TEAM, win)).items;
    check("events: the Team (shared) calendar has events", team.length >= 2 && team.some((e) => e.summary === "Team retro"));

    // sync base for the write checks
    const base = await eventsAll(wt, PRIMARY, "");
    let tok = base.sync;
    const syncRead = async (cal = PRIMARY) => {
      const r = await events(wt, cal, `syncToken=${enc(tok)}`);
      if (r.status === 200) tok = r.json.nextSyncToken;
      return r;
    };
    await ctl("writes?clear=1");

    // insert
    const d5 = dd(5);
    const ins = await wr("POST", PRIMARY, null, { summary: "Written by a test", description: "keep me", start: timed(d5, "09:00"), end: timed(d5, "10:00") });
    const ev = ins.json;
    check("insert: 200 with a new id, confirmed, htmlLink, iCalUID, organizer and creator self", ins.status === 200 && ev.kind === "calendar#event" && /^[a-v0-9]{26}$/.test(ev.id) && ev.status === "confirmed" && ev.htmlLink.startsWith("https://www.google.com/calendar/event?eid=") && ev.iCalUID.endsWith("@google.com") && ev.organizer.self === true && ev.creator.self === true && ev.summary === "Written by a test", ins.text);
    check("insert: start/end come back with the offset and zone", ev.start.dateTime.startsWith(`${d5}T09:00:00`) && /[+-]\d{2}:\d{2}$/.test(ev.start.dateTime) && ev.start.timeZone === BUC && ev.end.dateTime.startsWith(`${d5}T10:00:00`));
    const sInsert = await syncRead();
    check("sync: the insert comes in the incremental read", sInsert.status === 200 && sInsert.json.items.length === 1 && sInsert.json.items[0].id === ev.id);
    check("insert: GET finds it", (await api("GET", item(PRIMARY, ev.id), { token: wt })).json.summary === "Written by a test");

    // patch: title only
    const p1 = await wr("PATCH", PRIMARY, ev.id, { summary: "Renamed" });
    check("patch title: 200, only the title changed", p1.status === 200 && p1.json.summary === "Renamed" && p1.json.description === "keep me" && p1.json.start.dateTime === ev.start.dateTime && p1.json.end.dateTime === ev.end.dateTime && p1.json.id === ev.id);
    const sP1 = await syncRead();
    check("sync: the patched title comes in the incremental read", sP1.json.items.length === 1 && sP1.json.items[0].summary === "Renamed");
    // move
    const d6 = dd(6);
    const p2 = await wr("PATCH", PRIMARY, ev.id, { start: timed(d6, "14:00"), end: timed(d6, "15:30") });
    check("patch move: start and end moved, the title stays", p2.status === 200 && p2.json.start.dateTime.startsWith(`${d6}T14:00:00`) && p2.json.end.dateTime.startsWith(`${d6}T15:30:00`) && p2.json.summary === "Renamed");
    // a bad merge: a date next to the dateTime
    const pBad = await wr("PATCH", PRIMARY, ev.id, { start: { date: d6 } });
    check("patch: a date left beside the dateTime -> 400 invalid Invalid start time.", isGErr(pBad, 400, "invalid", "INVALID_ARGUMENT") && pBad.json.error.message === "Invalid start time.", pBad.text);
    // timed -> all-day
    const p3 = await wr("PATCH", PRIMARY, ev.id, { start: { date: d6, dateTime: null, timeZone: null }, end: { date: dd(7), dateTime: null, timeZone: null } });
    check("patch timed -> all-day: null clears dateTime and timeZone", p3.status === 200 && p3.json.start.date === d6 && p3.json.start.dateTime === undefined && p3.json.start.timeZone === undefined && p3.json.end.date === dd(7) && p3.json.summary === "Renamed", p3.text);
    const sP3 = await syncRead();
    check("sync: the all-day change comes in the incremental read", sP3.json.items.length === 1 && sP3.json.items[0].start.date === d6 && sP3.json.items[0].start.dateTime === undefined);
    // checks
    check("insert: start date with end dateTime -> 400 invalid Invalid start time.", ((r) => isGErr(r, 400, "invalid") && r.json.error.message === "Invalid start time.")(await wr("POST", PRIMARY, null, { summary: "x", start: { date: d6 }, end: timed(d6, "10:00") })));
    const empty = await wr("POST", PRIMARY, null, { summary: "x", start: timed(d6, "10:00"), end: timed(d6, "10:00") });
    check("insert: end not after start -> 400 timeRangeEmpty", isGErr(empty, 400, "timeRangeEmpty") && empty.json.error.message === "The specified time range is empty.");
    check("insert: all-day end not after start -> 400 timeRangeEmpty", isGErr(await wr("POST", PRIMARY, null, { summary: "x", start: { date: d6 }, end: { date: d6 } }), 400, "timeRangeEmpty"));
    const miss = await wr("POST", PRIMARY, null, { summary: "x" });
    check("insert: no start/end -> 400 required Missing end time.", isGErr(miss, 400, "required") && miss.json.error.message === "Missing end time.");
    check("rejected writes created nothing", (await syncRead()).json.items.length === 0);

    // instance exception and cancel
    const inst = (await eventsAll(wt, PRIMARY, win)).items.filter((e) => e.summary === "Weekly review");
    const [i1, i2] = inst;
    const iD = i1.start.dateTime.slice(0, 10);
    await syncRead();
    const pi = await wr("PATCH", PRIMARY, i1.id, { summary: "Review (special)", start: timed(iD, "18:00"), end: timed(iD, "18:45") });
    check("instance patch: 200, same id, recurringEventId and originalStartTime kept", pi.status === 200 && pi.json.id === i1.id && pi.json.recurringEventId === i1.recurringEventId && pi.json.originalStartTime.dateTime === i1.originalStartTime.dateTime && pi.json.summary === "Review (special)" && pi.json.start.dateTime.startsWith(`${iD}T18:00:00`), pi.text);
    const master = await api("GET", item(PRIMARY, i1.recurringEventId), { token: wt });
    check("instance patch: the series itself is unchanged", master.json.summary === "Weekly review" && master.json.recurrence?.[0].startsWith("RRULE:FREQ=WEEKLY") && master.json.start.dateTime.slice(11, 16) === "17:00");
    const after = (await eventsAll(wt, PRIMARY, win)).items.filter((e) => e.recurringEventId === i1.recurringEventId);
    check("instance patch: other occurrences keep their title and time", after.length === inst.length && after.filter((e) => e.summary === "Review (special)").length === 1 && (!i2 || after.find((e) => e.id === i2.id).start.dateTime === i2.start.dateTime));
    const sI = await syncRead();
    check("sync (singleEvents false): the changed instance comes as its own item", sI.json.items.some((e) => e.id === i1.id && e.summary === "Review (special)") && !sI.json.items.some((e) => e.id === i1.recurringEventId));
    if (i2) {
      const pc = await wr("PATCH", PRIMARY, i2.id, { status: "cancelled" });
      check("instance cancel: 200 status cancelled, recurringEventId kept", pc.status === 200 && pc.json.status === "cancelled" && pc.json.id === i2.id && pc.json.recurringEventId === i2.recurringEventId, pc.text);
      const left = (await eventsAll(wt, PRIMARY, win)).items.filter((e) => e.recurringEventId === i1.recurringEventId);
      check("instance cancel: only that occurrence is gone", left.length === inst.length - 1 && !left.some((e) => e.id === i2.id));
      const sC = await syncRead();
      check("sync: the cancelled instance comes as cancelled", sC.json.items.some((e) => e.id === i2.id && e.status === "cancelled" && e.recurringEventId === i2.recurringEventId));
    }
    const i3 = inst[2];
    if (i3) {
      const di = await wr("DELETE", PRIMARY, i3.id);
      check("instance delete: 204, then that occurrence is cancelled and a second delete is 410", di.status === 204 && di.text === "" && isGErr(await wr("DELETE", PRIMARY, i3.id), 410, "deleted"));
    }

    // delete
    const del = await wr("DELETE", PRIMARY, ev.id);
    check("delete: 204 with an empty body", del.status === 204 && del.text === "");
    const sD = await syncRead();
    check("sync: the deleted event comes as {id, status: cancelled}", sD.json.items.some((e) => e.id === ev.id && e.status === "cancelled" && e.summary === undefined));
    const del2 = await wr("DELETE", PRIMARY, ev.id);
    check("delete again -> 410 deleted Resource has been deleted", isGErr(del2, 410, "deleted", "GONE") && del2.json.error.message === "Resource has been deleted");
    check("delete / patch of an unknown id -> 404 notFound", isGErr(await wr("DELETE", PRIMARY, "zzzzzzzzzzzzzzzzzzzzzzzzzz"), 404, "notFound") && isGErr(await wr("PATCH", PRIMARY, "nothere", { summary: "x" }), 404, "notFound"));
    check("write to an unknown calendar -> 404", isGErr(await wr("POST", "nobody@example.com", null, { summary: "x", start: { date: d6 }, end: { date: dd(7) } }), 404, "notFound"));

    // If-Match: a change or delete only of the event as it was read
    const matching = (method, id, etag, body) => api(method, `${item(PRIMARY, id)}?sendUpdates=none`, { token: wt, body, headers: { "if-match": etag } });
    const current = async (id) => (await api("GET", item(PRIMARY, id), { token: wt })).json;
    const et = (await wr("POST", PRIMARY, null, { summary: "Etag test", start: timed(d5, "11:00"), end: timed(d5, "12:00") })).json;
    const e0 = et.etag;
    check("etag: an event carries one, the same in a read and in the list", typeof e0 === "string" && e0.length > 2 && (await current(et.id)).etag === e0 && (await eventsAll(wt, PRIMARY, win)).items.find((e) => e.id === et.id)?.etag === e0);
    const m1 = await matching("PATCH", et.id, e0, { summary: "Etag test, renamed" });
    check("If-Match with the event's etag: 200, and the answer has a new etag", m1.status === 200 && m1.json.summary === "Etag test, renamed" && typeof m1.json.etag === "string" && m1.json.etag !== e0, m1.text);
    check("etag: a read gives the new one", (await current(et.id)).etag === m1.json.etag);
    const stale = await matching("PATCH", et.id, e0, { summary: "Stale" });
    check("If-Match with an etag from before: 412 conditionNotMet Precondition Failed (FAILED_PRECONDITION, location If-Match)", isGErr(stale, 412, "conditionNotMet", "FAILED_PRECONDITION") && stale.json.error.message === "Precondition Failed" && stale.json.error.errors[0].location === "If-Match" && stale.json.error.errors[0].locationType === "header", stale.text);
    check("412: nothing changed, the etag neither", ((e) => e.summary === "Etag test, renamed" && e.etag === m1.json.etag)(await current(et.id)));
    const elsewhere = await ctl(`event-edit?cal=${enc(PRIMARY)}&id=${enc(et.id)}&title=${enc("Changed elsewhere")}`);
    check("event-edit (a change made elsewhere) moves the etag and says the new one", elsewhere.ok === true && typeof elsewhere.etag === "string" && elsewhere.etag !== m1.json.etag && (await current(et.id)).etag === elsewhere.etag, JSON.stringify(elsewhere));
    check("after a change elsewhere: a patch with the etag read before -> 412", isGErr(await matching("PATCH", et.id, m1.json.etag, { summary: "Mine" }), 412, "conditionNotMet") && (await current(et.id)).summary === "Changed elsewhere");
    check("after a change elsewhere: a delete with the etag read before -> 412, the event stays", isGErr(await matching("DELETE", et.id, m1.json.etag), 412, "conditionNotMet") && (await current(et.id)).status === "confirmed");
    check("If-Match with a list holding the etag, or *, matches", (await matching("PATCH", et.id, `"nope", ${elsewhere.etag}`, { summary: "Listed" })).status === 200 && (await matching("PATCH", et.id, "*", { summary: "Any" })).status === 200);
    check("without If-Match: as before", (await wr("PATCH", PRIMARY, et.id, { summary: "No etag" })).status === 200);
    const walkOne = (await eventsAll(wt, PRIMARY, win)).items.find((e) => e.summary === "Morning walk" && e.start.dateTime.startsWith(dd(4)));
    if (walkOne) {
      const wStale = await matching("PATCH", walkOne.id, '"0"', { summary: "Walk (stale)" });
      const wOk = await matching("PATCH", walkOne.id, walkOne.etag, { summary: "Walk (mine)" });
      check("an instance: a stale etag -> 412, its own -> 200 with a new etag, the series unchanged", isGErr(wStale, 412, "conditionNotMet") && wOk.status === 200 && wOk.json.etag !== walkOne.etag && wOk.json.recurringEventId === walkOne.recurringEventId && (await current(walkOne.recurringEventId)).summary === "Morning walk", wOk.text);
      check("an instance: a cancel with the etag from before its change -> 412", isGErr(await matching("PATCH", walkOne.id, walkOne.etag, { status: "cancelled" }), 412, "conditionNotMet"));
    } else check("an instance of the daily walk four days ahead for the If-Match checks", false);
    const fresh = (await current(et.id)).etag;
    const gone = await matching("DELETE", et.id, fresh);
    check("a delete with the event's etag: 204", gone.status === 204 && gone.text === "");
    check("deleted already: 410 comes before the precondition", isGErr(await matching("DELETE", et.id, '"stale"'), 410, "deleted"));
    check("unknown: 404 comes before the precondition", isGErr(await matching("PATCH", "nothere", '"stale"', { summary: "x" }), 404, "notFound"));
    const etWrites = (await ctl("writes")).filter((w) => w.eventId === et.id);
    check("writes: each patch and delete logs its If-Match, null without one", etWrites.some((w) => w.ifMatch === e0 && w.status === 200) && etWrites.some((w) => w.ifMatch === e0 && w.status === 412) && etWrites.some((w) => w.ifMatch === null && w.status === 200) && etWrites.some((w) => w.method === "DELETE" && w.ifMatch === fresh && w.status === 204), JSON.stringify(etWrites.map((w) => [w.method, w.ifMatch, w.status])));
    check("writes: an insert logs ifMatch null", (await ctl("writes")).filter((w) => w.method === "POST").every((w) => w.ifMatch === null));

    // scopes
    const noWrite = await signIn({ scopes: [T, CL, CE] });
    const allDay = { summary: "Owned scope", start: { date: d6 }, end: { date: dd(7) } };
    const rs = await wr("POST", PRIMARY, null, allDay, "none", noWrite.access);
    check("scope: no write scope -> 403 insufficientPermissions PERMISSION_DENIED", isGErr(rs, 403, "insufficientPermissions", "PERMISSION_DENIED") && rs.json.error.message === "Request had insufficient authentication scopes.", rs.text);
    check("scope: no write scope -> patch and delete 403 too", isGErr(await wr("PATCH", PRIMARY, i1.id, { summary: "x" }, "none", noWrite.access), 403, "insufficientPermissions") && isGErr(await wr("DELETE", PRIMARY, i1.id, undefined, "none", noWrite.access), 403, "insufficientPermissions"));
    const ownedOnly = await signIn({ scopes: [CL, CE, CW] });
    check("scope owned-only: primary and Work (owned) are writable", (await wr("POST", PRIMARY, null, allDay, "none", ownedOnly.access)).status === 200 && (await wr("POST", WORK, null, allDay, "none", ownedOnly.access)).status === 200);
    const rt = await wr("POST", TEAM, null, allDay, "none", ownedOnly.access);
    check("scope owned-only: Team (shared), not owned -> 403 forbidden writer access", isGErr(rt, 403, "forbidden", "PERMISSION_DENIED") && rt.json.error.message === "You need to have writer access to this calendar.", rt.text);
    check("scope owned-only: patch and delete on a not owned calendar -> 403 forbidden", isGErr(await wr("PATCH", TEAM, team[0].id, { summary: "x" }, "none", ownedOnly.access), 403, "forbidden") && isGErr(await wr("DELETE", TEAM, team[0].id, undefined, "none", ownedOnly.access), 403, "forbidden"));
    const rh = await wr("POST", HOLIDAYS, null, allDay, "none", wt);
    check("a reader calendar -> 403 forbidden with any scope", isGErr(rh, 403, "forbidden") && rh.json.error.message === "You need to have writer access to this calendar." && isGErr(await wr("POST", HOLIDAYS, null, allDay, "none", ownedOnly.access), 403, "forbidden"));
    check("a free/busy calendar -> 403 forbidden for a write", isGErr(await wr("POST", BUSY, null, allDay), 403, "forbidden"));
    const broad = await signIn({ scopes: [CL, CE, G + "calendar.events"] });
    check("scope calendar.events: the owner role writes on Team (shared) too", (await wr("POST", TEAM, null, allDay, "none", broad.access)).status === 200);
    check("sendUpdates other than all|externalOnly|none -> 400", isGErr(await wr("POST", PRIMARY, null, allDay, "bogus"), 400, "invalid"));

    // authorize mode calendar-read-only
    await ctl("authorize?mode=calendar-read-only");
    const ro = await signIn({ scopes: [T, CL, CE, CW] });
    check("calendar-read-only: everything asked but calendar.events.owned", ro.scope === [T, CL, CE].join(" "), ro.scope);
    check("calendar-read-only: the token reads but a write -> 403 insufficientPermissions", (await events(ro.access, PRIMARY)).status === 200 && isGErr(await wr("POST", PRIMARY, null, allDay, "none", ro.access), 403, "insufficientPermissions"));
    check("state shows the new authorize mode", (await state()).authorizeMode === "calendar-read-only");
    await ctl("authorize?mode=approve");
    check("approve after it grants the write scope again", (await signIn({ scopes: [T, CL, CE, CW] })).scope.split(" ").includes(CW));

    // the write log
    const writes = await ctl("writes");
    const wIns = writes.find((w) => w.method === "POST" && w.body?.summary === "Written by a test");
    check("writes: insert logged with the decoded calendar id, no event id, sendUpdates and the body", Array.isArray(writes) && wIns?.calendarId === PRIMARY && wIns.eventId === null && wIns.sendUpdates === "none" && wIns.body.start.timeZone === BUC && wIns.status === 200);
    const wPatch = writes.find((w) => w.method === "PATCH" && w.eventId === ev.id && w.body?.summary === "Renamed");
    check("writes: patch logged with the event id and body", wPatch?.calendarId === PRIMARY && wPatch.sendUpdates === "none");
    check("writes: delete logged, rejected writes too (with their status)", writes.some((w) => w.method === "DELETE" && w.eventId === ev.id && w.status === 204) && writes.some((w) => w.calendarId === HOLIDAYS && w.status === 403));
    check("writes: no GET is in it", writes.every((w) => w.method !== "GET"));
    await wr("POST", PRIMARY, null, { summary: "No sendUpdates given", start: { date: d6 }, end: { date: dd(7) } }, null);
    check("writes: a write without sendUpdates logs null", (await ctl("writes")).at(-1).sendUpdates === null);
    const rlog = await ctl("log");
    check("log: writes are in the request log with method, path, query and body", rlog.some((e) => e.method === "PATCH" && e.path.endsWith("/events/" + ev.id) && e.query.sendUpdates === "none" && e.body?.summary === "Renamed") && rlog.some((e) => e.method === "DELETE" && e.status === 204));
    check("log: tokens stay masked", !JSON.stringify(rlog).includes(wt) && !JSON.stringify(await ctl("writes")).includes(wt));
    await ctl("writes?clear=1");
    check("writes?clear=1 empties the write log", (await ctl("writes")).length === 0);

    // failures and offline act on writes
    const before = (await eventsAll(wt, PRIMARY, "")).items.length;
    await ctl("fail?api=calendar&mode=http500&times=1");
    check("fail calendar http500: the next write fails and changes nothing", (await wr("POST", PRIMARY, null, allDay)).status === 500 && (await eventsAll(wt, PRIMARY, "")).items.length === before);
    check("fail calendar: used up, the next write works", (await wr("POST", PRIMARY, null, allDay)).status === 200);
    await ctl("fail?api=calendar&mode=scope&times=1");
    check("fail calendar scope: a write answers 403 insufficientPermissions", isGErr(await wr("POST", PRIMARY, null, allDay), 403, "insufficientPermissions"));
    await ctl("offline?on=1");
    let dropped = false;
    try { await wr("POST", PRIMARY, null, allDay); } catch { dropped = true; }
    await ctl("offline?on=0");
    check("offline: a write gets no answer and changes nothing", dropped && (await eventsAll(wt, PRIMARY, "")).items.length === before + 1);
    check("offline: the dropped write shows in the write log without a status", (await ctl("writes")).some((w) => w.status === null));
    await ctl("reset");
    check("reset clears the write log", (await ctl("writes")).length === 0);
  }
  // --- offline, lost inserts and finding an added task again (milestone 12)
  {
    const tok = await fresh();
    const dropsWith = async (fn) => { try { await fn(); return false; } catch { return true; } };
    check("offline: state shows false at first", (await state()).offline === false);
    await ctl("offline?on=1");
    check("offline: state shows true", (await state()).offline === true);
    check("offline: a Tasks read gets no answer", await dropsWith(() => api("GET", "/tasks/v1/users/@me/lists", { token: tok })));
    check("offline: a task insert gets no answer", await dropsWith(() => api("POST", "/tasks/v1/lists/@default/tasks", { token: tok, body: { title: "Offline add" } })));
    check("offline: a Calendar read gets no answer", await dropsWith(() => api("GET", "/calendar/v3/users/me/calendarList", { token: tok })));
    check("offline: the OAuth token endpoint gets no answer", await dropsWith(() => form("/token", { grant_type: "refresh_token", refresh_token: "x", client_id: CLIENT, client_secret: SECRET })));
    check("offline: controls keep working", Array.isArray((await state()).lists));
    await ctl("offline?on=0");
    check("offline off: requests answer again", (await api("GET", "/tasks/v1/users/@me/lists", { token: tok })).status === 200);
    check("offline: the dropped insert made no task", !(await state()).tasks.some((t) => t.title === "Offline add"));
    check("offline: the log shows the requests as dropped", (await ctl("log")).some((e) => e.status === "dropped" && e.method === "POST" && e.path.endsWith("/tasks")));
    await ctl("offline?on=1");
    await ctl("reset");
    check("reset ends offline", (await state()).offline === false);

    const tok2 = await fresh();
    const since = new Date(Date.now() - 30000).toISOString();
    const ins = await api("POST", "/tasks/v1/lists/@default/tasks", { token: tok2, body: { title: "Added by the app", due: "2030-01-05T00:00:00.000Z" } });
    check("insert: answers 200 with an id and updated", ins.status === 200 && idRe.test(ins.json.id) && isoRe.test(ins.json.updated));
    const inc = await api("GET", `/tasks/v1/lists/@default/tasks?updatedMin=${enc(since)}&showHidden=true&showCompleted=true&maxResults=100`, { token: tok2 });
    check("find_added read: the inserted task shows with its updated time", inc.status === 200 && inc.json.items?.some((t) => t.id === ins.json.id && t.updated === ins.json.updated && t.title === "Added by the app"));

    await ctl("fail?api=tasks&mode=lost&times=1");
    check("fail lost shows in the state failures", (await state()).failures.some((f) => f.api === "tasks" && f.mode === "lost"));
    check("lost: reads and other writes are not touched and do not use it up", (await api("GET", "/tasks/v1/users/@me/lists", { token: tok2 })).status === 200 && (await api("PATCH", `/tasks/v1/lists/@default/tasks/${ins.json.id}`, { token: tok2, body: { notes: "n" } })).status === 200 && (await state()).failures.length === 1);
    const lostSince = new Date(Date.now() - 30000).toISOString();
    const lostGot = await dropsWith(() => api("POST", "/tasks/v1/lists/@default/tasks", { token: tok2, body: { title: "Lost answer" } }));
    check("lost: the insert gets no answer", lostGot);
    const inc2 = await api("GET", `/tasks/v1/lists/@default/tasks?updatedMin=${enc(lostSince)}&showHidden=true&showCompleted=true&maxResults=100`, { token: tok2 });
    const lostTask = inc2.json.items?.find((t) => t.title === "Lost answer");
    check("lost: the task exists and shows in the updatedMin read with its updated time", !!lostTask && isoRe.test(lostTask.updated) && Date.parse(lostTask.updated) >= Date.parse(lostSince));
    check("lost: one-shot, the next insert is answered", (await api("POST", "/tasks/v1/lists/@default/tasks", { token: tok2, body: { title: "After lost" } })).status === 200 && (await state()).failures.length === 0);
    await ctl("fail?api=tasks&mode=lost&times=2");
    const l1 = await dropsWith(() => api("POST", "/tasks/v1/lists/@default/tasks", { token: tok2, body: { title: "Lost 1" } }));
    const l2 = await dropsWith(() => api("POST", "/tasks/v1/lists/@default/tasks", { token: tok2, body: { title: "Lost 2" } }));
    check("lost times=2: two inserts lost, then answered", l1 && l2 && (await api("POST", "/tasks/v1/lists/@default/tasks", { token: tok2, body: { title: "Lost 3" } })).status === 200);
    check("lost: the log marks the lost answers as dropped", (await ctl("log")).filter((e) => e.status === "dropped" && e.method === "POST").length === 3);
    check("lost: refused for calendar and oauth", (await fetch(BASE + "/control/fail?api=calendar&mode=lost")).status === 400 && (await fetch(BASE + "/control/fail?api=oauth&mode=lost")).status === 400);
  }
} catch (e) {
  failed++;
  console.log(`FAIL  the check script crashed  -> ${e.stack ?? e}`);
} finally {
  if (external) { try { await ctl("reset"); } catch { /* ignore */ } }
  for (const c of children) c.kill();
}
console.log(`\n${passed} passed, ${failed} failed`);
process.exit(failed ? 1 : 0);
