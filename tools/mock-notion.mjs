// A stand-in for the Notion API (version 2026-03-11, data sources), for testing
// Tickpane without a real account. Nothing here talks to Notion.
//   node mock-notion.mjs [port=8788] [demo]
// Listens on 127.0.0.1 only (port 0 picks a free one and prints it). Accepts the
// token "test-notion-token" and the header "Notion-Version: 2026-03-11", and
// keeps everything in memory. Ids are derived from fixed seeds, so they are the
// same on every start. Dates are relative to the mock's "today" (the PC's local
// date when it starts, moved by /control/clock). With "demo" the "Tasks" data
// source holds ordinary-looking tasks (three done earlier today) for pictures
// such as the README's; the other data sources are the same.
//
// Data sources (each in a database of the same name, one data source each)
//   Tasks     checkbox "Done"; title "Name", date "Due", select "Priority"
//             (Urgent, High, Medium, Low), select "Project" (Home, Work,
//             Errands), multi-select "Tags" (phone, computer, quick), rich text
//             "Notes". 140 open pages (so a read needs two pages of 100), some
//             done today, some done days ago, one in the trash; dates of every
//             kind (whole days, times with the PC's offset, a time zone with a
//             wall time, ranges, none); some pages have content blocks
//   Board     status "Status" (To-do: Not started; In progress: Doing; Complete:
//             Done, Archived); title "Task", date "When", relation "Project" to
//             Projects; about 10 pages
//   Projects  title "Name"; 3 pages (what the relation points at)
//   Notes     no date property (a mapping must refuse it)
//
// What it understands (real shapes: objects, lists with results / next_cursor /
// has_more, rich text with plain_text, annotations and href, errors as
// {"object":"error","status","code","message"})
//   GET   /v1/users/me
//   POST  /v1/search                       filter object = data_source | page, query, paging
//   GET   /v1/databases/{id}               lists its data source in data_sources
//   GET   /v1/data_sources/{id}            the schema
//   POST  /v1/data_sources/{id}/query      filter (checkbox, select, multi_select, status,
//                                          date, title/rich_text, relation, created_time /
//                                          last_edited_time timestamps, and / or), sorts,
//                                          page_size (1 to 100), start_cursor
//   GET   /v1/pages/{id}   PATCH /v1/pages/{id}   POST /v1/pages
//                                          (a page made through the API has created_by = the
//                                          bot that GET /v1/users/me returns; pages made by
//                                          /control/add and the seed pages are by another user)
//                                          properties by id or by name; unknown ones, wrong
//                                          types and bad dates are refused with 400
//                                          validation_error; in_trash is understood
//   GET   /v1/blocks/{id}/children         one level of a page's content, paged
// To find a page whose add may have been lost (Tickpane's find_added), a query takes
// {"and": [{"property": "Name", "title": {"equals": "<text>"}},
//          {"timestamp": "created_time", "created_time": {"on_or_after": "<ISO>"}}]}
// with "sorts": [{"timestamp": "created_time", "direction": "descending"}].
// Times last_edited_time and created_time are rounded down to the minute, as
// Notion does, and every write updates last_edited_time. Trashed pages are left
// out of queries. A token bucket (3 requests a second, burst 6) answers 429
// with Retry-After: 1 when it is empty.
//
// Control endpoints (GET, no token), for driving tests
//   /control/state            every data source with its schema and pages
//   /control/log              each API request so far: method, path, body, status
//   /control/reset            back to the starting data (also clears failures,
//                             shares, the clock, the log; the bucket is refilled)
//   /control/edit?id=&title=&done=0|1&due=&project=
//                             a change made elsewhere; bumps last_edited_time.
//                             due: a date or date-time, +N / -N days from today,
//                             or empty / none to clear. project: an option name
//                             (select) or a page title or id (relation)
//   /control/add?db=&title=&due=&project=   a new page, as if made elsewhere
//                             (db: a name, database id or data source id; Tasks
//                             by default)
//   /control/trash?id=        moves a page to the trash (restore?id= brings it back)
//   /control/fail?mode=http|drop|unauthorized|notfound|validation|ratelimit&times=1
//                             the next N API requests fail: 503, the connection
//                             drops, 401, 404, 400, 429 with Retry-After.
//                             mode=lost: the next N POST /v1/pages requests (adds) are
//                             carried out (the page exists) and the connection then
//                             drops without an answer; other requests are not touched
//                             and do not use it up
//   /control/offline?on=1|0   on=1 makes every API request fail as if the network were
//                             down (the socket is destroyed, no answer); on=0 ends it.
//                             /control/state shows "offline"
//   /control/slow?ms=N        delays every API answer by N milliseconds
//   /control/ratelimit?on=0|1 switches the token bucket (on by default)
//   /control/unshare?db=      that data source answers 404 object_not_found, as
//                             when the integration loses access; share?db= undoes it
//   /control/schema?db=&op=delete|rename|retype&prop=&to=
//                             breaks or renames a property (prop: name or id; to:
//                             the new name, or the new type)
//   /control/clock?offset_ms=N   moves the mock's clock (for last_edited_time
//                             tests) by N milliseconds from the real time
import http from "node:http";
import crypto from "node:crypto";

const args = process.argv.slice(2);
const DEMO = args.includes("demo");
const portArg = args.find((a) => /^\d+$/.test(a));
const PORT = portArg === undefined ? 8788 : Number(portArg);
const TOKEN = "test-notion-token";
const VERSION = "2026-03-11";
const BOT_ID = uuid("bot");
const USER_ID = uuid("user");

// ---------------------------------------------------------------- helpers
const pad = (n) => String(n).padStart(2, "0");
const dayOf = (d) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
let clockOffset = 0;
const now = () => Date.now() + clockOffset;
const minute = (ms) => ms - (ms % 60000);
const iso = (ms) => new Date(minute(ms)).toISOString();

