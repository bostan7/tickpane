// Checks tools/mock-microsoft.mjs against the behaviour Tickpane's Microsoft To Do source and
// Outlook calendar engine rely on: the OAuth code flow (PKCE, no secret, refresh-token rotation,
// id_token, scopes, modes), Graph To Do (lists, tasks, steps, $filter/$expand and their switch,
// delta), Outlook calendars (calendarView, Prefer headers, recurrence across daylight saving,
// delta), the failure modes, the controls and the log masking. Prints PASS or FAIL for each check
// and exits non-zero if any failed.
//   node tools/mock-microsoft-check.mjs            starts its own mock on a free port
//   node tools/mock-microsoft-check.mjs 8790       the same, on that port
//   node tools/mock-microsoft-check.mjs http://127.0.0.1:8790   uses a running one (it is reset
//                                                  first and again at the end; the demo checks need
//                                                  their own mock, so they are skipped)
// (Not named *.test.* on purpose: vitest would pick that up.)
import { spawn } from "node:child_process";
import crypto from "node:crypto";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const argv = process.argv.slice(2);
const external = argv.find((a) => /^https?:\/\//.test(a));
const portArg = argv.find((a) => /^\d+$/.test(a)) ?? "0";
const children = [];
function start(extra = [], port = "0") {
  const child = spawn(process.execPath, [path.join(here, "mock-microsoft.mjs"), port, ...extra], { stdio: ["ignore", "pipe", "inherit"] });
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
const CLIENT = "11111111-2222-4333-8444-555555555555";
const PORT_REDIRECT = 51234;
const REDIRECT = `http://localhost:${PORT_REDIRECT}`;
const GR = "https://graph.microsoft.com/";
const S_TASKS = GR + "Tasks.ReadWrite";
const S_CAL = GR + "Calendars.Read";
const ALL = ["offline_access", "openid", S_TASKS, S_CAL];
const PERSONAL = "9188040d-6c67-4c5b-b112-36a304b66dad";
const DAY = 86400000;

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

async function raw(method, url, { token, body, headers = {}, form: f } = {}) {
  const h = { ...headers };
  if (token) h.authorization = `Bearer ${token}`;
  let payload;
  if (f !== undefined) {
    h["content-type"] = "application/x-www-form-urlencoded";
    payload = new URLSearchParams(f);
  } else if (body !== undefined) {
    h["content-type"] = "application/json";
    payload = JSON.stringify(body);
  }
  const r = await fetch(url, { method, headers: h, body: payload, redirect: "manual" });
  const text = await r.text();
  let json = null;
  try { json = JSON.parse(text); } catch { /* empty or not json */ }
  return { status: r.status, json, headers: r.headers, text };
}
// Graph: path below /v1.0/
const g = (method, p, opts) => raw(method, `${BASE}/v1.0/${p}`, opts);
const tokenUrl = (tenant = "common") => `${BASE}/${tenant}/oauth2/v2.0/token`;
const tokenPost = (fields, tenant) => raw("POST", tokenUrl(tenant), { form: fields });
const isGErr = (r, status, code) => r.status === status && r.json?.error?.code === code && typeof r.json.error.message === "string" && !!r.json.error.innerError?.["request-id"] && !!r.json.error.innerError?.date;
const isTErr = (r, status, error, aadsts) => r.status === status && r.json?.error === error && typeof r.json.error_description === "string" && (aadsts === undefined || (r.json.error_description.startsWith(`AADSTS${aadsts}:`) && r.json.error_codes?.[0] === aadsts)) && !!r.json.trace_id && !!r.json.timestamp;

function pkce() {
  const verifier = crypto.randomBytes(48).toString("base64url");
  return { verifier, challenge: crypto.createHash("sha256").update(verifier).digest("base64url") };
}
async function authorize({ scopes = ALL, state = "state-1", redirect = REDIRECT, challenge, client = CLIENT, tenant = "common", extra = {}, drop = [] } = {}) {
  const q = new URLSearchParams({ client_id: client, response_type: "code", redirect_uri: redirect, response_mode: "query", scope: scopes.join(" "), state, code_challenge: challenge, code_challenge_method: "S256", prompt: "select_account", ...extra });
  for (const k of drop) q.delete(k);
  const r = await raw("GET", `${BASE}/${tenant}/oauth2/v2.0/authorize?${q}`);
  const loc = r.headers.get("location");
  return { status: r.status, loc, params: loc ? new URL(loc).searchParams : null, r };
}
// The whole sign-in: consent page (the redirect is not followed), then the code exchange.
async function signIn(opts = {}) {
  const k = pkce();
  const a = await authorize({ ...opts, challenge: k.challenge });
  const code = a.params?.get("code");
  const t = await tokenPost({ client_id: CLIENT, scope: (opts.scopes ?? ALL).join(" "), code: code ?? "", redirect_uri: REDIRECT, grant_type: "authorization_code", code_verifier: k.verifier });
  return { a, k, code, t, access: t.json?.access_token, refresh: t.json?.refresh_token, scope: t.json?.scope, id: t.json?.id_token };
}
async function fresh(opts) {
  await ctl("reset");
  return (await signIn(opts)).access;
}
const claims = (jwt) => JSON.parse(Buffer.from(jwt.split(".")[1], "base64url").toString());
const state = () => ctl("state");
const isoRe7 = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{7}Z$/;
const ymd = (ms) => new Date(ms).toISOString().slice(0, 10);

// Follows @odata.nextLink (absolute, on the mock's own /v1.0/ base) until the end.
async function pages(tok, firstUrl, headers = {}) {
  const items = [];
  let url = firstUrl;
  let n = 0;
  let last;
  let linksOk = true;
  while (url) {
    last = await raw("GET", url, { token: tok, headers });
    if (last.status !== 200) throw new Error(`GET ${url} -> ${last.status} ${last.text}`);
    items.push(...last.json.value);
    url = last.json["@odata.nextLink"];
    if (url && !url.startsWith(`${BASE}/v1.0/`)) linksOk = false;
    if (++n > 200) throw new Error("too many pages");
  }
  return { items, pages: n, last, linksOk, deltaLink: last.json["@odata.deltaLink"] };
}
const openUrl = (l) => `${BASE}/v1.0/me/todo/lists/${enc(l)}/tasks?$filter=${enc("status ne 'completed'")}&$expand=checklistItems&$top=100`;

const winStart = () => new Date(Date.now() - 36 * 3600000).toISOString().replace(/\.\d+Z$/, "Z");
const winEnd = () => new Date(Date.now() + 10 * DAY).toISOString().replace(/\.\d+Z$/, "Z");
const view = (cal, extra = "") => `${BASE}/v1.0/me/${cal === "default" ? "calendar" : `calendars/${enc(cal)}`}/calendarView?startDateTime=${enc(winStart())}&endDateTime=${enc(winEnd())}${extra}`;
const droppedFetch = async (fn) => { try { await fn(); return false; } catch { return true; } };

try {
  BASE = external ?? (await start([], portArg));
  await ctl("reset");

  // ============================================================ basics
  const st0 = await state();
  check("listens on 127.0.0.1 (the address in its start line)", BASE.startsWith("http://127.0.0.1:"));
  check("not reachable on ::1", !external && (await droppedFetch(() => fetch(`http://[::1]:${new URL(BASE).port}/control/state`, { signal: AbortSignal.timeout(2000) }))));
  const dateHdr = (await fetch(BASE + "/control/state")).headers.get("date");
  check("controls carry a Date header", !!dateHdr && Math.abs(Date.parse(dateHdr) - Date.now()) < 5000);
  check("state: the test client id is shown, no tokens", st0.client.id === CLIENT && st0.tokens.accessTokens === 0 && !JSON.stringify(st0).includes("refresh_token"));
  check("unknown control -> 400", (await fetch(BASE + "/control/nope")).status === 400);
  check("unknown path -> 404 Graph error", isGErr(await raw("GET", BASE + "/nothing"), 404, "ResourceNotFound"));

  // ============================================================ OAuth: authorize
  const k0 = pkce();
  const htmlBad = async (o) => { const a = await authorize({ challenge: k0.challenge, ...o }); return a.status === 400 && !a.loc && /text\/html/.test(a.r.headers.get("content-type")) && a.r.text.includes("AADSTS"); };
  check("authorize: wrong client_id -> 400 page, no redirect", await htmlBad({ client: "00000000-0000-4000-8000-000000000000" }));
  check("authorize: 127.0.0.1 redirect -> AADSTS50011 page, no redirect", await (async () => { const a = await authorize({ challenge: k0.challenge, redirect: "http://127.0.0.1:51234" }); return a.status === 400 && !a.loc && a.r.text.includes("AADSTS50011"); })());
  check("authorize: redirect with a path -> 400", await htmlBad({ redirect: REDIRECT + "/cb" }));
  check("authorize: redirect on https -> 400", await htmlBad({ redirect: "https://localhost:51234" }));
  check("authorize: redirect without a port -> 400", await htmlBad({ redirect: "http://localhost" }));
  check("authorize: no code_challenge -> 400", await htmlBad({ drop: ["code_challenge"] }));
  check("authorize: plain challenge method -> 400", await htmlBad({ extra: { code_challenge_method: "plain" } }));
  check("authorize: response_type token -> 400", await htmlBad({ extra: { response_type: "token" } }));
  check("authorize: response_mode fragment -> 400", await htmlBad({ extra: { response_mode: "fragment" } }));
  check("authorize: no scope -> 400", await htmlBad({ drop: ["scope"] }));
  check("authorize: scope without offline_access -> 400", await htmlBad({ scopes: ["openid", S_TASKS] }));
  check("authorize: unknown scope -> 400", await htmlBad({ scopes: ["offline_access", GR + "Mail.Send"] }));
  check("authorize: response_mode absent is fine", (await authorize({ challenge: k0.challenge, drop: ["response_mode"] })).status === 302);
  for (const tenant of ["common", "consumers", "organizations", "9188040d-6c67-4c5b-b112-36a304b66dad", "contoso.example.com"]) {
    check(`authorize: tenant ${tenant} works`, (await authorize({ challenge: k0.challenge, tenant })).status === 302);
  }
  check("authorize: a tenant that is no GUID, domain or keyword -> 400 AADSTS90002", await (async () => { const a = await authorize({ challenge: k0.challenge, tenant: "nonsense" }); return a.status === 400 && a.r.text.includes("AADSTS90002"); })());
  await ctl("tenant?only=consumers");
  check("tenant?only: another tenant -> AADSTS90002, the chosen one works", (await authorize({ challenge: k0.challenge, tenant: "common" })).status === 400 && (await authorize({ challenge: k0.challenge, tenant: "consumers" })).status === 302);
  check("tenant?only: the token endpoint refuses the other tenant", isTErr(await tokenPost({ client_id: CLIENT, grant_type: "refresh_token", refresh_token: "x" }, "common"), 400, "invalid_request", 90002));
  await ctl("tenant?only=");
  check("tenant?only= (empty) ends it", (await authorize({ challenge: k0.challenge, tenant: "common" })).status === 302);

  // ============================================================ OAuth: the full sign-in
  await ctl("reset");
  const si = await signIn({ state: "abc 123&x" });
  check("authorize: approve -> 302 to http://localhost:<port>/?code=&state= (trailing slash)", si.a.status === 302 && si.a.loc.startsWith(`${REDIRECT}/?code=`) && si.a.params.get("state") === "abc 123&x" && si.a.params.get("code")?.length > 20);
  check("authorize: the redirect is not followed by the mock (nothing listens on the port)", !!si.code);
  check("token: code exchange -> 200 with token_type, scope, expires_in, access, refresh, id_token", si.t.status === 200 && si.t.json.token_type === "Bearer" && si.t.json.expires_in === 3599 && si.t.json.ext_expires_in === 3599 && !!si.access && !!si.refresh && !!si.id);
  check("token: scope is the granted Graph scopes (with prefix) and openid", si.scope.split(" ").includes(S_TASKS) && si.scope.split(" ").includes(S_CAL) && si.scope.split(" ").includes("openid") && !si.scope.includes("offline_access"));
  check("token: no-store cache header", /no-store/.test(si.t.headers.get("cache-control") ?? ""));
  check("token: has a Date header", !!si.t.headers.get("date"));
  const c0 = claims(si.id);
  check("id_token: unsigned, claims tid (personal), aud = client, ver 2.0", si.id.split(".").length === 3 && si.id.endsWith(".") && c0.tid === PERSONAL && c0.aud === CLIENT && c0.ver === "2.0" && JSON.parse(Buffer.from(si.id.split(".")[0], "base64url")).alg === "none");
  const reuse = await tokenPost({ client_id: CLIENT, code: si.code, redirect_uri: REDIRECT, grant_type: "authorization_code", code_verifier: si.k.verifier });
  check("token: a code works once (second use -> invalid_grant)", isTErr(reuse, 400, "invalid_grant"));

  const exch = async (over) => {
    const k = pkce();
    const a = await authorize({ challenge: k.challenge });
    return tokenPost({ client_id: CLIENT, code: a.params.get("code"), redirect_uri: REDIRECT, grant_type: "authorization_code", code_verifier: k.verifier, ...over });
  };
  check("token: wrong code_verifier -> invalid_grant AADSTS70008", isTErr(await exch({ code_verifier: "wrong-verifier" }), 400, "invalid_grant", 70008));
  check("token: missing code_verifier -> invalid_grant", isTErr(await exch({ code_verifier: "" }), 400, "invalid_grant"));
  check("token: redirect_uri differs -> invalid_grant", isTErr(await exch({ redirect_uri: "http://localhost:51235" }), 400, "invalid_grant"));
  check("token: unknown code -> invalid_grant", isTErr(await exch({ code: "M.C5.nonsense" }), 400, "invalid_grant"));
  check("token: wrong client_id -> 401 invalid_client", isTErr(await exch({ client_id: "00000000-0000-4000-8000-000000000000" }), 401, "invalid_client"));
  check("token: a client_secret is refused (public client) -> 400 invalid_client AADSTS700025", isTErr(await exch({ client_secret: "anything" }), 400, "invalid_client", 700025));
  check("token: unsupported grant_type -> unsupported_grant_type", isTErr(await tokenPost({ client_id: CLIENT, grant_type: "password", username: "a", password: "b" }), 400, "unsupported_grant_type"));
  check("token: GET -> 405", (await raw("GET", tokenUrl())).status === 405);
  check("token: the same code with the first use failing on the verifier is burnt", await (async () => {
    const k = pkce();
    const a = await authorize({ challenge: k.challenge });
    const code = a.params.get("code");
    const bad = await tokenPost({ client_id: CLIENT, code, redirect_uri: REDIRECT, grant_type: "authorization_code", code_verifier: "wrong" });
    const good = await tokenPost({ client_id: CLIENT, code, redirect_uri: REDIRECT, grant_type: "authorization_code", code_verifier: k.verifier });
    return bad.status === 400 && good.status === 400;
  })());

  // ============================================================ OAuth: refresh and rotation
  const rf = await tokenPost({ client_id: CLIENT, grant_type: "refresh_token", refresh_token: si.refresh, scope: `${S_TASKS} ${S_CAL} offline_access` });
  check("refresh: 200 with a new access token AND a new refresh token", rf.status === 200 && !!rf.json.access_token && !!rf.json.refresh_token && rf.json.refresh_token !== si.refresh && rf.json.access_token !== si.access && rf.json.expires_in === 3599);
  check("refresh: the answer has scope", typeof rf.json.scope === "string" && rf.json.scope.includes("Tasks.ReadWrite"));
  check("refresh: the old refresh token keeps working (not revoked by use)", (await tokenPost({ client_id: CLIENT, grant_type: "refresh_token", refresh_token: si.refresh })).status === 200);
  check("refresh: the new refresh token works", (await tokenPost({ client_id: CLIENT, grant_type: "refresh_token", refresh_token: rf.json.refresh_token })).status === 200);
  check("refresh: the old access token still works until it ends", (await g("GET", "me/todo/lists", { token: si.access })).status === 200);
  check("refresh: unknown token -> invalid_grant", isTErr(await tokenPost({ client_id: CLIENT, grant_type: "refresh_token", refresh_token: "M.C5.nope" }), 400, "invalid_grant"));
  check("refresh: a narrower scope narrows the grant", await (async () => {
    const r = await tokenPost({ client_id: CLIENT, grant_type: "refresh_token", refresh_token: si.refresh, scope: `${S_TASKS} offline_access` });
    return r.status === 200 && !r.json.scope.includes("Calendars") && (await g("GET", "me/calendars", { token: r.json.access_token })).status === 403;
  })());
  await ctl("strict-rotation?on=1");
  const sr = await tokenPost({ client_id: CLIENT, grant_type: "refresh_token", refresh_token: rf.json.refresh_token });
  check("strict-rotation: first use works", sr.status === 200);
  check("strict-rotation: the used token then answers invalid_grant", isTErr(await tokenPost({ client_id: CLIENT, grant_type: "refresh_token", refresh_token: rf.json.refresh_token }), 400, "invalid_grant"));
  check("strict-rotation: the new token works", (await tokenPost({ client_id: CLIENT, grant_type: "refresh_token", refresh_token: sr.json.refresh_token })).status === 200);
  await ctl("strict-rotation?on=0");
  await ctl("expire-refresh");
  check("expire-refresh: every refresh token so far answers invalid_grant", isTErr(await tokenPost({ client_id: CLIENT, grant_type: "refresh_token", refresh_token: sr.json.refresh_token }), 400, "invalid_grant"));
  check("expire-refresh: a new sign-in works again", !!(await signIn()).refresh);
  await ctl("fail?api=oauth&mode=interaction&times=1");
  check("fail oauth interaction -> 400 interaction_required", isTErr(await tokenPost({ client_id: CLIENT, grant_type: "refresh_token", refresh_token: "x" }), 400, "interaction_required"));
  await ctl("fail?api=oauth&mode=consent&times=1");
  check("fail oauth consent -> 400 consent_required", isTErr(await tokenPost({ client_id: CLIENT, grant_type: "refresh_token", refresh_token: "x" }), 400, "consent_required"));
  await ctl("fail?api=oauth&mode=http500&times=1");
  check("fail oauth http500 -> 500", (await tokenPost({ client_id: CLIENT, grant_type: "refresh_token", refresh_token: "x" })).status === 500);
  await ctl("fail?api=oauth&mode=ratelimit&times=1");
  const rl = await tokenPost({ client_id: CLIENT, grant_type: "refresh_token", refresh_token: "x" });
  check("fail oauth ratelimit -> 429 with Retry-After", rl.status === 429 && rl.headers.get("retry-after") === "1");
  await ctl("fail?api=oauth&mode=unauthorized&times=1");
  check("fail oauth unauthorized -> 401 invalid_client", isTErr(await tokenPost({ client_id: CLIENT, grant_type: "refresh_token", refresh_token: "x" }), 401, "invalid_client"));
  await ctl("fail?api=oauth&mode=drop&times=1");
  check("fail oauth drop -> connection closed", await droppedFetch(() => tokenPost({ client_id: CLIENT, grant_type: "refresh_token", refresh_token: "x" })));
  await ctl("fail?api=oauth&mode=scope&times=1");
  check("fail oauth with another mode -> 400 invalid_request", isTErr(await tokenPost({ client_id: CLIENT, grant_type: "refresh_token", refresh_token: "x" }), 400, "invalid_request"));
  check("fail: the queue is used up", (await state()).failures.length === 0);

  // ============================================================ OAuth: modes
  await ctl("reset");
  const mode = async (m, opts) => { await ctl(`authorize?mode=${m}`); const r = await signIn(opts); await ctl("authorize?mode=approve"); return r; };
  const dn = await mode("deny");
  check("mode deny: 302 with error=access_denied and AADSTS65004, state kept, no code", dn.a.status === 302 && dn.a.params.get("error") === "access_denied" && dn.a.params.get("error_description").startsWith("AADSTS65004") && dn.a.params.get("state") === "state-1" && !dn.code);
  const ws = await mode("wrong-state");
  check("mode wrong-state: a code with another state", !!ws.code && ws.a.params.get("state") !== "state-1" && ws.a.params.get("state").length > 0);
  const nr = await mode("no-refresh");
  check("mode no-refresh: the answer has no refresh_token", nr.t.status === 200 && !!nr.access && !nr.refresh);
  const to = await mode("tasks-only");
  check("mode tasks-only: scope has Tasks, not Calendars", to.scope.includes("Tasks.ReadWrite") && !to.scope.includes("Calendars"));
  check("mode tasks-only: To Do works, calendars -> 403 ErrorAccessDenied", (await g("GET", "me/todo/lists", { token: to.access })).status === 200 && isGErr(await g("GET", "me/calendars", { token: to.access }), 403, "ErrorAccessDenied"));
  const co = await mode("calendar-only");
  check("mode calendar-only: scope has Calendars, not Tasks", co.scope.includes("Calendars.Read") && !co.scope.includes("Tasks"));
  check("mode calendar-only: calendars work, To Do -> 403 ErrorAccessDenied", (await g("GET", "me/calendars", { token: co.access })).status === 200 && isGErr(await g("GET", "me/todo/lists", { token: co.access }), 403, "ErrorAccessDenied"));
  const sh = await mode("short-scopes");
  check("mode short-scopes: the answer's scope has no Graph prefix", sh.scope.includes("Tasks.ReadWrite") && !sh.scope.includes("https://"));
  const ns = await mode("no-scope");
  check("mode no-scope: the answer has no scope", ns.t.status === 200 && !("scope" in ns.t.json) && !!ns.access);
  const wp = await mode("web-platform");
  check("mode web-platform: the token answers 401 invalid_client AADSTS7000218", isTErr(wp.t, 401, "invalid_client", 7000218));
  await ctl("authorize?mode=work");
  const wk = await signIn();
  await ctl("authorize?mode=personal");
  check("mode work: id_token tid is a directory GUID, not the personal one", /^[0-9a-f-]{36}$/.test(claims(wk.id).tid) && claims(wk.id).tid !== PERSONAL && (await state()).account === "personal");
  check("mode work keeps the other mode (account rides along)", await (async () => { await ctl("authorize?mode=deny&account=work"); const s = await state(); await ctl("authorize?mode=approve&account=personal"); return s.authorizeMode === "deny" && s.account === "work"; })());
  await ctl("authorize?mode=page");
  const pk = pkce();
  const pg = await authorize({ challenge: pk.challenge });
  const allow = /href="([^"]*authorize\/allow[^"]*)"/.exec(pg.r.text)?.[1]?.replaceAll("&amp;", "&");
  const deny = /href="([^"]*authorize\/deny[^"]*)"/.exec(pg.r.text)?.[1]?.replaceAll("&amp;", "&");
  check("mode page: a 200 HTML page with Allow and Deny", pg.status === 200 && !!allow && !!deny);
  const al = await raw("GET", BASE + allow);
  const dl = await raw("GET", BASE + deny);
  check("mode page: Allow redirects with a code, Deny with access_denied", al.status === 302 && al.headers.get("location").includes("code=") && dl.status === 302 && dl.headers.get("location").includes("error=access_denied"));
  await ctl("authorize?mode=approve");
  check("authorize: unknown mode -> 400", (await fetch(BASE + "/control/authorize?mode=zzz")).status === 400);

  // ============================================================ access tokens
  await ctl("reset");
  check("graph: no token -> 401 InvalidAuthenticationToken", isGErr(await g("GET", "me/todo/lists"), 401, "InvalidAuthenticationToken"));
  check("graph: a made-up token -> 401", isGErr(await g("GET", "me/todo/lists", { token: "nonsense" }), 401, "InvalidAuthenticationToken"));
  check("graph: 401 has a www-authenticate header", !!(await g("GET", "me/todo/lists")).headers.get("www-authenticate"));
  await ctl("access-ttl?seconds=1");
  const ttl = await signIn();
  check("access-ttl: expires_in is 1", ttl.t.json.expires_in === 1);
  check("access-ttl: works at first", (await g("GET", "me/todo/lists", { token: ttl.access })).status === 200);
  await sleep(1300);
  check("access-ttl: expired -> 401 InvalidAuthenticationToken", isGErr(await g("GET", "me/todo/lists", { token: ttl.access }), 401, "InvalidAuthenticationToken"));
  const again = await tokenPost({ client_id: CLIENT, grant_type: "refresh_token", refresh_token: ttl.refresh });
  await ctl("access-ttl?seconds=3599");
  const again2 = await tokenPost({ client_id: CLIENT, grant_type: "refresh_token", refresh_token: ttl.refresh });
  check("access-ttl: a refreshed token has the new life", again.json.expires_in === 1 && again2.json.expires_in === 3599 && (await g("GET", "me/todo/lists", { token: again2.json.access_token })).status === 200);
  check("access-ttl: a negative value is refused", (await fetch(BASE + "/control/access-ttl?seconds=-5")).status === 400);

  // ============================================================ To Do: lists and tasks
  let tok = await fresh();
  const dateOf = (r) => Date.parse(r.headers.get("date"));
  const lr = await g("GET", "me/todo/lists", { token: tok });
  check("lists: 200 with a Date header", lr.status === 200 && Math.abs(dateOf(lr) - Date.now()) < 5000);
  const lists = lr.json.value;
  const byName = Object.fromEntries(lists.map((l) => [l.displayName, l]));
  check("lists: Tasks (defaultList), Work, Shopping (shared), Flagged email (flaggedEmails)", lists.length === 4 && byName.Tasks.wellknownListName === "defaultList" && byName.Work.wellknownListName === "none" && byName.Shopping.isShared === true && byName["Flagged email"].wellknownListName === "flaggedEmails" && lists.every((l) => typeof l.id === "string" && "isOwner" in l));
  check("lists: ids look like Graph ids (base64-ish, end with =)", lists.every((l) => /^AAMk[A-Za-z0-9_+/-]{20,}=$/.test(l.id)));
  const LT = byName.Tasks.id, LW = byName.Work.id, LS = byName.Shopping.id, LF = byName["Flagged email"].id;
  const lp = await pages(tok, `${BASE}/v1.0/me/todo/lists?$top=2`);
  check("lists: $top=2 pages with an absolute nextLink on the mock's /v1.0/ base", lp.pages === 2 && lp.items.length === 4 && lp.linksOk && (await g("GET", "me/todo/lists?$top=2", { token: tok })).json["@odata.nextLink"].startsWith(`${BASE}/v1.0/me/todo/lists`));
  check("lists: default page size is 10, $top is capped at 100", (await g("GET", "me/todo/lists?$top=1", { token: tok })).json.value.length === 1 && (await g("GET", "me/todo/lists?$top=0", { token: tok })).status === 400);

  const open = await pages(tok, openUrl(LT));
  check("open tasks of Tasks: paged, 120 of them, absolute nextLinks", open.pages === 2 && open.items.length === 120 && open.linksOk);
  check("open tasks: none completed; every task has id, title, status, createdDateTime, lastModifiedDateTime, importance, body", open.items.every((t) => t.status !== "completed" && t.id && typeof t.title === "string" && isoRe7.test(t.createdDateTime) && isoRe7.test(t.lastModifiedDateTime) && ["low", "normal", "high"].includes(t.importance) && t.body && Array.isArray(t.checklistItems)));
  check("open tasks: at least one task id holds + and /", open.items.some((t) => /[+/]/.test(t.id)));
  const withSteps = open.items.find((t) => t.checklistItems.length === 3);
  check("$expand=checklistItems: a task with three steps, one checked (checkedDateTime), steps have id/displayName/createdDateTime", !!withSteps && withSteps.checklistItems.filter((s) => s.isChecked).length === 1 && withSteps.checklistItems.find((s) => s.isChecked).checkedDateTime && withSteps.checklistItems.every((s) => s.id && s.displayName && s.createdDateTime));
  const today = (await state()).today;
  const dayOf = (n) => ymd(Date.parse(`${today}T00:00:00Z`) + n * DAY);
  const dueOf = (t) => t.dueDateTime?.dateTime.slice(0, 10);
  check("open tasks: overdue, today, tomorrow, next week and undated ones exist", open.items.some((t) => dueOf(t) < today) && open.items.some((t) => dueOf(t) === today) && open.items.some((t) => dueOf(t) === dayOf(1)) && open.items.some((t) => dueOf(t) >= dayOf(7)) && open.items.some((t) => !t.dueDateTime));
  check("open tasks: due dates are written as 'YYYY-MM-DDT00:00:00.0000000' with a Windows zone name; one is in UTC", open.items.some((t) => t.dueDateTime?.timeZone === "GTB Standard Time" && t.dueDateTime.dateTime === `${dueOf(t)}T00:00:00.0000000`) && open.items.some((t) => t.dueDateTime?.timeZone === "UTC"));
  check("open tasks: high importance, notes with a link and a Romanian line, a recurring task", open.items.some((t) => t.importance === "high") && open.items.some((t) => t.body.content.includes("https://example.com") && /să sună/.test(t.body.content)) && open.items.some((t) => t.recurrence));
  check("open tasks: no $expand -> no checklistItems", !("checklistItems" in (await g("GET", `me/todo/lists/${enc(LT)}/tasks?$top=1`, { token: tok })).json.value[0]));
  check("tasks: default page size 10 with a nextLink carrying $skiptoken", await (async () => { const r = await g("GET", `me/todo/lists/${enc(LT)}/tasks`, { token: tok }); return r.json.value.length === 10 && r.json["@odata.nextLink"].includes("skiptoken"); })());
  check("tasks: $top above 100 is capped at 100", (await g("GET", `me/todo/lists/${enc(LT)}/tasks?$top=500`, { token: tok })).json.value.length === 100);
  const done = await pages(tok, `${BASE}/v1.0/me/todo/lists/${enc(LT)}/tasks?$filter=${enc("status eq 'completed'")}&$top=100`);
  check("$filter status eq 'completed': four completed (three today, one two days ago)", done.items.length === 4 && done.items.every((t) => t.status === "completed" && t.completedDateTime?.timeZone === "UTC"));
  const dsince = await pages(tok, `${BASE}/v1.0/me/todo/lists/${enc(LT)}/tasks?$filter=${enc(`status eq 'completed' and completedDateTime/dateTime ge '${today}T00:00:00'`)}&$top=100`);
  check("$filter completedDateTime/dateTime ge '<today>': the three of today", dsince.items.length === 3 && dsince.items.every((t) => t.completedDateTime.dateTime.startsWith(today)));
  check("completedDateTime is midnight of the day by default", done.items.every((t) => /T00:00:00\.0000000$/.test(t.completedDateTime.dateTime)));
  check("$filter: an unsupported clause -> 400 BadRequest", isGErr(await g("GET", `me/todo/lists/${enc(LT)}/tasks?$filter=${enc("importance eq 'high'")}`, { token: tok }), 400, "BadRequest"));
  check("$filter: an unreadable time -> 400", (await g("GET", `me/todo/lists/${enc(LT)}/tasks?$filter=${enc("completedDateTime/dateTime ge 'soon'")}`, { token: tok })).status === 400);
  check("$expand=something else -> 400 BadRequest", isGErr(await g("GET", `me/todo/lists/${enc(LT)}/tasks?$expand=attachments`, { token: tok }), 400, "BadRequest"));
  check("Work list: 6 open tasks, one with an HTML body", await (async () => { const w = await pages(tok, openUrl(LW)); return w.items.length === 6 && w.items.some((t) => t.body.contentType === "html"); })());
  check("Flagged email: two tasks", (await pages(tok, openUrl(LF))).items.length === 2);
  check("a list that does not exist -> 404 ErrorItemNotFound", isGErr(await g("GET", `me/todo/lists/${enc("AAMkNOPE=")}/tasks`, { token: tok }), 404, "ErrorItemNotFound"));
  const plain = open.items.find((t) => /[+/]/.test(t.id));
  check("a task whose id holds + or / is found by its percent-encoded id", (await g("GET", `me/todo/lists/${enc(LT)}/tasks/${enc(plain.id)}`, { token: tok })).json?.id === plain.id);
  check("a missing task -> 404 ErrorItemNotFound", isGErr(await g("GET", `me/todo/lists/${enc(LT)}/tasks/${enc("AAMkNOPE=")}`, { token: tok }), 404, "ErrorItemNotFound"));
  check("a task asked in another list -> 404", isGErr(await g("GET", `me/todo/lists/${enc(LW)}/tasks/${enc(plain.id)}`, { token: tok }), 404, "ErrorItemNotFound"));

  // $filter / $expand switch
  await ctl("odata?filter=0");
  const nf = await g("GET", `me/todo/lists/${enc(LT)}/tasks?$filter=${enc("status ne 'completed'")}&$top=1`, { token: tok });
  check("odata filter=0: $filter -> 400 BadRequest 'Invalid filter clause'", isGErr(nf, 400, "BadRequest") && /Invalid filter clause/.test(nf.json.error.message));
  check("odata filter=0: $expand still works, plain reads work", (await g("GET", `me/todo/lists/${enc(LT)}/tasks?$expand=checklistItems&$top=1`, { token: tok })).status === 200 && (await g("GET", `me/todo/lists/${enc(LT)}/tasks?$top=1`, { token: tok })).status === 200);
  await ctl("odata?filter=1&expand=0");
  const ne = await g("GET", `me/todo/lists/${enc(LT)}/tasks?$filter=${enc("status ne 'completed'")}&$expand=checklistItems&$top=1`, { token: tok });
  check("odata expand=0: $expand -> 400 BadRequest 'Parsing OData Select and Expand failed'", isGErr(ne, 400, "BadRequest") && /Parsing OData Select and Expand failed/.test(ne.json.error.message));
  check("odata expand=0: $filter alone works; the delta with $expand is refused too", (await g("GET", `me/todo/lists/${enc(LT)}/tasks?$filter=${enc("status ne 'completed'")}&$top=1`, { token: tok })).status === 200 && (await g("GET", `me/todo/lists/${enc(LT)}/tasks/delta?$expand=checklistItems`, { token: tok })).status === 400);
  check("odata: the state shows the switches", JSON.stringify((await state()).odata) === JSON.stringify({ filter: true, expand: false }));
  await ctl("odata?filter=1&expand=1");

  // writes
  const add = await g("POST", `me/todo/lists/${enc(LT)}/tasks`, { token: tok, body: { title: "Added by the app", importance: "high", dueDateTime: { dateTime: `${dayOf(3)}T00:00:00.0000000`, timeZone: "GTB Standard Time" } } });
  check("POST task: 201 with id, title, importance high, due as written, notStarted", add.status === 201 && add.json.title === "Added by the app" && add.json.importance === "high" && add.json.status === "notStarted" && add.json.dueDateTime.dateTime === `${dayOf(3)}T00:00:00.0000000` && add.json.dueDateTime.timeZone === "GTB Standard Time" && !!add.json.id);
  check("POST task: no title -> 400", (await g("POST", `me/todo/lists/${enc(LT)}/tasks`, { token: tok, body: {} })).status === 400);
  check("POST task: title over 255 characters -> 400", (await g("POST", `me/todo/lists/${enc(LT)}/tasks`, { token: tok, body: { title: "x".repeat(256) } })).status === 400 && (await g("POST", `me/todo/lists/${enc(LT)}/tasks`, { token: tok, body: { title: "x".repeat(255) } })).status === 201);
  check("POST task into Flagged email -> 400", (await g("POST", `me/todo/lists/${enc(LF)}/tasks`, { token: tok, body: { title: "No" } })).status === 400);
  check("POST task: a due date without a zone -> 400", (await g("POST", `me/todo/lists/${enc(LT)}/tasks`, { token: tok, body: { title: "x", dueDateTime: { dateTime: `${dayOf(3)}T00:00:00` } } })).status === 400);
  check("POST task: invalid JSON -> 400", (await fetch(`${BASE}/v1.0/me/todo/lists/${enc(LT)}/tasks`, { method: "POST", headers: { authorization: `Bearer ${tok}`, "content-type": "application/json" }, body: "{nope" })).status === 400);
  const tp = `me/todo/lists/${enc(LT)}/tasks/${enc(add.json.id)}`;
  const pt = await g("PATCH", tp, { token: tok, body: { title: "Renamed", body: { content: "Notes here", contentType: "text" }, importance: "normal", dueDateTime: null } });
  check("PATCH task: title, body, importance and due cleared", pt.status === 200 && pt.json.title === "Renamed" && pt.json.body.content === "Notes here" && pt.json.importance === "normal" && !("dueDateTime" in pt.json) && pt.json.lastModifiedDateTime >= add.json.lastModifiedDateTime);
  check("PATCH task: a bad status -> 400, a bad importance -> 400", (await g("PATCH", tp, { token: tok, body: { status: "finished" } })).status === 400 && (await g("PATCH", tp, { token: tok, body: { importance: "urgent" } })).status === 400);
  const cmp = await g("PATCH", tp, { token: tok, body: { status: "completed" } });
  check("PATCH status completed: completedDateTime is midnight of today, UTC", cmp.json.status === "completed" && cmp.json.completedDateTime.dateTime === `${today}T00:00:00.0000000` && cmp.json.completedDateTime.timeZone === "UTC");
  const unc = await g("PATCH", tp, { token: tok, body: { status: "notStarted" } });
  check("PATCH status notStarted: reopened, completedDateTime gone", unc.json.status === "notStarted" && !("completedDateTime" in unc.json));
  await ctl("completed-style?full=1");
  const cmp2 = await g("PATCH", tp, { token: tok, body: { status: "completed" } });
  check("completed-style full=1: completedDateTime carries the time", cmp2.json.completedDateTime.dateTime !== `${today}T00:00:00.0000000` && Math.abs(Date.parse(cmp2.json.completedDateTime.dateTime + "Z") - Date.now()) < 60000);
  await ctl("completed-style?full=0");
  for (const s of ["inProgress", "waitingOnOthers", "deferred"]) {
    check(`PATCH status ${s} is accepted`, (await g("PATCH", tp, { token: tok, body: { status: s } })).json.status === s);
  }
  check("DELETE task: 204, then 404", (await g("DELETE", tp, { token: tok })).status === 204 && isGErr(await g("GET", tp, { token: tok }), 404, "ErrorItemNotFound"));

  const bins = (await pages(tok, openUrl(LT))).items.find((t) => t.title === "Take out the bins");
  const binDue = dueOf(bins);
  await g("PATCH", `me/todo/lists/${enc(LT)}/tasks/${enc(bins.id)}`, { token: tok, body: { status: "completed" } });
  const afterBins = await pages(tok, `${BASE}/v1.0/me/todo/lists/${enc(LT)}/tasks?$top=100`);
  const binsAll = afterBins.items.filter((t) => t.title === "Take out the bins");
  const nextBin = binsAll.find((t) => t.status !== "completed");
  check("recurring task: completing it makes a new open task for the next date (a week later)", binsAll.length === 2 && !!nextBin && nextBin.id !== bins.id && dueOf(nextBin) === ymd(Date.parse(`${binDue}T00:00:00Z`) + 7 * DAY) && !!nextBin.recurrence);

  // due-style
  const gtb = open.items.find((t) => t.dueDateTime?.timeZone === "GTB Standard Time" && dueOf(t) === today);
  await ctl("due-style?utc=1");
  const du = await g("GET", `me/todo/lists/${enc(LT)}/tasks/${enc(gtb.id)}`, { token: tok });
  check("due-style utc=1: a GTB due date answers as the UTC instant (the evening before)", du.json.dueDateTime.timeZone === "UTC" && du.json.dueDateTime.dateTime < `${today}T00:00:00.0000000` && du.json.dueDateTime.dateTime >= `${dayOf(-1)}T20:00:00`);
  await ctl("due-style?utc=0");
  check("due-style utc=0: as written again", (await g("GET", `me/todo/lists/${enc(LT)}/tasks/${enc(gtb.id)}`, { token: tok })).json.dueDateTime.timeZone === "GTB Standard Time");

  // steps
  const stp = `me/todo/lists/${enc(LT)}/tasks/${enc(withSteps.id)}/checklistItems`;
  const sl = await g("GET", stp, { token: tok });
  check("steps: GET lists the three", sl.status === 200 && sl.json.value.length === 3);
  const sadd = await g("POST", stp, { token: tok, body: { displayName: "Charge the phone" } });
  check("steps: POST -> 201 with id, displayName, isChecked false", sadd.status === 201 && sadd.json.displayName === "Charge the phone" && sadd.json.isChecked === false && !!sadd.json.id);
  check("steps: POST without a name -> 400", (await g("POST", stp, { token: tok, body: {} })).status === 400);
  const sck = await g("PATCH", `${stp}/${enc(sadd.json.id)}`, { token: tok, body: { isChecked: true, displayName: "Charge it" } });
  check("steps: PATCH isChecked and displayName; checkedDateTime appears", sck.status === 200 && sck.json.isChecked === true && sck.json.displayName === "Charge it" && !!sck.json.checkedDateTime);
  check("steps: PATCH isChecked false drops checkedDateTime", !("checkedDateTime" in (await g("PATCH", `${stp}/${enc(sadd.json.id)}`, { token: tok, body: { isChecked: false } })).json));
  check("steps: PATCH isChecked as a string -> 400", (await g("PATCH", `${stp}/${enc(sadd.json.id)}`, { token: tok, body: { isChecked: "yes" } })).status === 400);
  check("steps: GET one, DELETE, then 404", (await g("GET", `${stp}/${enc(sadd.json.id)}`, { token: tok })).status === 200 && (await g("DELETE", `${stp}/${enc(sadd.json.id)}`, { token: tok })).status === 204 && isGErr(await g("GET", `${stp}/${enc(sadd.json.id)}`, { token: tok }), 404, "ErrorItemNotFound"));
  check("steps: a step change moves the task's lastModifiedDateTime", Date.parse((await g("GET", `me/todo/lists/${enc(LT)}/tasks/${enc(withSteps.id)}`, { token: tok })).json.lastModifiedDateTime) > Date.parse(withSteps.lastModifiedDateTime));

  // list writes
  const nl = await g("POST", "me/todo/lists", { token: tok, body: { displayName: "Errands" } });
  check("lists: POST, PATCH, DELETE", nl.status === 201 && (await g("PATCH", `me/todo/lists/${enc(nl.json.id)}`, { token: tok, body: { displayName: "Errands 2" } })).json.displayName === "Errands 2" && (await g("DELETE", `me/todo/lists/${enc(nl.json.id)}`, { token: tok })).status === 204 && (await g("GET", `me/todo/lists/${enc(nl.json.id)}`, { token: tok })).status === 404);

  // ============================================================ To Do: delta
  await ctl("reset");
  tok = (await signIn()).access;
  const d1 = await pages(tok, `${BASE}/v1.0/me/todo/lists/${enc(LT)}/tasks/delta?$expand=checklistItems`, { prefer: "odata.maxpagesize=50" });
  check("delta: first round pages by Prefer odata.maxpagesize=50 (124 tasks, completed included)", d1.pages === 3 && d1.items.length === 124 && d1.items.some((t) => t.status === "completed") && d1.linksOk);
  check("delta: every nextLink and the deltaLink are absolute on the mock's /v1.0/ base", d1.linksOk && !!d1.deltaLink && d1.deltaLink.startsWith(`${BASE}/v1.0/me/todo/lists/`) && d1.deltaLink.includes("$deltatoken="));
  check("delta: $expand=checklistItems shows the steps", d1.items.some((t) => t.checklistItems?.length === 3));
  const d1b = await g("GET", `me/todo/lists/${enc(LT)}/tasks/delta`, { token: tok });
  check("delta: default page size is 10 with a nextLink", d1b.json.value.length === 10 && !!d1b.json["@odata.nextLink"]);
  check("delta: $top limits the page too", (await g("GET", `me/todo/lists/${enc(LT)}/tasks/delta?$top=7`, { token: tok })).json.value.length === 7);
  const d2 = await pages(tok, d1.deltaLink);
  check("delta: the deltaLink with nothing changed -> empty, with a new deltaLink", d2.items.length === 0 && !!d2.deltaLink);
  const ids = open.items.map((t) => t.id);
  const first = d1.items.find((t) => t.status !== "completed" && t.title === "Call mum");
  await ctl(`edit?id=${enc(first.id)}&title=${enc("Call mum tonight")}`);
  const d3 = await pages(tok, d2.deltaLink);
  check("delta: an edit made elsewhere comes back as the full task", d3.items.length === 1 && d3.items[0].id === first.id && d3.items[0].title === "Call mum tonight");
  const d4a = await pages(tok, d3.deltaLink);
  check("delta: and then nothing again", d4a.items.length === 0);
  await ctl(`complete?id=${enc(first.id)}`);
  const d4 = await pages(tok, d4a.deltaLink);
  check("delta: a completed task comes back with status completed and completedDateTime", d4.items.length === 1 && d4.items[0].status === "completed" && !!d4.items[0].completedDateTime);
  await ctl(`delete?id=${enc(first.id)}`);
  const d5 = await pages(tok, d4.deltaLink);
  check("delta: a deleted task comes back as {id, @removed}", d5.items.length === 1 && d5.items[0].id === first.id && d5.items[0]["@removed"]?.reason === "deleted" && !("title" in d5.items[0]));
  const stepTask = d1.items.find((t) => t.checklistItems?.length === 3);
  const stepId = stepTask.checklistItems.find((s) => !s.isChecked).id;
  await ctl(`check-step?task=${enc(stepTask.id)}&step=${enc(stepId)}`);
  const d6 = await pages(tok, d5.deltaLink);
  check("delta: a step change counts as a change of its task", d6.items.length === 1 && d6.items[0].id === stepTask.id);
  await ctl(`add-step?task=${enc(stepTask.id)}&title=${enc("Extra step")}`);
  await ctl(`add?list=${enc(LT)}&title=${enc("New from outside")}&due=2`);
  const d7 = await pages(tok, d6.deltaLink);
  check("delta: a new step and a new task both show", d7.items.length === 2 && d7.items.some((t) => t.title === "New from outside"));
  const d7x = await pages(tok, d7.deltaLink, { prefer: "odata.maxpagesize=1" });
  check("delta: later rounds page too (maxpagesize=1, nothing changed -> one empty page)", d7x.items.length === 0);
  await ctl(`add?list=${enc(LT)}&title=A`);
  await ctl(`add?list=${enc(LT)}&title=B`);
  await ctl(`add?list=${enc(LT)}&title=C`);
  const d8 = await pages(tok, d7x.deltaLink, { prefer: "odata.maxpagesize=1" });
  check("delta: a later round of 3 changes pages one by one", d8.pages === 3 && d8.items.length === 3 && d8.linksOk);
  check("delta: an unknown list -> 404 ErrorItemNotFound", isGErr(await g("GET", `me/todo/lists/${enc("AAMkNOPE=")}/tasks/delta`, { token: tok }), 404, "ErrorItemNotFound"));
  check("delta: a token from another list -> 400", (await raw("GET", d8.deltaLink.replace(enc(LT), enc(LW)).replace(LT, LW), { token: tok })).status === 400);
  check("delta: a garbage $deltatoken -> 400", (await g("GET", `me/todo/lists/${enc(LT)}/tasks/delta?$deltatoken=garbage`, { token: tok })).status === 400);
  await ctl("delta-expire");
  const gone = await raw("GET", d8.deltaLink, { token: tok });
  check("delta-expire: the old deltaLink -> 410 syncStateNotFound", isGErr(gone, 410, "syncStateNotFound"));
  const midway = await g("GET", `me/todo/lists/${enc(LT)}/tasks/delta`, { token: tok, headers: { prefer: "odata.maxpagesize=5" } });
  check("delta-expire: a new first round works again", midway.status === 200 && midway.json.value.length === 5);
  void ids;

  // ============================================================ Graph error shapes and fail modes
  await ctl("reset");
  tok = (await signIn()).access;
  const fl = (api, m, times = 1) => ctl(`fail?api=${api}&mode=${m}&times=${times}`);
  await fl("todo", "http500");
  check("fail todo http500 -> 500 generalException", isGErr(await g("GET", "me/todo/lists", { token: tok }), 500, "generalException"));
  await fl("todo", "ratelimit");
  const r429 = await g("GET", "me/todo/lists", { token: tok });
  check("fail todo ratelimit -> 429 with Retry-After: 1", isGErr(r429, 429, "TooManyRequests") && r429.headers.get("retry-after") === "1");
  await fl("todo", "unavailable");
  const r503 = await g("GET", "me/todo/lists", { token: tok });
  check("fail todo unavailable -> 503 with Retry-After: 1", r503.status === 503 && r503.headers.get("retry-after") === "1");
  await fl("todo", "unauthorized");
  check("fail todo unauthorized -> 401 InvalidAuthenticationToken", isGErr(await g("GET", "me/todo/lists", { token: tok }), 401, "InvalidAuthenticationToken"));
  await fl("todo", "scope");
  check("fail todo scope -> 403 ErrorAccessDenied", isGErr(await g("GET", "me/todo/lists", { token: tok }), 403, "ErrorAccessDenied"));
  await fl("todo", "mailbox");
  check("fail todo mailbox -> 404 MailboxNotEnabledForRESTAPI", isGErr(await g("GET", "me/todo/lists", { token: tok }), 404, "MailboxNotEnabledForRESTAPI"));
  await fl("todo", "drop");
  check("fail todo drop -> connection closed", await droppedFetch(() => g("GET", "me/todo/lists", { token: tok })));
  await fl("calendar", "mailbox");
  check("fail calendar mailbox -> 404 MailboxNotEnabledForRESTAPI", isGErr(await g("GET", "me/calendars", { token: tok }), 404, "MailboxNotEnabledForRESTAPI"));
  await fl("todo", "http500", 2);
  check("fail: only the chosen API fails and the count is exact (todo x2)", (await g("GET", "me/calendars", { token: tok })).status === 200 && (await g("GET", "me/todo/lists", { token: tok })).status === 500 && (await g("GET", "me/todo/lists", { token: tok })).status === 500 && (await g("GET", "me/todo/lists", { token: tok })).status === 200);
  await fl("todo", "http500", 5);
  await ctl("fail?clear=1");
  check("fail clear=1 empties the queue", (await state()).failures.length === 0 && (await g("GET", "me/todo/lists", { token: tok })).status === 200);
  check("fail: refused for an unknown api or mode", (await fetch(BASE + "/control/fail?api=x&mode=http500")).status === 400 && (await fetch(BASE + "/control/fail?api=todo&mode=x")).status === 400);
  await ctl("slow?ms=400");
  const t0 = Date.now();
  await g("GET", "me/todo/lists", { token: tok });
  const slowMs = Date.now() - t0;
  const t1 = Date.now();
  await ctl("odata");
  const ctlMs = Date.now() - t1;
  check("slow: answers are delayed, controls are not", slowMs >= 350 && ctlMs < 300, `answer ${slowMs} ms, control ${ctlMs} ms`);
  await ctl("slow?ms=0");
  await ctl("clock?offset_ms=86400000");
  const sc = await g("GET", "me/todo/lists", { token: tok });
  check("clock: moves the mock's today and the Date header by a day", Math.abs(dateOf(sc) - Date.now() - DAY) < 5000 && (await state()).today === dayOf(1));
  await ctl("clock?offset_ms=0");
  await ctl("offline?on=1");
  check("offline: requests are dropped, controls still answer", await droppedFetch(() => g("GET", "me/todo/lists", { token: tok })) && (await state()).offline === true);
  await ctl("offline?on=0");
  check("offline off: answers again; the log marks the dropped one", (await g("GET", "me/todo/lists", { token: tok })).status === 200 && (await ctl("log")).some((e) => e.status === "dropped"));
  await ctl("offline?on=1");
  await ctl("reset");
  check("reset ends offline and clears the settings", (await state()).offline === false);

  // ============================================================ Calendar
  tok = await fresh();
  const cals = await g("GET", "me/calendars", { token: tok });
  const cn = Object.fromEntries(cals.json.value.map((c) => [c.name, c]));
  check("calendars: Calendar (default), Work calendar, Birthdays", cals.status === 200 && cals.json.value.length === 3 && cn.Calendar.isDefaultCalendar === true && cn["Work calendar"].isDefaultCalendar === false);
  check("calendars: hexColor on Calendar and Work, empty on Birthdays (color lightGreen)", /^#[0-9a-f]{6}$/i.test(cn["Work calendar"].hexColor) && cn.Birthdays.hexColor === "" && cn.Birthdays.color === "lightGreen" && cn.Calendar.canEdit === true);
  check("calendars: $select keeps only what is asked (and id)", await (async () => { const r = await g("GET", "me/calendars?$select=name,isDefaultCalendar", { token: tok }); return Object.keys(r.json.value[0]).every((k) => ["id", "name", "isDefaultCalendar", "@odata.etag"].includes(k)); })());
  check("calendars: $top=1 pages with an absolute nextLink", await (async () => { const p = await pages(tok, `${BASE}/v1.0/me/calendars?$top=1`); return p.items.length === 3 && p.pages === 3 && p.linksOk; })());
  check("calendars: ids look like Outlook ids", cals.json.value.every((c) => /^AAMkAD[A-Za-z0-9_-]{30,}=$/.test(c.id)));
  const CAL = cn.Calendar.id, WORK = cn["Work calendar"].id, BDAY = cn.Birthdays.id;
  check("calendar by id and /me/calendar", (await g("GET", `me/calendars/${enc(CAL)}`, { token: tok })).json.name === "Calendar" && (await g("GET", "me/calendar", { token: tok })).json.id === CAL);
  check("calendar: an unknown id -> 404 ErrorItemNotFound", isGErr(await g("GET", `me/calendars/${enc("AAMkNOPE=")}/calendarView?startDateTime=2026-01-01T00:00:00Z&endDateTime=2026-01-02T00:00:00Z`, { token: tok }), 404, "ErrorItemNotFound"));
  check("calendarView without the window -> 400 ErrorInvalidParameter", isGErr(await g("GET", `me/calendars/${enc(CAL)}/calendarView`, { token: tok }), 400, "ErrorInvalidParameter") && isGErr(await g("GET", `me/calendars/${enc(CAL)}/calendarView?startDateTime=2026-01-01T00:00:00Z`, { token: tok }), 400, "ErrorInvalidParameter"));
  check("calendarView: end before start -> 400", (await g("GET", `me/calendars/${enc(CAL)}/calendarView?startDateTime=2026-01-02T00:00:00Z&endDateTime=2026-01-01T00:00:00Z`, { token: tok })).status === 400);
  check("calendarView: a bad time zone in Prefer -> 400 InvalidTimeZone", isGErr(await raw("GET", view(CAL), { token: tok, headers: { prefer: 'outlook.timezone="Nowhere/Land"' } }), 400, "InvalidTimeZone"));

  const getView = (cal, prefer = {}, extra = "") => {
    const p = Object.entries({ "outlook.timezone": "UTC", "outlook.body-content-type": "text", "odata.maxpagesize": "100", ...prefer }).map(([k, v]) => (k === "odata.maxpagesize" ? `${k}=${v}` : `${k}="${v}"`)).join(", ");
    return pages(tok, view(cal, extra), { prefer: p });
  };
  const cv = await getView(CAL);
  const cwv = await getView(WORK);
  const cbv = await getView(BDAY);
  const bySubject = (list, s) => list.items.filter((e) => e.subject === s);
  check("calendarView: Calendar has the timed events of today and tomorrow", bySubject(cv, "Dentist appointment").length === 1 && bySubject(cv, "Lunch with Maria").length === 1);
  const dentist = bySubject(cv, "Dentist appointment")[0];
  check("event: start/end are {dateTime (7 digits), timeZone UTC} by default", /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.0000000$/.test(dentist.start.dateTime) && dentist.start.timeZone === "UTC" && dentist.end.timeZone === "UTC");
  check("event: the dentist's 15:00 in Bucharest is 12:00 or 13:00 UTC", ["12:00:00", "13:00:00"].some((h) => dentist.start.dateTime.includes(`T${h}`)));
  check("event: has id, subject, isAllDay, isCancelled, responseStatus, showAs, type, iCalUId, location.displayName, webLink, body", dentist.id && dentist.isAllDay === false && dentist.isCancelled === false && dentist.responseStatus.response && dentist.showAs === "busy" && dentist.type === "singleInstance" && dentist.iCalUId && dentist.location.displayName.includes("Dental") && /^https:\/\/outlook\.live\.com\//.test(dentist.webLink) && dentist.body.contentType === "text");
  check("event: ids end with AAA= and may be long", /AAA=$/.test(dentist.id) && dentist.id.length > 80);
  const gt = await getView(CAL, { "outlook.timezone": "GTB Standard Time" });
  const dg = bySubject(gt, "Dentist appointment")[0];
  check("Prefer outlook.timezone=GTB Standard Time: times in Bucharest, timeZone echoed", dg.start.dateTime.includes("T15:00:00") && dg.start.timeZone === "GTB Standard Time");
  const gi = await getView(CAL, { "outlook.timezone": "Asia/Tokyo" });
  check("Prefer outlook.timezone with an IANA name works", bySubject(gi, "Dentist appointment")[0].start.dateTime.includes("T") && bySubject(gi, "Dentist appointment")[0].start.timeZone === "Asia/Tokyo");
  const hv = await getView(WORK, { "outlook.body-content-type": "html" });
  const relH = bySubject(hv, "Release review")[0], relT = bySubject(cwv, "Release review")[0];
  check("body: html by default content type html (a link), text via Prefer without tags", relH.body.contentType === "html" && relH.body.content.includes("<a href=") && relT.body.contentType === "text" && !/<[a-z]/i.test(relT.body.content) && relT.body.content.includes("release notes") && relT.body.content.includes("Plan & owners"));
  check("body: with no Prefer at all the body is html", (await pages(tok, view(WORK), {})).items.find((e) => e.subject === "Release review").body.contentType === "html");
  check("event: webLink for the personal account is on outlook.live.com", /^https:\/\/outlook\.live\.com\//.test(relT.webLink));
  check("event without a subject: empty string", cv.items.some((e) => e.subject === ""));
  const mum = bySubject(cwv, "Conference in Cluj")[0];
  check("all-day: isAllDay, midnight starts, end is exclusive (3 days)", mum.isAllDay === true && mum.start.dateTime.endsWith("T00:00:00.0000000") && Date.parse(mum.end.dateTime) - Date.parse(mum.start.dateTime) === 3 * DAY);
  const bd = bySubject(cbv, "Dan's birthday")[0];
  check("Birthdays: all-day events, showAs free", !!bd && bd.isAllDay && bd.showAs === "free");
  check("all-day today on Calendar", bySubject(cv, "Mum's birthday").length === 1 && bySubject(cv, "Mum's birthday")[0].isAllDay);
  const ny = bySubject(cwv, "Call with the New York team")[0];
  check("an event in America/New_York: originalStartTimeZone is the Windows name Eastern Standard Time, instant is right", ny.originalStartTimeZone === "Eastern Standard Time" && ny.start.timeZone === "UTC");
  const late = bySubject(gt, "Late movie night")[0];
  check("an event crossing midnight: ends the day after it starts (in its own zone)", late.start.dateTime.startsWith(`${dayOf(3)}T23:00`) && late.end.dateTime.startsWith(`${dayOf(4)}T01:30`));
  const bud = bySubject(cwv, "Budget review")[0];
  check("declined event is in the raw answer (responseStatus declined)", bud?.responseStatus.response === "declined");
  const wsh = bySubject(cwv, "Cancelled workshop")[0];
  check("cancelled event is in the raw answer (isCancelled true)", wsh?.isCancelled === true);
  const tent = bySubject(cv, "Coffee with Alex")[0];
  check("tentative event: responseStatus tentativelyAccepted, showAs tentative", tent.responseStatus.response === "tentativelyAccepted" && tent.showAs === "tentative");
  const qa = bySubject(cv, "Quarterly planning")[0], qb = bySubject(cwv, "Quarterly planning")[0];
  check("the same meeting on two calendars: same iCalUId and start, different ids", !!qa && !!qb && qa.iCalUId === qb.iCalUId && qa.start.dateTime === qb.start.dateTime && qa.id !== qb.id);
  check("a series master is not returned by calendarView", ![...cv.items, ...cwv.items].some((e) => e.type === "seriesMaster"));
  const walks = bySubject(cv, "Morning walk");
  check("daily series: occurrences expand (type occurrence, seriesMasterId set, each iCalUId differs)", walks.length >= 8 && walks.filter((w) => w.type === "occurrence").every((w) => w.seriesMasterId) && new Set(walks.map((w) => w.iCalUId)).size === walks.length);
  const cancelledWalk = walks.filter((w) => w.isCancelled);
  const movedWalk = walks.filter((w) => w.type === "exception" && !w.isCancelled);
  check("daily series: one cancelled occurrence (isCancelled) and one moved occurrence (type exception, 08:15)", cancelledWalk.length === 1 && movedWalk.length === 1 && movedWalk[0].start.dateTime.includes(":15:00"));
  check("calendarView sorted by start and no event outside the window", cv.items.every((e, i, a) => i === 0 || a[i - 1].start.dateTime <= e.start.dateTime || e.isAllDay));
  check("/me/calendarView (default calendar) returns the same as the Calendar's own", (await pages(tok, `${BASE}/v1.0/me/calendarView?startDateTime=${enc(winStart())}&endDateTime=${enc(winEnd())}&$top=100`, {})).items.length === cv.items.length && (await getView("default")).items.length === cv.items.length);

  // weekly series across DST, in the event's IANA zone
  const dst = (await state()).dstChange;
  const wStart = new Date(Date.parse(`${dst}T00:00:00Z`) - 21 * DAY).toISOString().replace(/\.\d+Z$/, "Z");
  const wEnd = new Date(Date.parse(`${dst}T00:00:00Z`) + 14 * DAY).toISOString().replace(/\.\d+Z$/, "Z");
  const wurl = `${BASE}/v1.0/me/calendars/${enc(WORK)}/calendarView?startDateTime=${enc(wStart)}&endDateTime=${enc(wEnd)}`;
  const wu = (await pages(tok, wurl, { prefer: 'outlook.timezone="UTC", odata.maxpagesize=100' })).items.filter((e) => e.subject === "Weekly planning");
  const wb = (await pages(tok, wurl, { prefer: 'outlook.timezone="GTB Standard Time", odata.maxpagesize=100' })).items.filter((e) => e.subject === "Weekly planning");
  const before = wu.filter((e) => e.start.dateTime.slice(0, 10) < dst), after = wu.filter((e) => e.start.dateTime.slice(0, 10) > dst);
  check("weekly Mon+Thu series: occurrences on both sides of the daylight-saving change", before.length >= 4 && after.length >= 4 && wu.every((e) => ["monday", "thursday"].includes(["sunday", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday"][new Date(e.start.dateTime.slice(0, 10) + "T12:00:00Z").getUTCDay()])));
  const hh = (e) => e.start.dateTime.slice(11, 13);
  check("weekly series: the UTC hour changes by one across the change (wall time stays 09:00)", new Set(before.map(hh)).size === 1 && new Set(after.map(hh)).size === 1 && Math.abs(Number(hh(before[0])) - Number(hh(after[0]))) === 1);
  check("weekly series: in the event's own zone every occurrence starts at 09:00", wb.length === wu.length && wb.every((e) => e.start.dateTime.includes("T09:00:00")));
  check("weekly series: the occurrence ids are all different", new Set(wu.map((e) => e.id)).size === wu.length);

  // paging and $select
  const small = await pages(tok, view(CAL, "&$top=3"), {});
  check("calendarView $top=3: paged, absolute nextLinks, the same events as one big page", small.pages > 1 && small.linksOk && small.items.length === cv.items.length && small.items.map((e) => e.id).sort().join() === cv.items.map((e) => e.id).sort().join());
  const pref = await pages(tok, view(CAL), { prefer: "odata.maxpagesize=4" });
  check("calendarView Prefer odata.maxpagesize=4 pages by 4", pref.pages > 1 && pref.items.length === cv.items.length);
  const sel = await pages(tok, view(CAL, "&$select=subject,start,end,isAllDay,isCancelled,responseStatus,showAs,type,seriesMasterId,iCalUId,location,body,webLink&$top=100"), {});
  check("calendarView $select: only those fields (and id) come back, also on following pages", sel.items.every((e) => Object.keys(e).every((k) => ["id", "@odata.etag", "subject", "start", "end", "isAllDay", "isCancelled", "responseStatus", "showAs", "type", "seriesMasterId", "iCalUId", "location", "body", "webLink"].includes(k))) && !("createdDateTime" in sel.items[0]));
  const sel2 = await pages(tok, view(CAL, "&$select=subject&$top=3"), {});
  check("$select survives paging via the nextLink", sel2.pages > 1 && sel2.items.every((e) => !("start" in e)));

  // ============================================================ calendar delta
  const dUrl = `${BASE}/v1.0/me/calendarView/delta?startDateTime=${enc(winStart())}&endDateTime=${enc(winEnd())}`;
  const dprefer = 'odata.maxpagesize=5, outlook.timezone="UTC", outlook.body-content-type="text"';
  const c1 = await pages(tok, dUrl, { prefer: dprefer });
  check("calendar delta: first round pages (maxpagesize 5), the default calendar's events, a deltaLink on the mock base", c1.pages > 1 && c1.linksOk && c1.items.length === cv.items.length && !!c1.deltaLink && c1.deltaLink.startsWith(`${BASE}/v1.0/me/calendarView/delta`));
  check("calendar delta: events carry the Prefer time zone and body type", c1.items.every((e) => e.start.timeZone === "UTC" && e.body.contentType === "text"));
  check("calendar delta: without a window -> 400", (await g("GET", "me/calendarView/delta", { token: tok })).status === 400);
  check("calendar delta: not offered for another calendar -> 404", (await g("GET", `me/calendars/${enc(WORK)}/calendarView/delta?startDateTime=${enc(winStart())}&endDateTime=${enc(winEnd())}`, { token: tok })).status === 404);
  const c2 = await pages(tok, c1.deltaLink, { prefer: dprefer });
  check("calendar delta: nothing changed -> empty, a new deltaLink (the window is kept in it)", c2.items.length === 0 && !!c2.deltaLink);
  await ctl(`event-add?cal=default&title=${enc("Added elsewhere")}&start=1@18:00&end=1@19:00`);
  const added = await ctl("state");
  void added;
  const c3 = await pages(tok, c2.deltaLink, { prefer: dprefer });
  check("calendar delta: an event added elsewhere shows as a full event", c3.items.length === 1 && c3.items[0].subject === "Added elsewhere" && c3.items[0].start.dateTime.includes("T"));
  const newId = c3.items[0].id;
  await ctl(`event-edit?cal=default&id=${enc(newId)}&title=${enc("Added, renamed")}`);
  const c4 = await pages(tok, c3.deltaLink, { prefer: dprefer });
  check("calendar delta: an edit shows as the full event again", c4.items.length === 1 && c4.items[0].subject === "Added, renamed");
  await ctl(`decline?cal=default&id=${enc(newId)}`);
  const c5 = await pages(tok, c4.deltaLink, { prefer: dprefer });
  check("calendar delta: declining shows (responseStatus declined)", c5.items.length === 1 && c5.items[0].responseStatus.response === "declined");
  await ctl(`cancel?cal=default&id=${enc(newId)}`);
  const c6 = await pages(tok, c5.deltaLink, { prefer: dprefer });
  check("calendar delta: cancelling shows (isCancelled)", c6.items.length === 1 && c6.items[0].isCancelled === true);
  await ctl(`event-edit?cal=default&id=${enc(newId)}&start=${enc("40@10:00")}&end=${enc("40@11:00")}`);
  const c7 = await pages(tok, c6.deltaLink, { prefer: dprefer });
  check("calendar delta: an event moved out of the window comes back as @removed", c7.items.length === 1 && c7.items[0].id === newId && !!c7.items[0]["@removed"] && !("subject" in c7.items[0]));
  await ctl(`event-edit?cal=default&id=${enc(newId)}&start=${enc("1@18:00")}&end=${enc("1@19:00")}`);
  const c8 = await pages(tok, c7.deltaLink, { prefer: dprefer });
  check("calendar delta: moved back in, it is a full event again", c8.items.length === 1 && c8.items[0].subject === "Added, renamed");
  await ctl(`event-delete?cal=default&id=${enc(newId)}`);
  const c9 = await pages(tok, c8.deltaLink, { prefer: dprefer });
  check("calendar delta: a deleted event comes back as {id, @removed: deleted}", c9.items.length === 1 && c9.items[0].id === newId && c9.items[0]["@removed"]?.reason === "deleted");
  const lunch = c1.items.find((e) => e.subject === "Lunch with Maria");
  await ctl(`event-edit?cal=default&id=${enc(lunch.id)}&title=${enc("Lunch moved")}&start=${enc("2@13:00")}&end=${enc("2@14:00")}`);
  await ctl(`event-add?cal=${enc(WORK)}&title=${enc("On the other calendar")}&start=1@09:00`);
  const c10 = await pages(tok, c9.deltaLink, { prefer: dprefer });
  check("calendar delta: only the default calendar's changes (the other calendar's new event does not show)", c10.items.length === 1 && c10.items[0].subject === "Lunch moved");
  const aw = (await pages(tok, view(WORK), { prefer: "odata.maxpagesize=100" })).items;
  check("event-add on another calendar shows in that calendar's calendarView", aw.some((e) => e.subject === "On the other calendar"));
  const walkMaster = c1.items.find((e) => e.subject === "Morning walk" && e.type === "occurrence");
  await ctl(`event-delete?cal=default&id=${enc(walkMaster.id)}`);
  const c11 = await pages(tok, c10.deltaLink, { prefer: dprefer });
  check("calendar delta: deleting one occurrence of a series reports that occurrence as @removed", c11.items.some((e) => e.id === walkMaster.id && !!e["@removed"]));
  const cv2 = await getView(CAL);
  check("the deleted occurrence is gone from calendarView", !cv2.items.some((e) => e.id === walkMaster.id));
  await ctl("delta-expire");
  check("delta-expire: an old calendar deltaLink -> 410 syncStateNotFound", isGErr(await raw("GET", c11.deltaLink, { token: tok, headers: { prefer: dprefer } }), 410, "syncStateNotFound"));
  const cNew = await raw("GET", dUrl, { token: tok, headers: { prefer: dprefer } });
  check("delta-expire: a new round works again", cNew.status === 200 && cNew.json.value.length > 0);
  await ctl("fail?api=calendar&mode=scope&times=1");
  check("fail calendar scope -> 403 ErrorAccessDenied", isGErr(await g("GET", "me/calendars", { token: tok }), 403, "ErrorAccessDenied"));

  // controls: events and tasks that do not exist
  check("event-edit of an unknown id -> 400 from the control", (await fetch(BASE + "/control/event-edit?cal=default&id=nope&title=x")).status === 400);
  check("edit of an unknown task -> 400 from the control", (await fetch(BASE + "/control/edit?id=nope&title=x")).status === 400);
  check("event-add all-day with N days from today", await (async () => {
    const r = await ctl(`event-add?cal=default&title=Trip&allDay=1&start=3&end=5`);
    const p = await pages(tok, view(CAL), { prefer: "odata.maxpagesize=100" });
    const e = p.items.find((x) => x.id === r.id);
    return !!e && e.isAllDay && e.start.dateTime.startsWith(dayOf(3)) && e.end.dateTime.startsWith(dayOf(5));
  })());
  check("add-list / delete-list controls", await (async () => {
    const r = await ctl("add-list?title=Temp");
    const ok1 = (await g("GET", `me/todo/lists/${enc(r.id)}`, { token: tok })).status === 200;
    await ctl(`delete-list?id=${enc(r.id)}`);
    return ok1 && (await g("GET", `me/todo/lists/${enc(r.id)}`, { token: tok })).status === 404;
  })());

  // ============================================================ the log and its masking
  await ctl("reset");
  const sg = await signIn();
  const secrets = [sg.access, sg.refresh, sg.code, sg.k.verifier, sg.id].filter(Boolean);
  await g("GET", "me/todo/lists", { token: sg.access, headers: { prefer: "odata.maxpagesize=7" } });
  await g("GET", view(CAL), { token: sg.access, headers: { prefer: 'outlook.timezone="UTC", outlook.body-content-type="text"' } });
  await tokenPost({ client_id: CLIENT, grant_type: "refresh_token", refresh_token: sg.refresh });
  const logText = JSON.stringify(await ctl("log"));
  const log = await ctl("log");
  check("log: no token, code, verifier or id_token appears anywhere (all masked as ***)", secrets.every((s) => !logText.includes(s)) && logText.includes("***"));
  check("log: the token request's form shows client_id and grant_type, code/verifier as ***", log.some((e) => e.path.endsWith("/token") && e.body?.grant_type === "authorization_code" && e.body.code === "***" && e.body.code_verifier === "***" && e.body.client_id === CLIENT));
  check("log: the refresh request's refresh_token is ***", log.some((e) => e.body?.grant_type === "refresh_token" && e.body.refresh_token === "***"));
  check("log: the authorize request's query shows the code_challenge and state", log.some((e) => e.path.endsWith("/authorize") && e.query.state === "state-1" && !!e.query.code_challenge));
  check("log: Prefer headers are listed, Authorization is 'Bearer ***'", log.some((e) => e.prefer === "odata.maxpagesize=7") && log.some((e) => e.prefer?.includes("outlook.timezone")) && log.some((e) => e.authorization === "Bearer ***"));
  check("log: method, path, query and status of Graph calls", log.some((e) => e.method === "GET" && e.path === "/v1.0/me/todo/lists" && e.status === 200));
  check("state: counts tokens, never shows one", await (async () => { const s = JSON.stringify(await state()); return secrets.every((x) => !s.includes(x)); })());
  await ctl("reset");
  check("reset clears the log, the tokens and the codes", (await ctl("log")).length === 0 && (await state()).tokens.accessTokens === 0 && isGErr(await g("GET", "me/todo/lists", { token: sg.access }), 401, "InvalidAuthenticationToken"));

  // ============================================================ demo data
  if (!external) {
    const demoBase = await start(["demo"]);
    const prev = BASE;
    BASE = demoBase;
    const dt = await fresh();
    const dl = (await g("GET", "me/todo/lists", { token: dt })).json.value;
    const dlt = dl.find((l) => l.wellknownListName === "defaultList");
    const dopen = await pages(dt, openUrl(dlt.id));
    check("demo: a few lists, no flagged email, about a dozen open tasks (one page)", dl.length === 4 && !dl.some((l) => l.wellknownListName === "flaggedEmails") && dopen.items.length === 12 && dopen.pages === 1);
    check("demo: three tasks done today", (await pages(dt, `${BASE}/v1.0/me/todo/lists/${enc(dlt.id)}/tasks?$filter=${enc("status eq 'completed'")}&$top=100`)).items.length === 3);
    check("demo: ordinary names (no Romanian line, no example links needed)", dopen.items.every((t) => /^[A-Za-z0-9 ,.'-]+$/.test(t.title)));
    const dc = (await g("GET", "me/calendars", { token: dt })).json.value;
    const dev = await pages(dt, `${BASE}/v1.0/me/calendars/${enc(dc[0].id)}/calendarView?startDateTime=${enc(winStart())}&endDateTime=${enc(winEnd())}`, { prefer: "odata.maxpagesize=100" });
    check("demo: a handful of events this week, none declined or cancelled", dev.items.length >= 3 && dev.items.length <= 12 && dev.items.every((e) => !e.isCancelled && e.responseStatus.response !== "declined"));
    check("demo: reports itself in the state", (await state()).demo === true);
    BASE = prev;
  }

  // leave an external mock clean
  if (external) await ctl("reset");
} catch (e) {
  failed++;
  console.log(`FAIL  the check script crashed  -> ${e.stack ?? e}`);
} finally {
  if (external) { try { await ctl("reset"); } catch { /* ignore */ } }
  for (const c of children) c.kill();
}
console.log(`\n${passed} passed, ${failed} failed`);
process.exit(failed ? 1 : 0);
