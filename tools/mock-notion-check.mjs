// Checks tools/mock-notion.mjs against the behaviour Tickpane's Notion source
// relies on. Starts the mock on a free port as a child process, exercises every
// endpoint and control, prints PASS or FAIL for each check and exits non-zero if
// any failed.   node tools/mock-notion-check.mjs
// (Not named *.test.* on purpose: vitest would pick that up.)
import { spawn } from "node:child_process";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const child = spawn(process.execPath, [path.join(here, "mock-notion.mjs"), "0"], { stdio: ["ignore", "pipe", "inherit"] });
let BASE = "";
const started = new Promise((resolve, reject) => {
  child.stdout.on("data", (d) => {
    const m = /on (http:\/\/127\.0\.0\.1:\d+)/.exec(String(d));
    if (m) resolve(m[1]);
  });
  child.on("exit", () => reject(new Error("mock exited early")));
  setTimeout(() => reject(new Error("mock did not start")), 10000);
});

const TOKEN = "test-notion-token";
async function api(method, p, body, { token = TOKEN, version = "2026-03-11", raw = false } = {}) {
  const headers = { "content-type": "application/json" };
  if (token !== null) headers.authorization = `Bearer ${token}`;
  if (version !== null) headers["notion-version"] = version;
  const r = await fetch(BASE + p, { method, headers, body: body === undefined ? undefined : raw ? body : JSON.stringify(body) });
  const text = await r.text();
  let json = null;
  try { json = JSON.parse(text); } catch { /* not json */ }
  return { status: r.status, json, headers: r.headers };
}
const ctl = async (p) => (await fetch(BASE + "/control/" + p)).json();