function uuid(seed) {
  const h = crypto.createHash("sha1").update(`tickpane-notion-mock:${seed}`).digest("hex");
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-5${h.slice(13, 16)}-8${h.slice(17, 20)}-${h.slice(20, 32)}`;
}
const hex = (id) => id.replaceAll("-", "");
// Short option ids like Notion's, some with characters that need no encoding.
function optId(seed) {
  const h = crypto.createHash("sha1").update(`opt:${seed}`).digest();
  const alphabet = "abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789>:;~@";
  let s = "";
  for (let i = 0; i < 4; i++) s += alphabet[h[i] % alphabet.length];
  return s;
}

class HttpError extends Error {
  constructor(status, code, message, headers = {}) {
    super(message);
    this.status = status;
    this.code = code;
    this.headers = headers;
  }
}
const bad = (message) => new HttpError(400, "validation_error", message);

function day(offset) {
  const d = new Date(now());
  d.setDate(d.getDate() + offset);
  return dayOf(d);
}
// A local time on a day, written the way Notion returns it to a user in this
// time zone: with the PC's own UTC offset for that day.
function at(offset, h, m = 0) {
  const d = new Date(now());
  d.setDate(d.getDate() + offset);
  d.setHours(h, m, 0, 0);
  const o = -d.getTimezoneOffset();
  const sign = o < 0 ? "-" : "+";
  const a = Math.abs(o);
  return `${dayOf(d)}T${pad(h)}:${pad(m)}:00.000${sign}${pad(Math.floor(a / 60))}:${pad(a % 60)}`;
}
// A wall time with no offset, for a date with a time_zone.
const wall = (offset, h, m = 0) => `${day(offset)}T${pad(h)}:${pad(m)}:00.000`;

function tzOffsetMs(ms, tz) {
  const f = new Intl.DateTimeFormat("en-US", {
    timeZone: tz, hourCycle: "h23", year: "numeric", month: "2-digit", day: "2-digit",
    hour: "2-digit", minute: "2-digit", second: "2-digit",
  });
  const p = Object.fromEntries(f.formatToParts(new Date(ms)).map((x) => [x.type, x.value]));
  return Date.UTC(p.year, p.month - 1, p.day, p.hour, p.minute, p.second) - Math.floor(ms / 1000) * 1000;
}
function wallToInstant(w, tz) {
  const guess = Date.parse(`${w.slice(0, 19)}Z`);
  const off = tzOffsetMs(guess, tz);
  return guess - tzOffsetMs(guess - off, tz);
}
const instantToWall = (ms, tz) => new Date(ms + tzOffsetMs(ms, tz)).toISOString().slice(0, 23);
function validZone(tz) {
  try {
    new Intl.DateTimeFormat("en-US", { timeZone: tz });
    return true;
  } catch {
    return false;
  }
}

// ---------------------------------------------------------------- rich text and blocks
const ann = (extra = {}) => ({ bold: false, italic: false, strikethrough: false, underline: false, code: false, color: "default", ...extra });
function rt(content, { link = null, ...a } = {}) {
  return { type: "text", text: { content, link: link ? { url: link } : null }, annotations: ann(a), plain_text: content, href: link };
}
const plain = (arr) => (arr ?? []).map((r) => r.plain_text ?? "").join("");

function normRichText(v, what) {
  if (!Array.isArray(v)) throw bad(`${what} should be an array of rich text objects.`);
  return v.map((r) => {
    const content = r?.text?.content ?? (typeof r?.plain_text === "string" ? r.plain_text : null);
    if (typeof content !== "string") throw bad(`${what} contains a rich text object without text.content.`);
    const link = r.text?.link?.url ?? r.href ?? null;
    return { type: "text", text: { content, link: link ? { url: link } : null }, annotations: ann(r.annotations ?? {}), plain_text: content, href: link };
  });
}

function block(pageId, n, type, payload, extra = {}) {
  const t = minute(now() - 86400000 * 3);
  return {
    object: "block", id: uuid(`block:${pageId}:${n}`), parent: { type: "page_id", page_id: pageId },
    created_time: new Date(t).toISOString(), last_edited_time: new Date(t).toISOString(),
    created_by: { object: "user", id: USER_ID }, last_edited_by: { object: "user", id: USER_ID },
    has_children: false, archived: false, in_trash: false, type, [type]: payload, ...extra,
  };
}
// Content blocks of a page, as simple specs turned into Notion's shapes.
function makeBlocks(pageId, specs) {
  return specs.map(([type, text, more], i) => {
    const rich = Array.isArray(text) ? text : [rt(text ?? "")];
    switch (type) {
      case "to_do": return block(pageId, i, type, { rich_text: rich, checked: !!more, color: "default" });
      case "code": return block(pageId, i, type, { rich_text: rich, caption: [], language: more ?? "plain text" });
      case "image": return block(pageId, i, type, { caption: [], type: "external", external: { url: text } });
      case "divider": return block(pageId, i, type, {});
      case "toggle": return block(pageId, i, type, { rich_text: rich, color: "default" }, { has_children: true });
      case "callout": return block(pageId, i, type, { rich_text: rich, icon: { type: "emoji", emoji: "💡" }, color: "default" });
      default: return block(pageId, i, type, { rich_text: rich, color: "default" });
    }
  });
}

// ---------------------------------------------------------------- state
let S;
const COLORS = ["red", "orange", "yellow", "green", "blue", "purple", "pink", "gray", "brown"];

function prop(id, name, type, cfg = {}) {
  return { id, name, type, cfg };
}
const selectOpts = (db, p, names, colors = COLORS) =>
  names.map((n, i) => ({ id: optId(`${db}:${p}:${n}`), name: n, color: colors[i % colors.length], description: null }));
const dsIdOf = (key) => uuid(`ds:${key}`);

function mkDb(key, name, props) {
  const created = minute(now() - 86400000 * 60);
  return { key, id: uuid(`db:${key}`), dsId: dsIdOf(key), name, shared: true, props, created, edited: created, counter: 0 };
}

function buildSchemas() {
  const tasks = mkDb("tasks", "Tasks", [
    prop("title", "Name", "title"),
    prop("%3AUPp", "Due", "date"),
    prop("Kq%7BN", "Done", "checkbox"),
    prop("r%40Bd", "Priority", "select", { options: selectOpts("tasks", "Priority", ["Urgent", "High", "Medium", "Low"], ["red", "orange", "yellow", "blue"]) }),
    prop("h%5DwZ", "Project", "select", { options: selectOpts("tasks", "Project", ["Home", "Work", "Errands"], ["green", "blue", "purple"]) }),
    prop("%3FmLs", "Tags", "multi_select", { options: selectOpts("tasks", "Tags", ["phone", "computer", "quick"], ["red", "gray", "green"]) }),
    prop("pXe~", "Notes", "rich_text"),
  ]);
  const statusOptions = [
    ["Not started", "default"], ["Doing", "blue"], ["Done", "green"], ["Archived", "gray"],
  ].map(([n, c]) => ({ id: uuid(`status:${n}`), name: n, color: c, description: null }));
  const byName = (n) => statusOptions.find((o) => o.name === n).id;
  const board = mkDb("board", "Board", [
    prop("title", "Task", "title"),
    prop("Wd%3Cq", "When", "date"),
    prop("sT%60k", "Status", "status", {
      options: statusOptions,
      groups: [
        { id: uuid("group:todo"), name: "To-do", color: "gray", option_ids: [byName("Not started")] },
        { id: uuid("group:progress"), name: "In progress", color: "blue", option_ids: [byName("Doing")] },
        { id: uuid("group:complete"), name: "Complete", color: "green", option_ids: [byName("Done"), byName("Archived")] },
      ],
    }),
    prop("Rj%5Eb", "Project", "relation", {
      database_id: uuid("db:projects"), data_source_id: dsIdOf("projects"), type: "single_property", single_property: {},
    }),
  ]);
  const projects = mkDb("projects", "Projects", [prop("title", "Name", "title")]);
  const notes = mkDb("notes", "Notes", [prop("title", "Name", "title"), prop("bQz1", "Body", "rich_text")]);
  return [tasks, board, projects, notes];
}

const dbByKey = (k) => S.dbs.find((d) => d.key === k);
const dbByDs = (id) => S.dbs.find((d) => d.dsId === id);
const dbByDbId = (id) => S.dbs.find((d) => d.id === id);
const decoded = (id) => {
  try { return decodeURIComponent(id); } catch { return id; }
};
const findProp = (db, key) =>
  db.props.find((p) => p.id === key || decoded(p.id) === key) ?? db.props.find((p) => p.name === key);

function addPage(db, { title, vals = {}, created, edited, trashed = false, blocks = [] }) {
  const n = db.counter++;
  const id = uuid(`page:${db.key}:${n}`);
  const c = created ?? minute(now() - 86400000 * 3) + n * 60000;
  const page = {
    id, dbKey: db.key, created: c, edited: edited ?? c, trashed, vals: {}, blocks: makeBlocks(id, blocks),
  };
  const titleProp = db.props.find((p) => p.type === "title");
  page.vals[titleProp.id] = Array.isArray(title) ? title : [rt(title)];
  for (const [name, v] of Object.entries(vals)) {
    const p = db.props.find((x) => x.name === name);
    page.vals[p.id] = v;
  }
  S.pages.push(page);
  S.pageMap.set(id, page);
  return page;
}

const opt = (db, propName, optName) => {
  const o = db.props.find((p) => p.name === propName).cfg.options.find((x) => x.name === optName);
  return { id: o.id, name: o.name, color: o.color };
};
const dv = (start, end = null, tz = null) => ({ start, end, time_zone: tz });
const minutesToday = () => {
  const d = new Date(now());
  return d.getHours() * 60 + d.getMinutes();
};

function seed() {
  S = {
    dbs: buildSchemas(), pages: [], pageMap: new Map(), fail: { mode: null, times: 0 }, offline: false, slowMs: 0, rl: true,
    bucket: { tokens: 6, last: Date.now() }, log: [], newCount: 0,
  };
  const tasks = dbByKey("tasks");
  const board = dbByKey("board");
  const projects = dbByKey("projects");
  const notes = dbByKey("notes");
  const O = (p, n) => opt(tasks, p, n);

  // Projects
  const proj = ["Website launch", "Home renovation", "Taxes"].map((t) => addPage(projects, { title: t }));

  // Board: about 10 pages
  const st = (n) => {
    const o = board.props.find((p) => p.name === "Status").cfg.options.find((x) => x.name === n);
    return { id: o.id, name: o.name, color: o.color };
  };
  const bd = [
    ["Write the launch announcement", "Doing", day(0), 0], ["Book the venue", "Not started", day(2), 0],
    ["Order the paint", "Not started", day(-1), 1], ["Hire a plumber", "Doing", day(4), 1],
    ["Collect the receipts", "Not started", wall(1, 10, 0), 2], ["File the return", "Not started", null, 2],
    ["Pick a colour scheme", "Done", day(-5), 1], ["Test the checkout page", "Done", day(-3), 0],
    ["Old kickoff notes", "Archived", null, 0], ["Plan the team lunch", "Not started", day(7), null],
  ];
  bd.forEach(([t, s, d, p], i) => {
    addPage(board, {
      title: t,
      vals: {
        Status: st(s),
        When: d ? dv(d, null, d.includes("T") ? "Europe/Madrid" : null) : null,
        Project: p === null ? [] : [{ id: proj[p].id }],
      },
      edited: s === "Done" ? now() - 86400000 * (i % 3 + 1) : undefined,
    });
  });

  // Notes: no date property
  addPage(notes, { title: "Reading list", vals: { Body: [rt("Books to read this year")] } });
  addPage(notes, { title: "Recipes" });

  // Tasks
  const open = (title, vals = {}, blocks = []) => addPage(tasks, { title, vals: { Done: false, ...vals }, blocks });
  const specials = [];
  specials.push(() => open("Renew passport", { Priority: O("Priority", "Urgent"), Project: O("Project", "Home"), Due: dv(day(-2)), Tags: [O("Tags", "quick")] }));
  specials.push(() => open(
    [rt("Reply to "), rt("Maria", { bold: true }), rt(" about the "), rt("contract", { link: "https://example.com/contract" })],
    { Priority: O("Priority", "High"), Project: O("Project", "Work"), Due: dv(day(-1)), Tags: [O("Tags", "computer")], Notes: [rt("Needs the signed copy")] },
    [
      ["heading_2", "Before replying"],
      ["paragraph", [rt("Check the "), rt("press kit", { bold: true }), rt(" and the "), rt("brief", { link: "https://example.com/brief" }), rt(" with Maria.")]],
      ["bulleted_list_item", "Photos are in the shared folder"],
      ["bulleted_list_item", [rt("Slides: "), rt("https://example.com/slides", { link: "https://example.com/slides" })]],
      ["numbered_list_item", "Send the draft"],
      ["numbered_list_item", "Wait for the answer"],
      ["to_do", "Sign the contract", false],
      ["to_do", "Scan the contract", true],
      ["quote", "Measure twice, cut once."],
      ["image", "https://example.com/picture.png"],
      ["divider"],
    ],
  ));
  specials.push(() => open("Stand-up call", { Priority: O("Priority", "Medium"), Project: O("Project", "Work"), Due: dv(at(0, 9, 30)), Tags: [O("Tags", "phone")] }));
  specials.push(() => open("Call the dentist", { Priority: O("Priority", "Urgent"), Project: O("Project", "Home"), Due: dv(at(0, 23, 30)), Tags: [O("Tags", "phone")] }));
  specials.push(() => open("Meeting in Madrid", { Priority: O("Priority", "High"), Project: O("Project", "Work"), Due: dv(wall(1, 10, 0), null, "Europe/Madrid") }));
  specials.push(() => open("Conference (three days)", { Project: O("Project", "Work"), Due: dv(day(1), day(3)) }));
  specials.push(() => open("Workshop with a time range", { Priority: O("Priority", "Medium"), Due: dv(at(2, 14, 0), at(2, 16, 0)) }));
  specials.push(() => open(
    "Plan the launch checklist, with a deliberately long title that should wrap onto a second line and then be cut off cleanly",
    { Priority: O("Priority", "High"), Project: O("Project", "Work"), Due: dv(day(0)) },
    [
      ["heading_1", "Launch"],
      ["callout", "Everything must be ready by Friday."],
      ["toggle", "More details"],
      ["code", "npm run build", "shell"],
      ["paragraph", "Unicode: Bucureşti, 日本語"],
    ],
  ));
  specials.push(() => open("Learn the cello"));
  specials.push(() => open("Water the plants", { Project: O("Project", "Home"), Due: dv(day(0)), Tags: [O("Tags", "quick")] }));
  specials.push(() => open("Buy a birthday present", { Project: O("Project", "Errands"), Due: dv(day(1)) }));
  specials.push(() => open("Renew the domain", { Priority: O("Priority", "Low"), Project: O("Project", "Work"), Due: dv(day(7)) }));
  specials.push(() => open([], { Due: dv(day(3)) }));
  specials.push(() => open("Task with every tag", { Tags: tasks.props.find((p) => p.name === "Tags").cfg.options.map((o) => ({ id: o.id, name: o.name, color: o.color })) }));

  if (DEMO) {
    specials.length = 0;
    const demo = [
      ["Send the invoice to Acme", "High", "Work", dv(day(-2))],
      ["Renew the car insurance", "Urgent", "Errands", dv(day(-1))],
      ["Team stand-up", "Medium", "Work", dv(at(0, 9, 30))],
      ["Review the quarterly report", "High", "Work", dv(at(0, 14, 0))],
      ["Plan the product launch", "Urgent", "Work", dv(day(0))],
      ["Call the dentist for a check-up", "Medium", "Home", dv(at(0, 17, 0)), "phone"],
      ["Water the plants", null, "Home", dv(day(0))],
      ["Buy a birthday present for Ana", null, "Errands", dv(day(1))],
      ["Draft the announcement", null, "Work", dv(day(1))],
      ["Book the photographer", null, "Work", dv(day(2))],
      ["Book train tickets for the weekend", null, "Home", dv(day(3))],
      ["Renew the domain", "Low", "Work", dv(day(6))],
      ["Try the new running route", null, "Home", null],
      ["Learn the cello", null, null, null],
    ];
    for (const [t, p, pr, d, tag] of demo) {
      specials.push(() => open(t, {
        ...(p ? { Priority: O("Priority", p) } : {}), ...(pr ? { Project: O("Project", pr) } : {}),
        Due: d, ...(tag ? { Tags: [O("Tags", tag)] } : {}),
      }, t.startsWith("Plan the product") ? [
        ["paragraph", [rt("Launch is on "), rt("Friday", { bold: true }), rt(". Go through the press kit with Maria and agree on the "), rt("final brief", { link: "https://example.com/brief" }), rt(".")]],
        ["bulleted_list_item", "Slides ready"], ["bulleted_list_item", "Budget approved"],
      ] : []));
    }
  }
  specials.forEach((f) => f());

  if (!DEMO) {
    const total = 140 - specials.length;
    const dates = [null, () => day(3), () => day(4), () => at(3, 11, 0), null, () => day(5), () => day(10), null, () => day(2)];
    const prios = [null, "Low", "Medium", null, "High"];
    const projs = ["Home", "Work", "Errands", null];
    const tagSets = [[], ["phone"], ["computer", "quick"], []];
    for (let i = 1; i <= total; i++) {
      const d = dates[i % dates.length];
      const pr = prios[i % prios.length];
      const pj = projs[i % projs.length];
      open(`Backlog item ${String(i).padStart(3, "0")}`, {
        ...(pr ? { Priority: O("Priority", pr) } : {}), ...(pj ? { Project: O("Project", pj) } : {}),
        ...(d ? { Due: dv(d()) } : {}), Tags: tagSets[i % tagSets.length].map((n) => O("Tags", n)),
      });
    }
  }

  // Done: four earlier today, five a few days ago, one in the trash
  const todayEdit = (k) => now() - Math.min(60, Math.max(0, Math.floor(minutesToday() / 2 / 5) * k)) * 60000;
  [["Send the weekly report", 1], ["Pay the electricity bill", 2], ["Book the dentist", 3], ["Reply to the landlord", 4]].forEach(([t, k]) => {
    addPage(tasks, { title: t, vals: { Done: true, Project: O("Project", "Home"), Due: dv(day(0)) }, edited: todayEdit(k) });
  });
  [["Book flights", 2], ["Update the CV", 3], ["Return the parcel", 5], ["Clean the garage", 9], ["Fix the bike", 20]].forEach(([t, n]) => {
    addPage(tasks, { title: t, vals: { Done: true, Due: dv(day(-n)) }, edited: now() - 86400000 * n });
  });
  addPage(tasks, { title: "Old trashed task", vals: { Done: false }, trashed: true });
}

// ---------------------------------------------------------------- rendering
function renderSchemaProp(p) {
  return { id: p.id, name: p.name, type: p.type, description: null, [p.type]: structuredClone(p.cfg) };
}
function renderDs(db) {
  const properties = {};
  for (const p of db.props) properties[p.name] = renderSchemaProp(p);
  return {
    object: "data_source", id: db.dsId, cover: null, icon: null, created_time: iso(db.created), last_edited_time: iso(db.edited),
    created_by: { object: "user", id: USER_ID }, last_edited_by: { object: "user", id: USER_ID },
    title: [rt(db.name)], description: [], is_inline: false, properties,
    parent: { type: "database_id", database_id: db.id }, database_parent: { type: "workspace", workspace: true },
    url: `https://www.notion.so/${hex(db.id)}`, public_url: null, archived: false, in_trash: false,
  };
}
function renderDb(db) {
  return {
    object: "database", id: db.id, title: [rt(db.name)], description: [], parent: { type: "workspace", workspace: true },
    is_inline: false, in_trash: false, archived: false, created_time: iso(db.created), last_edited_time: iso(db.edited),
    created_by: { object: "user", id: USER_ID }, last_edited_by: { object: "user", id: USER_ID },
    data_sources: [{ id: db.dsId, name: db.name }], icon: null, cover: null,
    url: `https://www.notion.so/${hex(db.id)}`, public_url: null,
  };
}
function renderValue(p, v) {
  const base = { id: p.id, type: p.type };
  switch (p.type) {
    case "title": return { ...base, title: v ?? [] };
    case "rich_text": return { ...base, rich_text: v ?? [] };
    case "date": return { ...base, date: v ?? null };
    case "checkbox": return { ...base, checkbox: !!v };
    case "select": return { ...base, select: v ?? null };
    case "multi_select": return { ...base, multi_select: v ?? [] };
    case "status": return { ...base, status: v ?? null };
    case "relation": return { ...base, relation: v ?? [], has_more: false };
    default: return { ...base, [p.type]: null };
  }
}
function renderPage(page) {
  const db = dbByKey(page.dbKey);
  const properties = {};
  for (const p of db.props) properties[p.name] = renderValue(p, page.vals[p.id]);
  return {
    object: "page", id: page.id, created_time: iso(page.created), last_edited_time: iso(page.edited),
    created_by: { object: "user", id: page.byBot ? BOT_ID : USER_ID }, last_edited_by: { object: "user", id: USER_ID },
    cover: null, icon: null, parent: { type: "data_source_id", data_source_id: db.dsId, database_id: db.id },
    archived: page.trashed, in_trash: page.trashed, is_locked: false, properties,
    url: `https://www.notion.so/${hex(page.id)}`, public_url: null,
  };
}
// A short readable form, for /control/state.
function simpleValue(p, v) {
  switch (p.type) {
    case "title": case "rich_text": return plain(v);
    case "checkbox": return !!v;
    case "select": case "status": return v?.name ?? null;
    case "multi_select": return (v ?? []).map((o) => o.name);
    case "relation": return (v ?? []).map((r) => r.id);
    default: return v ?? null;
  }
}
const titleOf = (page) => {
  const db = dbByKey(page.dbKey);
  return plain(page.vals[db.props.find((p) => p.type === "title").id]);
};

// ---------------------------------------------------------------- writing properties
const DEFAULT_RW = new Set(["title", "rich_text", "date", "checkbox", "select", "multi_select", "status", "relation"]);
const DATE_RE = /^(\d{4}-\d{2}-\d{2})(?:T(\d{2}):(\d{2})(?::(\d{2})(?:\.(\d{1,9}))?)?(Z|[+-]\d{2}:\d{2})?)?$/;

function normDate(v, name) {
  if (v === null) return null;
  if (typeof v !== "object" || typeof v.start !== "string") throw bad(`${name}.date.start should be defined, instead was \`${JSON.stringify(v?.start)}\`.`);
  let tz = v.time_zone ?? null;
  if (tz !== null && (typeof tz !== "string" || !validZone(tz))) throw bad(`${name}.date.time_zone should be a valid IANA time zone, instead was \`${JSON.stringify(tz)}\`.`);
  const one = (s, which) => {
    const m = typeof s === "string" ? DATE_RE.exec(s) : null;
    if (!m) throw bad(`${name}.date.${which} should be a valid ISO 8601 date string, instead was \`${JSON.stringify(s)}\`.`);
    if (Number.isNaN(Date.parse(m[2] === undefined ? `${m[1]}T00:00:00Z` : `${m[1]}T${m[2]}:${m[3]}:00Z`))) throw bad(`${name}.date.${which} is not a real date.`);
    if (m[2] === undefined) return { text: m[1], timed: false };
    let text = `${m[1]}T${m[2]}:${m[3]}:${m[4] ?? "00"}.${((m[5] ?? "") + "000").slice(0, 3)}`;
    let offset = m[6] === "Z" ? "+00:00" : m[6];
    if (tz) {
      if (offset) {
        const sign = offset[0] === "-" ? -1 : 1;
        const off = sign * (Number(offset.slice(1, 3)) * 60 + Number(offset.slice(4, 6))) * 60000;
        text = instantToWall(Date.parse(`${text}Z`) - off, tz);
      }
      return { text, timed: true };
    }
    return { text: text + (offset ?? "+00:00"), timed: true };
  };
  const a = one(v.start, "start");
  const b = v.end == null ? null : one(v.end, "end");
  if (b && a.timed !== b.timed) throw bad(`${name}.date.start and end must both be dates or both be date-times.`);
  if (!a.timed) tz = null;
  return { start: a.text, end: b?.text ?? null, time_zone: tz };
}