let failed = 0;
let passed = 0;
function check(name, ok, detail = "") {
  if (ok) {
    passed++;
    console.log(`PASS  ${name}`);
  } else {
    failed++;
    console.log(`FAIL  ${name}${detail ? "  -> " + detail : ""}`);
  }
}
const isErr = (r, status, code) => r.status === status && r.json?.object === "error" && r.json.code === code && r.json.status === status && typeof r.json.message === "string";
const day = (off) => {
  const d = new Date();
  d.setDate(d.getDate() + off);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const titleOf = (pg) => Object.values(pg.properties).find((p) => p.type === "title").title.map((t) => t.plain_text).join("");

async function queryAll(ds, body = {}) {
  const out = [];
  let cursor;
  let pages = 0;
  do {
    const r = await api("POST", `/v1/data_sources/${ds}/query`, { ...body, page_size: 100, ...(cursor ? { start_cursor: cursor } : {}) });
    if (r.status !== 200) throw new Error(`query failed ${r.status} ${JSON.stringify(r.json)}`);
    out.push(...r.json.results);
    pages++;
    cursor = r.json.has_more ? r.json.next_cursor : null;
  } while (cursor);
  return { results: out, pages };
}

try {
  BASE = await started;
  await ctl("ratelimit?on=0");

  // --- auth and version
  check("no token -> 401 unauthorized", isErr(await api("GET", "/v1/users/me", undefined, { token: null }), 401, "unauthorized"));
  check("wrong token -> 401 unauthorized", isErr(await api("GET", "/v1/users/me", undefined, { token: "nope" }), 401, "unauthorized"));
  check("no Notion-Version -> 400 missing_version", isErr(await api("GET", "/v1/users/me", undefined, { version: null }), 400, "missing_version"));
  check("other Notion-Version -> 400 invalid_request", isErr(await api("GET", "/v1/users/me", undefined, { version: "2022-06-28" }), 400, "invalid_request"));
  const me = await api("GET", "/v1/users/me");
  check("users/me is a bot user", me.status === 200 && me.json.object === "user" && me.json.type === "bot" && me.json.bot);
  check("unknown path -> 400 invalid_request_url", isErr(await api("GET", "/v1/nothing"), 400, "invalid_request_url"));
  check("wrong method -> 405", isErr(await api("DELETE", "/v1/users/me"), 405, "method_not_allowed"));
  check("bad JSON -> 400 invalid_json", isErr(await api("POST", "/v1/search", "{not json", { raw: true }), 400, "invalid_json"));

  // --- search, databases, data sources
  const s = await api("POST", "/v1/search", { filter: { property: "object", value: "data_source" }, page_size: 100 });
  const names = s.json.results.map((r) => r.title[0].plain_text).sort();
  check("search lists the four data sources", s.status === 200 && names.join() === "Board,Notes,Projects,Tasks" && s.json.has_more === false && s.json.next_cursor === null, names.join());
  check("search items are data_source objects with parent database", s.json.results.every((r) => r.object === "data_source" && r.parent.type === "database_id"));
  const q1 = await api("POST", "/v1/search", { query: "task", filter: { property: "object", value: "data_source" } });
  check("search query narrows by name", q1.json.results.length === 1 && q1.json.results[0].title[0].plain_text === "Tasks");
  check("search filter value database -> 400", isErr(await api("POST", "/v1/search", { filter: { property: "object", value: "database" } }), 400, "validation_error"));
  const sp = await api("POST", "/v1/search", { page_size: 3 });
  check("search pages with next_cursor", sp.json.results.length === 3 && sp.json.has_more && typeof sp.json.next_cursor === "string");
  const byName = Object.fromEntries(s.json.results.map((r) => [r.title[0].plain_text, r]));
  const tasks = byName.Tasks;
  const board = byName.Board;
  const projects = byName.Projects;
  const notes = byName.Notes;
  const props = tasks.properties;
  check("Tasks schema properties keyed by name with id and type", props.Name.type === "title" && props.Name.id === "title" && props.Due.type === "date" && props.Done.type === "checkbox" && props.Priority.type === "select" && props.Project.type === "select" && props.Tags.type === "multi_select" && props.Notes.type === "rich_text");
  check("property ids include percent-encoded characters", Object.values(props).some((p) => p.id.includes("%")), Object.values(props).map((p) => p.id).join());
  check("select options have id, name, color", props.Priority.select.options.map((o) => o.name).join() === "Urgent,High,Medium,Low" && props.Priority.select.options.every((o) => o.id && o.color));
  const status = board.properties.Status.status;
  check("status has options and groups with option_ids", status.groups.map((g) => g.name).join() === "To-do,In progress,Complete" && status.groups[2].option_ids.length === 2 && status.options.length === 4);
  check("relation property points at Projects", board.properties.Project.relation.data_source_id === projects.id);
  check("Notes data source has no date property", !Object.values(notes.properties).some((p) => p.type === "date"));
  const dbId = tasks.parent.database_id;
  const dbr = await api("GET", `/v1/databases/${dbId}`);
  check("GET database lists exactly one data source", dbr.status === 200 && dbr.json.object === "database" && dbr.json.data_sources.length === 1 && dbr.json.data_sources[0].id === tasks.id && dbr.json.data_sources[0].name === "Tasks");
  check("GET database with undashed id works", (await api("GET", `/v1/databases/${dbId.replaceAll("-", "")}`)).status === 200);
  check("GET database with bad id -> 400", isErr(await api("GET", "/v1/databases/xyz"), 400, "validation_error"));
  check("GET database unknown -> 404", isErr(await api("GET", "/v1/databases/11111111-1111-4111-8111-111111111111"), 404, "object_not_found"));
  const dsr = await api("GET", `/v1/data_sources/${tasks.id}`);
  check("GET data source returns the schema", dsr.status === 200 && dsr.json.object === "data_source" && dsr.json.properties.Due.id === props.Due.id);
  check("GET data source unknown -> 404", isErr(await api("GET", "/v1/data_sources/11111111-1111-4111-8111-111111111111"), 404, "object_not_found"));
  check("a database id is not a data source id", isErr(await api("GET", `/v1/data_sources/${dbId}`), 404, "object_not_found"));

  // --- ids are stable across a reset (a restart derives the same ones)
  await ctl("reset");
  await ctl("ratelimit?on=0");
  const s2 = await api("POST", "/v1/search", { filter: { property: "object", value: "data_source" } });
  check("ids are the same after a reset", s2.json.results.map((r) => r.id).join() === s.json.results.map((r) => r.id).join());

  // --- query: paging
  const doneId = props.Done.id;
  const openFilter = { property: doneId, checkbox: { equals: false } };
  const p1 = await api("POST", `/v1/data_sources/${tasks.id}/query`, { filter: openFilter, page_size: 100 });
  check("query page 1: 100 results, has_more, next_cursor", p1.status === 200 && p1.json.object === "list" && p1.json.results.length === 100 && p1.json.has_more === true && !!p1.json.next_cursor);
  const all = await queryAll(tasks.id, { filter: openFilter, sorts: [{ timestamp: "created_time", direction: "ascending" }] });
  check("130+ open tasks over 2 pages", all.results.length >= 130 && all.pages === 2, `${all.results.length} in ${all.pages}`);
  check("no duplicate pages across pages", new Set(all.results.map((r) => r.id)).size === all.results.length);
  check("trashed page left out of queries", !all.results.some((r) => titleOf(r) === "Old trashed task"));
  check("page_size 101 -> 400", isErr(await api("POST", `/v1/data_sources/${tasks.id}/query`, { page_size: 101 }), 400, "validation_error"));
  check("bad start_cursor -> 400", isErr(await api("POST", `/v1/data_sources/${tasks.id}/query`, { start_cursor: "garbage" }), 400, "validation_error"));
  check("page ids are dashed UUIDs", all.results.every((r) => /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(r.id)));
  const times = all.results.map((r) => Date.parse(r.created_time));
  check("created_time ascending and rounded to the minute", times.every((t, i) => i === 0 || t >= times[i - 1]) && all.results.every((r) => r.created_time.endsWith(":00.000Z") && r.last_edited_time.endsWith(":00.000Z")));

  // --- page shape and date kinds
  const byTitle = (t) => all.results.find((r) => titleOf(r) === t);
  const cp = byTitle("Renew passport");
  check("page object shape", cp.object === "page" && cp.parent.type === "data_source_id" && cp.parent.data_source_id === tasks.id && cp.in_trash === false && cp.archived === false && cp.url.includes("notion.so"));
  check("property values carry id and type", cp.properties.Due.id === props.Due.id && cp.properties.Due.type === "date" && cp.properties.Priority.select.name === "Urgent" && cp.properties.Done.checkbox === false);
  check("whole-day date, overdue", cp.properties.Due.date.start === day(-2) && cp.properties.Due.date.end === null && cp.properties.Due.date.time_zone === null);
  const sc = byTitle("Stand-up call").properties.Due.date;
  check("time with the PC's offset, millis", /^\d{4}-\d{2}-\d{2}T09:30:00\.000[+-]\d{2}:\d{2}$/.test(sc.start) && sc.start.startsWith(day(0)), sc.start);
  const d = new Date();
  d.setHours(9, 30, 0, 0);
  const off = -d.getTimezoneOffset();
  const want = `${off < 0 ? "-" : "+"}${String(Math.floor(Math.abs(off) / 60)).padStart(2, "0")}:${String(Math.abs(off) % 60).padStart(2, "0")}`;
  check("the offset is this PC's own", sc.start.endsWith(want), `${sc.start} vs ${want}`);
  const mad = byTitle("Meeting in Madrid").properties.Due.date;
  check("time_zone date: wall time without offset", mad.time_zone === "Europe/Madrid" && /T10:00:00\.000$/.test(mad.start), JSON.stringify(mad));
  const conf = byTitle("Conference (three days)").properties.Due.date;
  check("date range with an end", conf.start === day(1) && conf.end === day(3));
  check("a page without a date", byTitle("Learn the cello").properties.Due.date === null);
  const maria = all.results.find((r) => titleOf(r).startsWith("Reply to Maria"));
  const rich = maria.properties.Name.title;
  check("rich text: plain_text, annotations, href", rich.length === 4 && rich[1].annotations.bold === true && rich[3].href === "https://example.com/contract" && rich[3].text.link.url === rich[3].href && rich[0].plain_text === "Reply to " && rich[0].annotations.color === "default");
  check("rich_text property", plain(maria.properties.Notes.rich_text) === "Needs the signed copy");
  check("multi_select value", maria.properties.Tags.multi_select[0].name === "computer");
  check("empty title page", titleOf(byTitle("")) === "");
  function plain(a) { return a.map((x) => x.plain_text).join(""); }

  // --- filters
  const q = async (filter, extra = {}) => (await queryAll(tasks.id, { filter, ...extra })).results;
  const today = day(0);
  const overdue = await q({ and: [openFilter, { property: "Due", date: { before: today } }] });
  check("date before today = overdue", overdue.length === 2 && overdue.every((r) => r.properties.Due.date.start < today), overdue.map(titleOf).join());
  const onAfter = await q({ and: [openFilter, { property: props.Due.id, date: { on_or_after: today } }] });
  check("date on_or_after today (by property id)", onAfter.length > 5 && onAfter.every((r) => r.properties.Due.date.start.slice(0, 10) >= today));
  const eq = await q({ and: [openFilter, { property: "Due", date: { equals: today } }] });
  check("date equals today includes whole day and timed", eq.some((r) => titleOf(r) === "Water the plants") && eq.some((r) => titleOf(r) === "Stand-up call"));
  const empty = await q({ and: [openFilter, { property: "Due", date: { is_empty: true } }] });
  check("date is_empty", empty.length > 10 && empty.every((r) => r.properties.Due.date === null));
  const notEmpty = await q({ and: [openFilter, { property: "Due", date: { is_not_empty: true } }] });
  check("date is_not_empty", notEmpty.length + empty.length === all.results.length);
  const instant = await q({ and: [openFilter, { property: "Due", date: { on_or_after: `${today}T00:00:00.000Z` } }] });
  check("date filter with a time compares instants", instant.length > 0 && instant.length <= onAfter.length + 3);
  const cbTrue = await q({ property: "Done", checkbox: { equals: true } });
  check("checkbox equals true: 9 done pages (trashed excluded)", cbTrue.length === 9, String(cbTrue.length));
  const sel = await q({ property: "Priority", select: { equals: "Urgent" } });
  check("select equals", sel.length === 2 && sel.every((r) => r.properties.Priority.select.name === "Urgent"));
  check("select does_not_equal", (await q({ property: "Priority", select: { does_not_equal: "Urgent" } })).length === 140 + 9 - 2);
  check("select is_empty", (await q({ property: "Priority", select: { is_empty: true } })).length > 20);
  const phone = await q({ property: "Tags", multi_select: { contains: "phone" } });
  check("multi_select contains", phone.length > 5 && phone.every((r) => r.properties.Tags.multi_select.some((t) => t.name === "phone")));
  check("title contains (case-insensitive)", (await q({ property: "Name", title: { contains: "BACKLOG" } })).length > 100);
  check("title equals", (await q({ property: "title", title: { equals: "Water the plants" } })).length === 1);
  const orr = await q({ or: [{ property: "Priority", select: { equals: "Urgent" } }, { property: "Priority", select: { equals: "Low" } }] });
  check("or compound", orr.every((r) => ["Urgent", "Low"].includes(r.properties.Priority.select.name)) && orr.length > 2);
  check("nested and/or", (await q({ and: [{ or: [{ property: "Priority", select: { equals: "Urgent" } }] }, { property: "Project", select: { equals: "Home" } }] })).length === 2);
  const sorted = await q(openFilter, { sorts: [{ property: "Due", direction: "ascending" }, { timestamp: "created_time", direction: "descending" }] });
  const dues = sorted.map((r) => r.properties.Due.date?.start ?? null);
  check("sorts by date ascending, empty last", dues[0] === day(-2) && dues.at(-1) === null && dues.indexOf(null) === dues.filter((x) => x !== null).length);
  const rev = await q(openFilter, { sorts: [{ property: "Name", direction: "descending" }] });
  check("sorts by title descending", titleOf(rev[0]) >= titleOf(rev[1]).toLowerCase() || titleOf(rev[0]).toLowerCase() >= titleOf(rev[1]).toLowerCase());
  const stat = (n) => board.properties.Status.status.options.find((o) => o.name === n);
  const bAll = (await queryAll(board.id)).results;
  check("Board has about 10 pages", bAll.length === 10, String(bAll.length));
  const notDone = await queryAll(board.id, { filter: { and: ["Done", "Archived"].map((n) => ({ property: "Status", status: { does_not_equal: n } })) } });
  check("status does_not_equal each done option (and)", notDone.results.length === 7 && notDone.results.every((r) => !["Done", "Archived"].includes(r.properties.Status.status.name)));
  const doneS = await queryAll(board.id, { filter: { or: ["Done", "Archived"].map((n) => ({ property: "Status", status: { equals: n } })) } });
  check("status equals (or)", doneS.results.length === 3);
  check("status value has id, name, color", bAll[0].properties.Status.status.id === stat(bAll[0].properties.Status.status.name).id);
  const pr = (await queryAll(projects.id)).results;
  check("Projects has 3 pages", pr.length === 3);
  const rel = bAll.find((r) => r.properties.Project.relation.length);
  check("relation value is a list of ids", pr.some((p) => p.id === rel.properties.Project.relation[0].id) && rel.properties.Project.has_more === false);
  check("relation contains filter", (await queryAll(board.id, { filter: { property: "Project", relation: { contains: pr[0].id } } })).results.length === 4);
  const tzb = bAll.find((r) => titleOf(r) === "Collect the receipts");
  check("Board date with time zone", tzb.properties.When.date.time_zone === "Europe/Madrid" && /T10:00:00\.000$/.test(tzb.properties.When.date.start));
  check("filter unknown property -> 400 validation_error", isErr(await api("POST", `/v1/data_sources/${tasks.id}/query`, { filter: { property: "Nope", checkbox: { equals: true } } }), 400, "validation_error"));
  check("filter wrong type for property -> 400", isErr(await api("POST", `/v1/data_sources/${tasks.id}/query`, { filter: { property: "Done", select: { equals: "x" } } }), 400, "validation_error"));
  check("sort unknown property -> 400", isErr(await api("POST", `/v1/data_sources/${tasks.id}/query`, { sorts: [{ property: "Nope", direction: "ascending" }] }), 400, "validation_error"));
  check("filter on empty data still validates", isErr(await api("POST", `/v1/data_sources/${notes.id}/query`, { filter: { property: "Due", date: { is_empty: true } } }), 400, "validation_error"));

  // --- pages: read, write by id and by name, errors, timestamps
  const water = byTitle("Water the plants");
  const g = await api("GET", `/v1/pages/${water.id}`);
  check("GET page", g.status === 200 && g.json.id === water.id && g.json.properties.Name.title[0].plain_text === "Water the plants");
  check("GET page unknown -> 404 object_not_found", isErr(await api("GET", "/v1/pages/11111111-1111-4111-8111-111111111111"), 404, "object_not_found"));
  const before = Date.parse(g.json.last_edited_time);
  await ctl("clock?offset_ms=180000");
  const pt = await api("PATCH", `/v1/pages/${water.id}`, { properties: { [props.Done.id]: { checkbox: true } } });
  check("PATCH by property id", pt.status === 200 && pt.json.properties.Done.checkbox === true);
  check("PATCH bumps last_edited_time", Date.parse(pt.json.last_edited_time) > before, `${g.json.last_edited_time} -> ${pt.json.last_edited_time}`);
  const since = new Date(Date.now() + 180000 - 120000).toISOString();
  const inc = await queryAll(tasks.id, { filter: { timestamp: "last_edited_time", last_edited_time: { on_or_after: since } } });
  check("incremental on_or_after finds the edit (done or not)", inc.results.length >= 1 && inc.results.some((r) => r.id === water.id));
  check("incremental query leaves untouched pages out", inc.results.length < 20, String(inc.results.length));
  const lateSince = new Date(Date.now() + 180000 + 3600000).toISOString();
  check("last_edited_time before filter", (await queryAll(tasks.id, { filter: { timestamp: "last_edited_time", last_edited_time: { before: lateSince } } })).results.length >= 140);
  check("created_time on_or_after filter", (await queryAll(tasks.id, { filter: { timestamp: "created_time", created_time: { on_or_after: lateSince } } })).results.length === 0);
  await ctl("clock?offset_ms=0");
  const pn = await api("PATCH", `/v1/pages/${water.id}`, { properties: { Done: { checkbox: false }, Name: { title: [{ text: { content: "Water the plants today" } }] }, Priority: { select: { name: "High" } }, Tags: { multi_select: [{ name: "quick" }, { name: "garden" }] } } });
  check("PATCH by property name, title text, select by name, multi_select", pn.status === 200 && titleOf(pn.json) === "Water the plants today" && pn.json.properties.Priority.select.name === "High" && pn.json.properties.Tags.multi_select.length === 2);
  const newTag = (await api("GET", `/v1/data_sources/${tasks.id}`)).json.properties.Tags.multi_select.options.find((o) => o.name === "garden");
  check("an unknown tag name creates the option (as Notion does)", !!newTag?.id);
  const pid = await api("PATCH", `/v1/pages/${water.id}`, { properties: { [props.Priority.id]: { select: { id: props.Priority.select.options[3].id } } } });
  check("select by option id", pid.json.properties.Priority.select.name === "Low");
  check("select with unknown option id -> 400", isErr(await api("PATCH", `/v1/pages/${water.id}`, { properties: { Priority: { select: { id: "zzzz" } } } }), 400, "validation_error"));
  check("select cleared with null", (await api("PATCH", `/v1/pages/${water.id}`, { properties: { Priority: { select: null } } })).json.properties.Priority.select === null);
  check("PATCH unknown property id -> 400 validation_error", isErr(await api("PATCH", `/v1/pages/${water.id}`, { properties: { "%3Anope": { checkbox: true } } }), 400, "validation_error"));
  check("PATCH unknown property name -> 400", isErr(await api("PATCH", `/v1/pages/${water.id}`, { properties: { Nope: { checkbox: true } } }), 400, "validation_error"));
  check("PATCH wrong value type -> 400", isErr(await api("PATCH", `/v1/pages/${water.id}`, { properties: { Done: { select: { name: "x" } } } }), 400, "validation_error"));
  check("PATCH non-boolean checkbox -> 400", isErr(await api("PATCH", `/v1/pages/${water.id}`, { properties: { Done: { checkbox: "yes" } } }), 400, "validation_error"));
  check("a refused PATCH changes nothing", (await api("GET", `/v1/pages/${water.id}`)).json.properties.Done.checkbox === false);
  const dd = await api("PATCH", `/v1/pages/${water.id}`, { properties: { Due: { date: { start: "2026-12-01T09:30:00", time_zone: null } } } });
  check("date-time without offset is stored as UTC with millis", dd.json.properties.Due.date.start === "2026-12-01T09:30:00.000+00:00", JSON.stringify(dd.json.properties?.Due));
  const dz = await api("PATCH", `/v1/pages/${water.id}`, { properties: { Due: { date: { start: "2026-12-01T09:30:00+02:00", time_zone: "Europe/Madrid" } } } });
  check("date-time with offset and time_zone becomes a Madrid wall time", dz.json.properties.Due.date.start === "2026-12-01T08:30:00.000" && dz.json.properties.Due.date.time_zone === "Europe/Madrid", JSON.stringify(dz.json.properties?.Due));
  const dw = await api("PATCH", `/v1/pages/${water.id}`, { properties: { Due: { date: { start: "2026-12-02", end: "2026-12-04" } } } });
  check("date range written", dw.json.properties.Due.date.end === "2026-12-04");
  check("bad date -> 400", isErr(await api("PATCH", `/v1/pages/${water.id}`, { properties: { Due: { date: { start: "tomorrow" } } } }), 400, "validation_error"));
  check("mixed date / date-time range -> 400", isErr(await api("PATCH", `/v1/pages/${water.id}`, { properties: { Due: { date: { start: "2026-12-02", end: "2026-12-04T10:00:00Z" } } } }), 400, "validation_error"));
  check("bad time_zone -> 400", isErr(await api("PATCH", `/v1/pages/${water.id}`, { properties: { Due: { date: { start: "2026-12-02T10:00:00", time_zone: "Mars/Base" } } } }), 400, "validation_error"));
  check("date cleared with null", (await api("PATCH", `/v1/pages/${water.id}`, { properties: { Due: { date: null } } })).json.properties.Due.date === null);
  const bst = await api("PATCH", `/v1/pages/${bAll[0].id}`, { properties: { "sT%60k": { status: { id: stat("Done").id } } } });
  check("status set by option id (property id with %60)", bst.status === 200 && bst.json.properties.Status.status.name === "Done", JSON.stringify(bst.json).slice(0, 200));
  check("status with an unknown name -> 400", isErr(await api("PATCH", `/v1/pages/${bAll[0].id}`, { properties: { Status: { status: { name: "Nope" } } } }), 400, "validation_error"));
  const brel = await api("PATCH", `/v1/pages/${bAll[0].id}`, { properties: { Project: { relation: [{ id: pr[2].id }] } } });
  check("relation set", brel.json.properties.Project.relation[0].id === pr[2].id);
  check("relation to a page of another data source -> 400", isErr(await api("PATCH", `/v1/pages/${bAll[0].id}`, { properties: { Project: { relation: [{ id: water.id }] } } }), 400, "validation_error"));

  // --- create
  const cr = await api("POST", "/v1/pages", {
    parent: { type: "data_source_id", data_source_id: tasks.id },
    properties: { Name: { title: [{ text: { content: "Created by the check" } }] }, [props.Done.id]: { checkbox: false }, Due: { date: { start: day(1) } }, Project: { select: { name: "Work" } } },
  });
  check("POST page creates and returns the page", cr.status === 200 && cr.json.object === "page" && titleOf(cr.json) === "Created by the check" && cr.json.properties.Due.date.start === day(1) && cr.json.parent.data_source_id === tasks.id);
  const crT = await api("POST", "/v1/pages", { parent: { type: "data_source_id", data_source_id: board.id }, properties: { Task: { title: [{ text: { content: "New board task" } }] } } });
  check("POST page in a status data source gets the first to-do status", crT.json.properties.Status.status.name === "Not started");
  check("POST page unknown property -> 400", isErr(await api("POST", "/v1/pages", { parent: { type: "data_source_id", data_source_id: tasks.id }, properties: { Nope: { checkbox: true } } }), 400, "validation_error"));
  check("POST page without a parent -> 400", isErr(await api("POST", "/v1/pages", { properties: {} }), 400, "validation_error"));
  check("POST page unknown data source -> 404", isErr(await api("POST", "/v1/pages", { parent: { type: "data_source_id", data_source_id: "11111111-1111-4111-8111-111111111111" } }), 404, "object_not_found"));
  check("created page appears in queries", (await queryAll(tasks.id, { filter: { property: "Name", title: { equals: "Created by the check" } } })).results.length === 1);

  // --- trash
  const tr = await api("PATCH", `/v1/pages/${cr.json.id}`, { in_trash: true });
  check("PATCH in_trash true", tr.status === 200 && tr.json.in_trash === true && tr.json.archived === true);
  check("trashed page leaves queries", (await queryAll(tasks.id, { filter: { property: "Name", title: { equals: "Created by the check" } } })).results.length === 0);
  check("editing a trashed page -> 400", isErr(await api("PATCH", `/v1/pages/${cr.json.id}`, { properties: { Done: { checkbox: true } } }), 400, "validation_error"));
  check("a trashed page can still be read", (await api("GET", `/v1/pages/${cr.json.id}`)).json.in_trash === true);
  check("restore with in_trash false", (await api("PATCH", `/v1/pages/${cr.json.id}`, { in_trash: false })).json.in_trash === false);

  // --- blocks
  const bl = await api("GET", `/v1/blocks/${maria.id}/children?page_size=100`);
  const types = bl.json.results.map((b) => b.type);
  check("blocks: list shape", bl.status === 200 && bl.json.object === "list" && bl.json.type === "block" && bl.json.has_more === false && bl.json.results[0].object === "block" && bl.json.results[0].parent.page_id === maria.id);
  check("blocks: headings, paragraphs, lists, to_do, quote, image, divider", ["heading_2", "paragraph", "bulleted_list_item", "numbered_list_item", "to_do", "quote", "image", "divider"].every((t) => types.includes(t)), types.join());
  check("blocks: rich text with href", bl.json.results[1].paragraph.rich_text.some((r) => r.href === "https://example.com/brief"));
  check("blocks: to_do checked flag", bl.json.results.filter((b) => b.type === "to_do").map((b) => b.to_do.checked).join() === "false,true");
  const bp = await api("GET", `/v1/blocks/${maria.id}/children?page_size=4`);
  check("blocks: paging", bp.json.results.length === 4 && bp.json.has_more && (await api("GET", `/v1/blocks/${maria.id}/children?page_size=4&start_cursor=${bp.json.next_cursor}`)).json.results.length === 4);
  check("blocks of a page with none", (await api("GET", `/v1/blocks/${water.id}/children`)).json.results.length === 0);
  check("blocks unknown page -> 404", isErr(await api("GET", "/v1/blocks/11111111-1111-4111-8111-111111111111/children"), 404, "object_not_found"));

  // --- controls: edit, add, trash, state, log
  const e1 = await ctl(`edit?id=${byTitle("Renew passport").id}&title=Renewed&done=1&due=%2B2&project=Work`);
  check("control edit: title, done, due, project", titleOf(e1) === "Renewed" && e1.properties.Done.checkbox === true && e1.properties.Due.date.start === day(2) && e1.properties.Project.select.name === "Work", JSON.stringify(e1).slice(0, 200));
  check("control edit due=none clears", (await ctl(`edit?id=${e1.id}&due=none`)).properties.Due.date === null);
  const e2 = await ctl(`edit?id=${bAll[1].id}&done=1&project=${encodeURIComponent("Taxes")}`);
  check("control edit on a status data source sets the Done status, relation by title", e2.properties.Status.status.name === "Done" && e2.properties.Project.relation[0].id === pr.find((p) => titleOf(p) === "Taxes").id);
  const a1 = await ctl("add?title=Added%20elsewhere&due=%2B1");
  check("control add", titleOf(a1) === "Added elsewhere" && a1.properties.Due.date.start === day(1));
  const a2 = await ctl("add?db=Board&title=Board%20thing");
  check("control add to another data source by name", a2.parent.data_source_id === board.id && a2.properties.Status.status.name === "Not started");
  const t1 = await ctl(`trash?id=${a1.id}`);
  check("control trash", t1.in_trash === true && (await api("GET", `/v1/pages/${a1.id}`)).json.in_trash === true);
  const st = await ctl("state");
  check("control state lists data sources and pages", st.dbs.length === 4 && st.dbs[0].pages.length > 140 && st.today === day(0));
  const log = await ctl("log");
  check("control log records method, path, body, status", log.length > 50 && log.some((l) => l.method === "PATCH" && l.body?.properties && l.status === 200) && log.some((l) => l.status === 400));

  // --- failures
  const probe = () => api("GET", "/v1/users/me");
  await ctl("fail?mode=http&times=2");
  const f1 = await probe();
  const f2 = await probe();
  const f3 = await probe();
  check("fail http: 503 service_unavailable twice, then fine", isErr(f1, 503, "service_unavailable") && isErr(f2, 503, "service_unavailable") && f3.status === 200);
  await ctl("fail?mode=unauthorized&times=1");
  check("fail unauthorized: 401 once", isErr(await probe(), 401, "unauthorized") && (await probe()).status === 200);
  await ctl("fail?mode=notfound&times=1");
  check("fail notfound: 404 object_not_found once", isErr(await probe(), 404, "object_not_found") && (await probe()).status === 200);
  await ctl("fail?mode=validation&times=1");
  check("fail validation: 400 validation_error once", isErr(await probe(), 400, "validation_error") && (await probe()).status === 200);
  await ctl("fail?mode=ratelimit&times=1");
  const fr = await probe();
  check("fail ratelimit: 429 with Retry-After 1", isErr(fr, 429, "rate_limited") && fr.headers.get("retry-after") === "1" && (await probe()).status === 200);
  await ctl("fail?mode=drop&times=1");
  let dropped = false;
  try { await probe(); } catch { dropped = true; }
  check("fail drop: the connection drops once", dropped && (await probe()).status === 200);
  check("fail with a bad mode -> 400", (await fetch(`${BASE}/control/fail?mode=nope`)).status === 400);
  await ctl("slow?ms=300");
  const t0 = Date.now();
  await probe();
  const took = Date.now() - t0;
  await ctl("slow?ms=0");
  check("slow delays answers", took >= 280, `${took} ms`);

  // --- the token bucket
  await ctl("ratelimit?on=1");
  const burst = await Promise.all(Array.from({ length: 14 }, () => probe()));
  const limited = burst.filter((r) => r.status === 429);
  check("token bucket: a burst of 14 gets some 429", limited.length >= 5 && limited.length <= 9, `${limited.length} of 14`);
  check("429 carries Retry-After: 1 and the rate_limited error", limited.every((r) => r.headers.get("retry-after") === "1" && r.json.code === "rate_limited"));
  await sleep(1300);
  const gap = [];
  for (let i = 0; i < 4; i++) {
    gap.push((await probe()).status);
    await sleep(360);
  }
  check("requests spaced ~340 ms pass", gap.every((x) => x === 200), gap.join());
  await ctl("ratelimit?on=0");
  check("ratelimit?on=0 switches it off", (await Promise.all(Array.from({ length: 14 }, () => probe()))).every((r) => r.status === 200));

  // --- unshare
  await ctl("unshare?db=Board");
  check("unshare: query 404 object_not_found", isErr(await api("POST", `/v1/data_sources/${board.id}/query`, {}), 404, "object_not_found"));
  check("unshare: data source and database 404", isErr(await api("GET", `/v1/data_sources/${board.id}`), 404, "object_not_found") && isErr(await api("GET", `/v1/databases/${board.parent.database_id}`), 404, "object_not_found"));
  check("unshare: pages 404 and create 404", isErr(await api("GET", `/v1/pages/${bAll[2].id}`), 404, "object_not_found") && isErr(await api("POST", "/v1/pages", { parent: { type: "data_source_id", data_source_id: board.id }, properties: {} }), 404, "object_not_found"));
  const s3 = await api("POST", "/v1/search", { filter: { property: "object", value: "data_source" } });
  check("unshare: search leaves it out", s3.json.results.length === 3 && !s3.json.results.some((r) => r.id === board.id));
  await ctl("share?db=Board");
  check("share restores it", (await api("POST", `/v1/data_sources/${board.id}/query`, {})).status === 200);

  // --- schema
  await ctl(`schema?db=Tasks&op=rename&prop=${encodeURIComponent("Priority")}&to=Urgency`);
  const ds2 = (await api("GET", `/v1/data_sources/${tasks.id}`)).json;
  check("schema rename: new name, same id", ds2.properties.Urgency?.id === props.Priority.id && !ds2.properties.Priority);
  check("rename: old name refused in a filter, id still works", isErr(await api("POST", `/v1/data_sources/${tasks.id}/query`, { filter: { property: "Priority", select: { equals: "Low" } } }), 400, "validation_error") && (await api("POST", `/v1/data_sources/${tasks.id}/query`, { filter: { property: props.Priority.id, select: { equals: "Low" } } })).status === 200);
  check("rename: page write by id still works", (await api("PATCH", `/v1/pages/${water.id}`, { properties: { [props.Priority.id]: { select: { name: "Low" } } } })).status === 200);
  await ctl(`schema?db=Tasks&op=retype&prop=${encodeURIComponent(props.Project.id)}&to=rich_text`);
  const ds3 = (await api("GET", `/v1/data_sources/${tasks.id}`)).json;
  check("schema retype: type changes, id stays", ds3.properties.Project.type === "rich_text" && ds3.properties.Project.id === props.Project.id);
  check("retype: a select filter on it is refused", isErr(await api("POST", `/v1/data_sources/${tasks.id}/query`, { filter: { property: props.Project.id, select: { equals: "Home" } } }), 400, "validation_error"));
  check("retype: writing the old type is refused", isErr(await api("PATCH", `/v1/pages/${water.id}`, { properties: { [props.Project.id]: { select: { name: "Home" } } } }), 400, "validation_error"));
  await ctl(`schema?db=Tasks&op=delete&prop=${encodeURIComponent(props.Tags.id)}`);
  const ds4 = (await api("GET", `/v1/data_sources/${tasks.id}`)).json;
  check("schema delete: property gone from schema and pages", !ds4.properties.Tags && !(await api("GET", `/v1/pages/${water.id}`)).json.properties.Tags);
  check("delete: filter and write by its id -> 400", isErr(await api("POST", `/v1/data_sources/${tasks.id}/query`, { filter: { property: props.Tags.id, multi_select: { contains: "phone" } } }), 400, "validation_error") && isErr(await api("PATCH", `/v1/pages/${water.id}`, { properties: { [props.Tags.id]: { multi_select: [] } } }), 400, "validation_error"));
  check("title cannot be deleted", (await fetch(`${BASE}/control/schema?db=Tasks&op=delete&prop=title`)).status === 400);

  // --- reset
  await ctl("reset");
  const st2 = await ctl("state");
  check("reset restores the starting data", st2.dbs[0].properties.some((p) => p.name === "Priority") && st2.dbs[0].pages.length === 150);
  check("reset clears the log and the clock", (await ctl("log")).length === 0 && st2.clock_offset_ms === 0);

  // --- offline, lost answers, created_by and the queries find_added uses (milestone 12)
  {
  await ctl("reset");
  await ctl("ratelimit?on=0");
  const botId = (await api("GET", "/v1/users/me")).json.id;
  const mk = (title, extra = {}) => ({ parent: { type: "data_source_id", data_source_id: tasks.id }, properties: { Name: { title: [{ text: { content: title } }] }, ...extra } });
  const found = async (title, sinceIso) =>
    (await api("POST", `/v1/data_sources/${tasks.id}/query`, {
      filter: { and: [{ property: "Name", title: { equals: title } }, { timestamp: "created_time", created_time: { on_or_after: sinceIso } }] },
      sorts: [{ timestamp: "created_time", direction: "descending" }],
    }));

  check("state shows offline false", (await ctl("state")).offline === false);
  await ctl("offline?on=1");
  check("state shows offline true", (await ctl("state")).offline === true);
  let offDropped = false;
  try { await api("GET", "/v1/users/me"); } catch { offDropped = true; }
  check("offline: an API request gets no answer", offDropped);
  let droppedAdd = false;
  try { await api("POST", "/v1/pages", mk("Offline add")); } catch { droppedAdd = true; }
  check("offline: a write gets no answer", droppedAdd);
  check("offline: controls keep working", (await ctl("state")).dbs.length === 4);
  await ctl("offline?on=0");
  check("offline off: requests answer again", (await api("GET", "/v1/users/me")).status === 200);
  check("offline: the offDropped add made no page", (await found("Offline add", "2000-01-01T00:00:00.000Z")).json.results.length === 0);
  check("offline: requests are logged as offline", (await ctl("log")).some((e) => e.status === "offline" && e.method === "POST" && e.path === "/v1/pages"));
  await ctl("offline?on=1");
  await ctl("reset");
  check("reset ends offline", (await ctl("state")).offline === false);
  await ctl("ratelimit?on=0");

  const since = new Date(Date.now() - 120000).toISOString();
  const apiPage = await api("POST", "/v1/pages", mk("Made by the API"));
  check("API page: created_by is the bot of users/me", apiPage.status === 200 && apiPage.json.created_by.object === "user" && apiPage.json.created_by.id === botId, JSON.stringify(apiPage.json.created_by));
  check("API page: created_time rounded down to the minute", apiPage.json.created_time.endsWith(":00.000Z") && Date.parse(apiPage.json.created_time) <= Date.now());
  const seedPage = (await queryAll(tasks.id)).results[0];
  check("seed pages keep their creator, not the bot", seedPage.created_by.id !== botId);
  const viaControl = await (await fetch(BASE + "/control/add?db=Tasks&title=" + encodeURIComponent("Made elsewhere"))).json();
  check("control/add pages are not by the bot", viaControl.created_by.id !== botId);

  const f1 = await found("Made by the API", since);
  check("find_added query: title equals + created_time on_or_after finds the page", f1.status === 200 && f1.json.results.length === 1 && f1.json.results[0].id === apiPage.json.id, JSON.stringify(f1.json).slice(0, 200));
  check("find_added query: created_by is checkable on the result", f1.json.results[0].created_by.id === botId);
  check("find_added query: a later 'since' leaves it out", (await found("Made by the API", new Date(Date.now() + 3600000).toISOString())).json.results.length === 0);
  check("find_added query: another title finds nothing", (await found("Not there", since)).json.results.length === 0);
  await api("POST", "/v1/pages", mk("Made by the API"));
  const f2 = await found("Made by the API", since);
  const ts = f2.json.results.map((r) => Date.parse(r.created_time));
  check("find_added query: two equal titles, sorted by created_time descending", f2.json.results.length === 2 && ts[0] >= ts[1]);
  await ctl("clock?offset_ms=120000");
  const later = await api("POST", "/v1/pages", mk("Made by the API"));
  const f3 = await found("Made by the API", since);
  check("find_added query: newest first across minutes", f3.json.results.length === 3 && f3.json.results[0].id === later.json.id, f3.json.results.map((r) => r.created_time).join());
  await ctl("clock?offset_ms=0");

  await ctl("fail?mode=lost&times=1");
  check("fail lost is shown in state", (await ctl("state")).fail.mode === "lost");
  check("lost: other requests are not touched and do not use it up", (await api("GET", "/v1/users/me")).status === 200 && (await api("POST", `/v1/data_sources/${tasks.id}/query`, { page_size: 1 })).status === 200 && (await ctl("state")).fail.mode === "lost");
  let lost = false;
  try { await api("POST", "/v1/pages", mk("Lost answer")); } catch { lost = true; }
  check("lost: the add gets no answer", lost);
  const f4 = await found("Lost answer", since);
  check("lost: the page exists and find_added finds it, made by the bot", f4.json.results.length === 1 && f4.json.results[0].created_by.id === botId);
  const again = await api("POST", "/v1/pages", mk("Lost answer 2"));
  check("lost is one-shot: the next add is answered", again.status === 200 && (await ctl("state")).fail.mode === null);
  await ctl("fail?mode=lost&times=2");
  let l1 = false, l2 = false;
  try { await api("POST", "/v1/pages", mk("Lost x")); } catch { l1 = true; }
  try { await api("POST", "/v1/pages", mk("Lost y")); } catch { l2 = true; }
  check("lost times=2: two adds lost, then answered", l1 && l2 && (await api("POST", "/v1/pages", mk("Lost z"))).status === 200);
  check("lost: log marks the lost answers", (await ctl("log")).filter((e) => e.status === "lost").length === 3);
  check("fail mode nonsense still refused", (await fetch(BASE + "/control/fail?mode=nope")).status === 400);
  }
} catch (e) {
  failed++;
  console.log(`FAIL  check script crashed: ${e?.stack ?? e}`);
} finally {
  child.kill();
}
console.log(`\n${passed} passed, ${failed} failed`);
process.exit(failed ? 1 : 0);