function optionFor(p, v, name, create) {
  if (v === null) return null;
  if (typeof v !== "object") throw bad(`${name} is expected to be ${p.type}.`);
  const opts = p.cfg.options ?? [];
  let o = v.id !== undefined ? opts.find((x) => x.id === v.id) : opts.find((x) => x.name === v.name);
  if (!o) {
    if (v.id === undefined && typeof v.name === "string" && create) {
      if (v.name.includes(",")) throw bad(`Select option names cannot contain commas.`);
      o = { id: optId(`${p.id}:${v.name}:${opts.length}`), name: v.name, color: COLORS[opts.length % COLORS.length], description: null };
      opts.push(o);
    } else {
      throw bad(`${name} option ${JSON.stringify(v.id ?? v.name)} does not exist for the property.`);
    }
  }
  return { id: o.id, name: o.name, color: o.color };
}

// Turns a client's property value into the stored one; refuses what Notion refuses.
function writeValue(db, p, raw) {
  const given = raw && typeof raw === "object" ? raw : {};
  if (!DEFAULT_RW.has(p.type)) throw bad(`${p.name} is a ${p.type} property, which cannot be written.`);
  if (!(p.type in given)) throw bad(`${p.name} is expected to be ${p.type}.`);
  const v = given[p.type];
  switch (p.type) {
    case "title": return normRichText(v, p.name);
    case "rich_text": return normRichText(v, p.name);
    case "checkbox":
      if (typeof v !== "boolean") throw bad(`${p.name} is expected to be checkbox.`);
      return v;
    case "date": return normDate(v, p.name);
    case "select": return optionFor(p, v, p.name, true);
    case "status": {
      if (v === null) throw bad(`${p.name} status cannot be cleared.`);
      return optionFor(p, v, p.name, false);
    }
    case "multi_select":
      if (!Array.isArray(v)) throw bad(`${p.name} is expected to be multi_select.`);
      return v.map((x) => optionFor(p, x, p.name, true));
    case "relation": {
      if (!Array.isArray(v)) throw bad(`${p.name} is expected to be relation.`);
      return v.map((x) => {
        if (!x || typeof x.id !== "string" || !/^[0-9a-f-]{32,36}$/i.test(x.id)) throw bad(`${p.name} relation items need an id.`);
        const id = dashed(x.id);
        const target = S.pageMap.get(id);
        if (!target || target.dbKey !== (dbByDs(p.cfg.data_source_id)?.key)) throw bad(`${p.name}: page ${x.id} is not in the related data source.`);
        return { id };
      });
    }
  }
}
function writeProperties(db, page, properties) {
  if (!properties || typeof properties !== "object" || Array.isArray(properties)) throw bad("body.properties should be an object.");
  const staged = {};
  for (const [key, raw] of Object.entries(properties)) {
    const p = findProp(db, key);
    if (!p) throw bad(`${key} is not a property that exists.`);
    staged[p.id] = writeValue(db, p, raw);
  }
  Object.assign(page.vals, staged);
}
function defaultStatus(db, page) {
  for (const p of db.props) {
    if (p.type === "status" && !(p.id in page.vals)) {
      const first = p.cfg.groups?.[0]?.option_ids?.[0] ?? p.cfg.options?.[0]?.id;
      const o = p.cfg.options?.find((x) => x.id === first);
      if (o) page.vals[p.id] = { id: o.id, name: o.name, color: o.color };
    }
  }
}

function dashed(id) {
  const h = String(id).replaceAll("-", "").toLowerCase();
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`;
}
function parseId(raw, what) {
  const h = String(raw).replaceAll("-", "");
  if (!/^[0-9a-f]{32}$/i.test(h)) throw bad(`path.${what} should be a valid uuid, instead was \`${JSON.stringify(String(raw))}\`.`);
  return dashed(h);
}

// ---------------------------------------------------------------- filters and sorts
const OPS = {
  title: ["equals", "does_not_equal", "contains", "does_not_contain", "starts_with", "ends_with", "is_empty", "is_not_empty"],
  checkbox: ["equals", "does_not_equal"],
  select: ["equals", "does_not_equal", "is_empty", "is_not_empty"],
  status: ["equals", "does_not_equal", "is_empty", "is_not_empty"],
  multi_select: ["contains", "does_not_contain", "is_empty", "is_not_empty"],
  date: ["equals", "before", "after", "on_or_before", "on_or_after", "is_empty", "is_not_empty"],
  relation: ["contains", "does_not_contain", "is_empty", "is_not_empty"],
};
OPS.rich_text = OPS.title;
const TIMESTAMPS = ["created_time", "last_edited_time"];

function validateFilter(f, db) {
  if (!f || typeof f !== "object" || Array.isArray(f)) throw bad("body.filter should be an object.");
  const compound = f.and ?? f.or;
  if (compound !== undefined) {
    if (!Array.isArray(compound) || compound.length === 0) throw bad("A compound filter needs a non-empty array.");
    compound.forEach((x) => validateFilter(x, db));
    return;
  }
  let type;
  let name;
  if (f.timestamp !== undefined) {
    if (!TIMESTAMPS.includes(f.timestamp)) throw bad(`body.filter.timestamp should be "created_time" or "last_edited_time".`);
    type = "date";
    name = f.timestamp;
    if (!f[f.timestamp] || typeof f[f.timestamp] !== "object") throw bad(`body.filter.${f.timestamp} should be defined.`);
  } else {
    const p = typeof f.property === "string" ? findProp(db, f.property) : null;
    if (!p) throw bad(`Could not find property with name or id: ${f.property}`);
    type = p.type;
    name = p.name;
    if (!OPS[type]) throw bad(`The property "${p.name}" of type ${type} cannot be filtered by the mock.`);
    if (!f[type] || typeof f[type] !== "object") throw bad(`The filter for "${p.name}" should be a ${type} filter, but it has no "${type}" condition.`);
  }
  const cond = f.timestamp !== undefined ? f[f.timestamp] : f[type];
  const keys = Object.keys(cond);
  if (keys.length !== 1) throw bad(`The filter for "${name}" needs exactly one condition.`);
  if (!OPS[type].includes(keys[0])) throw bad(`The condition "${keys[0]}" is not supported for ${type} (this mock supports ${OPS[type].join(", ")}).`);
  const val = cond[keys[0]];
  if (keys[0] === "is_empty" || keys[0] === "is_not_empty") {
    if (val !== true) throw bad(`${keys[0]} must be true.`);
  } else if (type === "date") {
    if (typeof val !== "string" || !DATE_RE.test(val)) throw bad(`The date "${val}" in the filter for "${name}" is not valid.`);
  } else if (type === "checkbox") {
    if (typeof val !== "boolean") throw bad(`The checkbox filter for "${name}" needs true or false.`);
  } else if (typeof val !== "string") {
    throw bad(`The filter value for "${name}" should be a string.`);
  }
}

function instantOf(start, tz) {
  if (!start) return null;
  if (!start.includes("T")) return Date.parse(`${start}T00:00:00Z`);
  if (/(Z|[+-]\d{2}:\d{2})$/.test(start)) return Date.parse(start);
  return tz ? wallToInstant(start, tz) : Date.parse(`${start}Z`);
}
function dateTest(start, tz, op, val) {
  if (op === "is_empty") return !start;
  if (op === "is_not_empty") return !!start;
  if (!start) return false;
  let a;
  let b;
  if (!val.includes("T")) {
    // A date-only filter compares days; a date-time counts on its written day.
    a = start.slice(0, 10);
    b = val;
  } else {
    a = instantOf(start, tz);
    b = Date.parse(DATE_RE.exec(val)[6] === undefined ? `${val}Z` : val);
  }
  switch (op) {
    case "equals": return a === b;
    case "before": return a < b;
    case "after": return a > b;
    case "on_or_before": return a <= b;
    case "on_or_after": return a >= b;
  }
  return false;
}
function textTest(text, op, val) {
  const t = text.toLowerCase();
  const v = String(val ?? "").toLowerCase();
  switch (op) {
    case "equals": return t === v;
    case "does_not_equal": return t !== v;
    case "contains": return t.includes(v);
    case "does_not_contain": return !t.includes(v);
    case "starts_with": return t.startsWith(v);
    case "ends_with": return t.endsWith(v);
    case "is_empty": return t === "";
    case "is_not_empty": return t !== "";
  }
  return false;
}
function evalFilter(f, page, db) {
  const compound = f.and ?? f.or;
  if (compound) return f.and ? compound.every((x) => evalFilter(x, page, db)) : compound.some((x) => evalFilter(x, page, db));
  if (f.timestamp !== undefined) {
    const cond = f[f.timestamp];
    const [op] = Object.keys(cond);
    const t = new Date(minute(f.timestamp === "created_time" ? page.created : page.edited)).toISOString();
    return dateTest(t.replace(".000Z", ".000+00:00"), null, op, cond[op]);
  }
  const p = findProp(db, f.property);
  const cond = f[p.type];
  const [op] = Object.keys(cond);
  const val = cond[op];
  const v = page.vals[p.id];
  switch (p.type) {
    case "title": case "rich_text": return textTest(plain(v), op, val);
    case "checkbox": return op === "equals" ? !!v === val : !!v !== val;
    case "select": case "status": {
      if (op === "is_empty") return !v;
      if (op === "is_not_empty") return !!v;
      return op === "equals" ? v?.name === val : v?.name !== val;
    }
    case "multi_select": {
      const names = (v ?? []).map((o) => o.name);
      if (op === "is_empty") return names.length === 0;
      if (op === "is_not_empty") return names.length > 0;
      return op === "contains" ? names.includes(val) : !names.includes(val);
    }
    case "date": return dateTest(v?.start, v?.time_zone, op, val);
    case "relation": {
      const ids = (v ?? []).map((r) => r.id);
      if (op === "is_empty") return ids.length === 0;
      if (op === "is_not_empty") return ids.length > 0;
      const want = dashed(val);
      return op === "contains" ? ids.includes(want) : !ids.includes(want);
    }
  }
  return false;
}
function sortKey(page, db, s) {
  if (s.timestamp) return minute(s.timestamp === "created_time" ? page.created : page.edited);
  const p = findProp(db, s.property);
  const v = page.vals[p.id];
  switch (p.type) {
    case "title": case "rich_text": return plain(v).toLowerCase() || null;
    case "date": return v?.start ? instantOf(v.start, v.time_zone) : null;
    case "checkbox": return v ? 1 : 0;
    case "select": case "status": return v?.name?.toLowerCase() ?? null;
    default: return null;
  }
}
function validateSorts(sorts, db) {
  if (!Array.isArray(sorts)) throw bad("body.sorts should be an array.");
  for (const s of sorts) {
    if (!s || typeof s !== "object") throw bad("body.sorts contains a bad item.");
    if (s.direction !== "ascending" && s.direction !== "descending") throw bad(`body.sorts[].direction should be "ascending" or "descending".`);
    if (s.timestamp !== undefined) {
      if (!TIMESTAMPS.includes(s.timestamp)) throw bad(`body.sorts[].timestamp should be "created_time" or "last_edited_time".`);
    } else if (typeof s.property !== "string" || !findProp(db, s.property)) {
      throw bad(`Could not find sort property with name or id: ${s.property}`);
    }
  }
}
function applySorts(pages, db, sorts) {
  const out = [...pages];
  out.sort((x, y) => {
    for (const s of sorts) {
      const a = sortKey(x, db, s);
      const b = sortKey(y, db, s);
      if (a === b) continue;
      if (a === null) return 1;
      if (b === null) return -1;
      const c = a < b ? -1 : 1;
      return s.direction === "descending" ? -c : c;
    }
    return 0;
  });
  return out;
}

// ---------------------------------------------------------------- paging
function pageSizeOf(v) {
  if (v === undefined || v === null) return 100;
  if (!Number.isInteger(v) || v < 1 || v > 100) throw bad("body.page_size should be an integer between 1 and 100.");
  return v;
}
function cursorOf(c) {
  if (c === undefined || c === null) return 0;
  try {
    const o = JSON.parse(Buffer.from(String(c), "base64url").toString());
    if (Number.isInteger(o.o) && o.o >= 0) return o.o;
  } catch { /* falls through */ }
  throw bad("body.start_cursor provided is invalid.");
}
function listOf(items, size, start, type) {
  const slice = items.slice(start, start + size);
  const more = start + size < items.length;
  return {
    object: "list", results: slice, next_cursor: more ? Buffer.from(JSON.stringify({ o: start + size })).toString("base64url") : null,
    has_more: more, type, [type]: {},
  };
}

// ---------------------------------------------------------------- routes
const notFound = (what, id) =>
  new HttpError(404, "object_not_found", `Could not find ${what} with ID: ${id}. Make sure the relevant pages and databases are shared with your integration.`);

function dsOr404(rawId) {
  const id = parseId(rawId, "data_source_id");
  const db = dbByDs(id);
  if (!db || !db.shared) throw notFound("data_source", id);
  return db;
}
function pageOr404(rawId, what = "page") {
  const id = parseId(rawId, what === "page" ? "page_id" : "block_id");
  const page = S.pageMap.get(id);
  if (!page || !dbByKey(page.dbKey).shared) throw notFound(what, id);
  return page;
}

function route(method, url, body) {
  const path = url.pathname.replace(/\/+$/, "");
  let m;
  const need = (...methods) => {
    if (!methods.includes(method)) throw new HttpError(405, "method_not_allowed", `Method ${method} is not allowed for ${path}.`);
  };
  if (path === "/v1/users/me") {
    need("GET");
    return {
      object: "user", id: BOT_ID, name: "Tickpane test integration", avatar_url: null, type: "bot",
      bot: { owner: { type: "workspace", workspace: true }, workspace_name: "Tickpane test workspace", workspace_limits: { max_file_upload_size_in_bytes: 5242880 } },
    };
  }
  if (path === "/v1/search") {
    need("POST");
    const b = body ?? {};
    const size = pageSizeOf(b.page_size);
    const start = cursorOf(b.start_cursor);
    const value = b.filter?.value;
    if (b.filter !== undefined && (b.filter.property !== "object" || !["data_source", "page"].includes(value))) {
      throw bad(`body.filter.value should be "page" or "data_source", instead was \`${JSON.stringify(value)}\`.`);
    }
    const q = typeof b.query === "string" ? b.query.toLowerCase() : "";
    const items = [];
    if (value !== "page") for (const db of S.dbs) if (db.shared && db.name.toLowerCase().includes(q)) items.push(renderDs(db));
    if (value !== "data_source") for (const p of S.pages) if (!p.trashed && dbByKey(p.dbKey).shared && titleOf(p).toLowerCase().includes(q)) items.push(renderPage(p));
    const out = listOf(items, size, start, "page_or_data_source");
    return out;
  }
  if ((m = /^\/v1\/databases\/([^/]+)$/.exec(path))) {
    need("GET");
    const id = parseId(m[1], "database_id");
    const db = dbByDbId(id);
    if (!db || !db.shared) throw notFound("database", id);
    return renderDb(db);
  }
  if ((m = /^\/v1\/data_sources\/([^/]+)$/.exec(path))) {
    need("GET");
    return renderDs(dsOr404(m[1]));
  }
  if ((m = /^\/v1\/data_sources\/([^/]+)\/query$/.exec(path))) {
    need("POST");
    const db = dsOr404(m[1]);
    const b = body ?? {};
    const size = pageSizeOf(b.page_size);
    const start = cursorOf(b.start_cursor);
    if (b.filter !== undefined) validateFilter(b.filter, db);
    if (b.sorts !== undefined) validateSorts(b.sorts, db);
    let pages = S.pages.filter((p) => p.dbKey === db.key && !p.trashed);
    if (b.filter && Object.keys(b.filter).length) pages = pages.filter((p) => evalFilter(b.filter, p, db));
    if (b.sorts?.length) pages = applySorts(pages, db, b.sorts);
    return pagedPages(pages, size, start);
  }
  if (path === "/v1/pages") {
    need("POST");
    const b = body ?? {};
    const parent = b.parent;
    let db;
    if (parent?.type === "data_source_id") db = dsOr404(parent.data_source_id);
    else if (parent?.type === "database_id") {
      const id = parseId(parent.database_id, "database_id");
      db = dbByDbId(id);
      if (!db || !db.shared) throw notFound("database", id);
    } else throw bad("body.parent should be defined and be a data_source_id or database_id parent.");
    const n = S.newCount++;
    const t = now();
    const page = { id: uuid(`new:${n}`), dbKey: db.key, created: t, edited: t, trashed: false, vals: {}, blocks: [], byBot: true };
    writeProperties(db, page, b.properties ?? {});
    const titleProp = db.props.find((p) => p.type === "title");
    if (!(titleProp.id in page.vals)) page.vals[titleProp.id] = [];
    defaultStatus(db, page);
    S.pages.push(page);
    S.pageMap.set(page.id, page);
    return renderPage(page);
  }
  if ((m = /^\/v1\/pages\/([^/]+)$/.exec(path))) {
    need("GET", "PATCH");
    const page = pageOr404(m[1]);
    if (method === "GET") return renderPage(page);
    const db = dbByKey(page.dbKey);
    const b = body ?? {};
    const trash = b.in_trash ?? b.archived;
    if (trash === undefined && page.trashed) throw bad("Can't edit page properties for a page that is in the trash. Restore it first.");
    if (trash !== undefined && typeof trash !== "boolean") throw bad("body.in_trash should be a boolean.");
    if (b.properties !== undefined) {
      if (page.trashed && trash !== false) throw bad("Can't edit page properties for a page that is in the trash. Restore it first.");
      writeProperties(db, page, b.properties);
    }
    if (trash !== undefined) page.trashed = trash;
    page.edited = now();
    return renderPage(page);
  }
  if ((m = /^\/v1\/blocks\/([^/]+)\/children$/.exec(path))) {
    need("GET");
    const page = pageOr404(m[1], "block");
    const q = url.searchParams;
    const size = pageSizeOf(q.has("page_size") ? Number(q.get("page_size")) : undefined);
    const start = cursorOf(q.get("start_cursor") ?? undefined);
    return listOf(page.blocks, size, start, "block");
  }
  if (/^\/v1\/(users|search|databases|data_sources|pages|blocks|comments|files)(\/|$)/.test(path)) {
    throw new HttpError(404, "invalid_request_url", `Invalid request URL: ${path}`);
  }
  throw new HttpError(400, "invalid_request_url", `Invalid request URL.`);
}
function pagedPages(pages, size, start) {
  const slice = pages.slice(start, start + size);
  const more = start + size < pages.length;
  return {
    object: "list", results: slice.map(renderPage), next_cursor: more ? Buffer.from(JSON.stringify({ o: start + size })).toString("base64url") : null,
    has_more: more, type: "page", page: {},
  };
}

// ---------------------------------------------------------------- controls
function dbFor(key) {
  if (!key) return dbByKey("tasks");
  const k = key.toLowerCase();
  const db = S.dbs.find((d) => d.name.toLowerCase() === k || d.key === k || d.id === key || d.dsId === key || hex(d.id) === key || hex(d.dsId) === key);
  if (!db) throw new HttpError(404, "object_not_found", `No such database: ${key}`);
  return db;
}
function dueFrom(s) {
  const t = (s ?? "").replace(/^ (\d)/, "+$1").trim();
  if (t === "" || t === "none") return null;
  if (/^[+-]?\d+$/.test(t)) return { start: day(Number(t)), end: null, time_zone: null };
  if (t === "today") return { start: day(0), end: null, time_zone: null };
  return normDate({ start: t }, "due");
}
function applyControlEdit(db, page, q) {
  if (q.has("title")) page.vals[db.props.find((p) => p.type === "title").id] = [rt(q.get("title"))];
  if (q.has("done")) {
    const on = q.get("done") === "1";
    const status = db.props.find((p) => p.type === "status");
    const box = db.props.find((p) => p.type === "checkbox");
    if (box) page.vals[box.id] = on;
    else if (status) {
      const g = status.cfg.groups ?? [];
      const group = on ? g.find((x) => /^(complete|done)/i.test(x.name)) ?? g.at(-1) : g[0];
      const o = status.cfg.options.find((x) => x.id === group.option_ids[0]);
      page.vals[status.id] = { id: o.id, name: o.name, color: o.color };
    }
  }
  if (q.has("due")) {
    const d = db.props.find((p) => p.type === "date");
    if (d) page.vals[d.id] = dueFrom(q.get("due"));
  }
  if (q.has("project")) {
    const p = db.props.find((x) => /^project/i.test(x.name) && (x.type === "select" || x.type === "relation"));
    if (p) {
      const name = q.get("project");
      if (p.type === "select") page.vals[p.id] = name === "" ? null : optionFor(p, { name }, p.name, true);
      else {
        const target = S.pages.find((x) => x.id === name || (x.dbKey === dbByDs(p.cfg.data_source_id)?.key && titleOf(x) === name));
        page.vals[p.id] = target ? [{ id: target.id }] : [];
      }
    }
  }
  page.edited = now();
}

function control(url) {
  const op = url.pathname.replace(/^\/control\//, "");
  const q = url.searchParams;
  const n = (k, d) => (q.has(k) ? Number(q.get(k)) : d);
  switch (op) {
    case "state":
      return {
        today: day(0), now: new Date(now()).toISOString(), clock_offset_ms: clockOffset, rate_limit: S.rl, slow_ms: S.slowMs, fail: S.fail, offline: S.offline,
        dbs: S.dbs.map((db) => ({
          name: db.name, database_id: db.id, data_source_id: db.dsId, shared: db.shared,
          properties: db.props.map((p) => ({ id: p.id, name: p.name, type: p.type })),
          pages: S.pages.filter((p) => p.dbKey === db.key).map((p) => ({
            id: p.id, title: titleOf(p), in_trash: p.trashed, created: iso(p.created), edited: iso(p.edited),
            props: Object.fromEntries(db.props.filter((x) => x.type !== "title").map((x) => [x.name, simpleValue(x, p.vals[x.id])])),
          })),
        })),
      };
    case "log": return S.log;
    case "reset": {
      clockOffset = 0;
      seed();
      return { ok: true };
    }
    case "edit": {
      const page = S.pageMap.get(dashed(q.get("id") ?? ""));
      if (!page) throw new HttpError(404, "object_not_found", "No such page.");
      applyControlEdit(dbByKey(page.dbKey), page, q);
      return renderPage(page);
    }
    case "add": {
      const db = dbFor(q.get("db"));
      const page = { id: uuid(`new:${S.newCount++}`), dbKey: db.key, created: now(), edited: now(), trashed: false, vals: {}, blocks: [] };
      page.vals[db.props.find((p) => p.type === "title").id] = [rt(q.get("title") ?? "Added elsewhere")];
      const box = db.props.find((p) => p.type === "checkbox");
      if (box) page.vals[box.id] = false;
      defaultStatus(db, page);
      S.pages.push(page);
      S.pageMap.set(page.id, page);
      const extra = new URLSearchParams();
      if (q.has("due")) extra.set("due", q.get("due"));
      if (q.has("project")) extra.set("project", q.get("project"));
      applyControlEdit(db, page, extra);
      return renderPage(page);
    }
    case "trash": case "restore": {
      const page = S.pageMap.get(dashed(q.get("id") ?? ""));
      if (!page) throw new HttpError(404, "object_not_found", "No such page.");
      page.trashed = op === "trash";
      page.edited = now();
      return renderPage(page);
    }
    case "fail": {
      const mode = q.get("mode");
      if (!["http", "drop", "unauthorized", "notfound", "validation", "ratelimit", "lost"].includes(mode)) throw bad("mode must be http, drop, unauthorized, notfound, validation, ratelimit or lost.");
      S.fail = { mode, times: n("times", 1) };
      return S.fail;
    }
    case "offline": S.offline = q.get("on") === "1"; return { offline: S.offline };
    case "slow": S.slowMs = n("ms", 0); return { slow_ms: S.slowMs };
    case "ratelimit": S.rl = q.get("on") !== "0"; S.bucket = { tokens: 6, last: Date.now() }; return { rate_limit: S.rl };
    case "unshare": case "share": {
      const db = dbFor(q.get("db"));
      db.shared = op === "share";
      return { name: db.name, shared: db.shared };
    }
    case "schema": {
      const db = dbFor(q.get("db"));
      const p = findProp(db, q.get("prop") ?? "");
      if (!p) throw new HttpError(404, "object_not_found", `No such property: ${q.get("prop")}`);
      const what = q.get("op");
      if (p.type === "title" && what !== "rename") throw bad("The title property cannot be deleted or retyped.");
      if (what === "delete") {
        db.props = db.props.filter((x) => x !== p);
        for (const pg of S.pages) delete pg.vals[p.id];
      } else if (what === "rename") {
        if (!q.get("to")) throw bad("rename needs to=<new name>.");
        p.name = q.get("to");
      } else if (what === "retype") {
        const to = q.get("to");
        if (!DEFAULT_RW.has(to)) throw bad(`retype needs to=<one of ${[...DEFAULT_RW].join(", ")}>.`);
        p.type = to;
        p.cfg = to === "select" || to === "multi_select" ? { options: [] } : to === "status" ? { options: [], groups: [] } : {};
        for (const pg of S.pages) delete pg.vals[p.id];
      } else throw bad("op must be delete, rename or retype.");
      db.edited = now();
      return renderDs(db);
    }
    case "clock": clockOffset = n("offset_ms", 0); return { now: new Date(now()).toISOString(), clock_offset_ms: clockOffset };
  }
  throw new HttpError(404, "object_not_found", `No such control: ${op}`);
}

// ---------------------------------------------------------------- server
function send(res, status, obj, headers = {}) {
  const text = JSON.stringify(obj);
  res.writeHead(status, { "content-type": "application/json; charset=utf-8", "content-length": Buffer.byteLength(text), ...headers });
  res.end(text);
}
const errorBody = (e) => ({ object: "error", status: e.status, code: e.code, message: e.message });

function takeToken() {
  const b = S.bucket;
  const t = Date.now();
  b.tokens = Math.min(6, b.tokens + ((t - b.last) / 1000) * 3);
  b.last = t;
  if (b.tokens < 1) return false;
  b.tokens -= 1;
  return true;
}
const rateLimited = () =>
  new HttpError(429, "rate_limited", "You have been rate limited. Please try again in a few seconds.", { "retry-after": "1" });

const server = http.createServer((req, res) => {
  const chunks = [];
  req.on("data", (c) => chunks.push(c));
  req.on("end", async () => {
    const url = new URL(req.url, "http://127.0.0.1");
    try {
      if (url.pathname.startsWith("/control/")) return send(res, 200, control(url));
    } catch (e) {
      if (e instanceof HttpError) return send(res, e.status, errorBody(e), e.headers);
      return send(res, 500, { error: String(e?.stack ?? e) });
    }
    const raw = Buffer.concat(chunks).toString();
    let body;
    let badJson = false;
    if (raw.trim() !== "") {
      try { body = JSON.parse(raw); } catch { badJson = true; body = raw; }
    }
    const entry = { time: new Date(now()).toISOString(), method: req.method, path: url.pathname + url.search, body: body ?? null, status: null };
    S.log.push(entry);
    const fail = (e) => {
      entry.status = e.status;
      send(res, e.status, errorBody(e), e.headers);
    };
    if (S.offline) {
      entry.status = "offline";
      return req.socket.destroy();
    }
    const isAdd = req.method === "POST" && url.pathname.replace(/\/+$/, "") === "/v1/pages";
    let lostAnswer = false;
    try {
      if (S.fail.mode === "lost" && S.fail.times > 0 && isAdd) {
        S.fail.times -= 1;
        if (S.fail.times === 0) S.fail.mode = null;
        lostAnswer = true;
      } else if (S.fail.times > 0 && S.fail.mode && S.fail.mode !== "lost") {
        const mode = S.fail.mode;
        S.fail.times -= 1;
        if (S.fail.times === 0) S.fail.mode = null;
        if (mode === "drop") {
          entry.status = "dropped";
          return req.socket.destroy();
        }
        const e = {
          http: new HttpError(503, "service_unavailable", "Notion is unavailable right now (mock failure)."),
          unauthorized: new HttpError(401, "unauthorized", "API token is invalid."),
          notfound: new HttpError(404, "object_not_found", "Could not find the object (mock failure)."),
          validation: new HttpError(400, "validation_error", "The request was refused (mock failure)."),
          ratelimit: rateLimited(),
        }[mode];
        return fail(e);
      }
      if (S.slowMs > 0) await new Promise((r) => setTimeout(r, S.slowMs));
      if (S.rl && !takeToken()) return fail(rateLimited());
      const auth = req.headers.authorization ?? "";
      if (auth !== `Bearer ${TOKEN}`) return fail(new HttpError(401, "unauthorized", "API token is invalid."));
      const version = req.headers["notion-version"];
      if (version === undefined) {
        return fail(new HttpError(400, "missing_version", "Notion-Version header failed validation: Notion-Version header should be defined, instead was `undefined`."));
      }
      if (version !== VERSION) {
        return fail(new HttpError(400, "invalid_request", `Notion-Version header failed validation: Notion-Version header should be \`${VERSION}\` (the only version this mock speaks), instead was \`${version}\`.`));
      }
      if (badJson) return fail(new HttpError(400, "invalid_json", "Error parsing JSON body."));
      const out = route(req.method, url, body);
      out.request_id = crypto.randomUUID();
      entry.status = 200;
      if (lostAnswer) {
        entry.status = "lost";
        return req.socket.destroy();
      }
      send(res, 200, out);
    } catch (e) {
      if (e instanceof HttpError) return fail(e);
      entry.status = 500;
      send(res, 500, { object: "error", status: 500, code: "internal_server_error", message: String(e?.stack ?? e) });
    }
  });
});

seed();
server.listen(PORT, "127.0.0.1", () => {
  console.log(`Mock Notion API on http://127.0.0.1:${server.address().port}  (token ${TOKEN}, Notion-Version ${VERSION}${DEMO ? ", demo data" : ""})`);
});
