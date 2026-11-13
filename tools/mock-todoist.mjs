// A stand-in for the Todoist API v1, for testing Tickpane without a real account.
// Nothing here talks to Todoist.
//   node mock-todoist.mjs [port] [demo]   (port 0 picks a free one and prints it)
// Accepts the token "test-token" and keeps everything in memory. Its tasks are
// made to try odd cases; with "demo" it starts with ordinary-looking tasks
// instead, three of them completed earlier today, for pictures such as the
// README's (tools/screenshots.ps1).
//
// What it understands
//   POST /api/v1/sync          reads (sync_token, resource_types) and commands
//                              (item_close, item_update, item_move, item_uncomplete,
//                              item_update_date_complete) in one request
//   GET  /api/v1/tasks/filter  the queries "p1" and "@phone"; "bad..." is refused
//   POST /api/v1/tasks/quick   Quick Add: today/tomorrow, a time, #Project, @label, p1-p4.
//                              With an X-Request-Id header already seen in this run it
//                              adds nothing and answers 200 with the task the first
//                              request made (Todoist's real answer to a repeat is not
//                              documented; this is the likely one). Without the header
//                              every request adds a task, as before. Every quick add is
//                              logged in /control/log with its "requestId", and a repeat
//                              also with "repeatOf".
//   GET  /api/v1/tasks/completed/by_completion_date
//                              since (included) to until (left out), both RFC 3339
//                              instants; limit (50, at most 200) and cursor
//
// Control endpoints (GET, no token), for driving tests
//   /control/add       a new urgent task due today, as if added from another app
//   /control/complete  completes "Water the plants" elsewhere
//   /control/fail?mode=command|http|drop|lost|unauthorized&times=1
//                      makes the next write fail: Todoist refuses each command,
//                      answers 503, the connection drops before anything is
//                      done, the commands are carried out and the answer lost,
//                      or the token is turned down (401) for that one request.
//                      "lost" also applies to POST /api/v1/tasks/quick: the task
//                      is added and the connection dropped without an answer
//   /control/echo?on=0 leaves the changed tasks out of the answer to a write
//                      (they arrive with the next sync instead); on=bare answers
//                      a write with "full_sync": true and nothing else, the way
//                      Todoist answers commands sent on their own; on=1 restores
//   /control/offline?on=1|0   on=1 makes every non-control request fail as if the
//                      network were down (the socket is destroyed, no answer);
//                      on=0 ends it. Shown in /control/state as "offline"
//   /control/slow?ms=N delays every answer to a write by N milliseconds
//   /control/refuse?id=T   Todoist refuses every change to the task with that
//                      id from now on, and carries out the others in the same
//                      request; id= alone lifts all such refusals
//   /control/overdue   three more overdue tasks: one with a time of day, one
//                      that repeats, one fixed to a time zone
//   /control/due-soon?minutes=N|seconds=N[&id=T][&fixed=1][&repeat=1]
//                      a task due that long from now ("r1" unless an id is
//                      given; an existing one is moved), as if added on the
//                      phone: a floating time, or with fixed=1 an instant in
//                      UTC fixed to Europe/Madrid; repeat=1 makes it "every day"
//   /control/reschedule?id=T&minutes=N   moves a task to that long from now, elsewhere
//   /control/done-elsewhere?id=T   completes a task elsewhere: it goes to the
//                      history (a repeating one moves to its next date)
//   /control/completed?mode=ok|403|500|drop   how the completed-tasks endpoint
//                      answers from now on: normally, refused as a plan limit
//                      might be, a server error, or a dropped connection
//   /control/history   the completed tasks the mock holds
//   /control/state     the open tasks as the mock holds them
//   /control/log       the writes received so far, with their bodies
//   /control/reset     back to the starting tasks
import http from "node:http";

const PORT = Number(process.argv[2] ?? 8787);
const DEMO = process.argv[3] === "demo";
const TOKEN = "test-token";
let offline = false;
/** X-Request-Id -> the task the first request with it made. Kept for the whole run (not reset). */
const requestIds = new Map();

const pad = (n) => String(n).padStart(2, "0");
const dayOf = (d) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
function day(offset) {
  const d = new Date();
  d.setDate(d.getDate() + offset);
  return dayOf(d);
}
const due = (date, extra = {}) => ({ date, string: "", is_recurring: false, timezone: null, lang: "en", ...extra });

const project = (id, name, color, extra = {}) => ({
  id, name, color, parent_id: null, child_order: 0, inbox_project: false, is_archived: false, is_deleted: false, ...extra,
});
const projects = [
  project("inbox", "Inbox", "grey", { inbox_project: true }),
  project("home", "Home", "lime_green", { child_order: 1 }),
  project("work", "Work", "blue", { child_order: 2 }),
  project("launch", "Website launch", "grape", { parent_id: "work", child_order: 1 }),
  project("personal", "Personal", "salmon", { child_order: 3 }),
];
const sections = [
  { id: "s-later", project_id: "launch", name: "Later", section_order: 2, is_archived: false, is_deleted: false },
  { id: "s-now", project_id: "launch", name: "This week", section_order: 1, is_archived: false, is_deleted: false },
];
const labels = [
  { id: "l1", name: "phone", color: "red", is_deleted: false },
  { id: "l2", name: "errand", color: "teal", is_deleted: false },
];
const filters = [
  { id: "f1", name: "Urgent", query: "p1", color: "red", item_order: 1, is_deleted: false, is_favorite: false },
  { id: "f2", name: "Phone calls", query: "@phone", color: "blue", item_order: 2, is_deleted: false, is_favorite: false },
];

const item = (id, content, project_id, extra = {}) => ({
  id, content, description: "", project_id, section_id: null, parent_id: null, child_order: 0, day_order: -1,
  priority: 1, due: null, labels: [], checked: false, is_deleted: false, user_id: "1", ...extra,
});
function baseItems() {
  return DEMO ? demoItems() : testItems();
}

// What a week of someone's tasks might look like, for pictures.
function demoItems() {
  return [
    item("d1", "Send the invoice to Acme", "work", { priority: 3, due: due(day(-2)), child_order: 1 }),
    item("d2", "Renew the car insurance", "home", { priority: 4, due: due(day(-1)), labels: ["errand"], child_order: 1 }),
    item("d3", "Team stand-up", "work", { due: due(`${day(0)}T09:30:00`, { string: "every weekday 9:30", is_recurring: true }), child_order: 2 }),
    item("d4", "Review the quarterly report", "work", { priority: 3, due: due(`${day(0)}T14:00:00`), child_order: 3 }),
    item("d5", "Plan the product launch", "launch", {
      section_id: "s-now",
      priority: 4,
      due: due(day(0)),
      child_order: 1,
      description: [
        "Launch is on **Friday**. Go through the press kit with Maria and agree on the [final brief](https://example.com/brief).",
        "- Slides: https://example.com/launch-slides",
        "- Budget approved",
      ].join("\n"),
    }),
    item("d6", "Draft the announcement", "launch", { section_id: "s-now", parent_id: "d5", due: due(day(1)), child_order: 1 }),
    item("d7", "Book the photographer", "launch", { section_id: "s-now", parent_id: "d5", due: due(day(2)), child_order: 2 }),
    item("d8", "Update the pricing page", "launch", { section_id: "s-now", parent_id: "d5", child_order: 3 }),
    item("d9", "Call the dentist for a check-up", "personal", { priority: 2, due: due(`${day(0)}T17:00:00`), labels: ["phone"], child_order: 1 }),
    item("d10", "Water the plants", "home", { due: due(day(0), { string: "every day", is_recurring: true }), child_order: 2 }),
    item("d11", "Buy a birthday present for Ana", "personal", { due: due(day(1)), labels: ["errand"], child_order: 2 }),
    item("d12", "Book train tickets for the weekend", "personal", { due: due(day(3)), child_order: 3 }),
    item("d13", "Renew the domain", "launch", { section_id: "s-later", due: due(day(6)), child_order: 1 }),
    item("d14", "Try the new running route", "personal", { child_order: 4 }),
    item("d15", "Learn the cello", "inbox", { child_order: 1 }),
  ];
}

// Odd cases, for tests.
function testItems() {
  return [
    item("t1", "Renew passport", "home", { priority: 4, due: due(day(-2)), labels: ["errand"], child_order: 1 }),
    item("t2", "Reply to **Maria** about the [contract](https://example.com/c)", "work", { priority: 3, due: due(day(-1)), child_order: 1 }),
    item("t3", "Stand-up call", "work", { priority: 2, due: due(`${day(0)}T09:30:00`, { string: "every weekday 9:30", is_recurring: true }), labels: ["phone"], child_order: 2 }),
    item("t4", "Call dentist", "home", { priority: 4, due: due(`${day(0)}T23:30:00`), labels: ["phone"], child_order: 2 }),
    item("t5", "Water the plants", "home", { due: due(day(0), { string: "every day", is_recurring: true }), child_order: 3 }),
    item("t6", "Plan the launch checklist, with a deliberately long title that should wrap onto a second line and then be cut off cleanly", "launch", {
      section_id: "s-now",
      due: due(day(0)),
      child_order: 1,
      // Markdown as people write it, with what must never turn into a link or into HTML.
      description: [
        "## Before launch",
        "Check the **press kit** and the [brief](https://example.com/brief) with _Maria_.",
        "- Photos: https://example.com/photos/launch_2026 (shared folder).",
        "- Keep snake_case_names and a_b_c as they are.",
        "Not links: [run me](javascript:alert(1)), file:///C:/Windows/win.ini and <b>not bold</b>.",
        "Unicode: https://ro.wikipedia.org/wiki/Bucureşti",
      ].join("\n"),
    }),
    item("t7", "Draft announcement", "launch", { section_id: "s-now", parent_id: "t6", due: due(day(1)), child_order: 1 }),
    item("t8", "Book photographer", "launch", { section_id: "s-now", parent_id: "t6", child_order: 2 }),
    item("t9", "Buy birthday present", "home", { due: due(day(1)), labels: ["errand", "gift"], child_order: 4 }),
    item("t10", "Quarterly report", "work", { priority: 3, due: due(`${day(3)}T14:00:00Z`, { timezone: "Europe/Madrid" }), child_order: 3 }),
    item("t11", "Renew domain", "launch", { section_id: "s-later", due: due(day(6)), child_order: 1 }),
    item("t12", "Outside the seven days", "work", { due: due(day(9)), child_order: 4 }),
    item("t13", "Read that book", "inbox", { child_order: 1 }),
    item("t14", "Learn the cello", "home", { child_order: 5 }),
    // Belongs to a project that is not in the project list (archived): must never be shown.
    item("t15", "Task in an archived project", "archived", { due: due(day(0)) }),
    // Todoist does not let a task starting with "* " be completed.
    item("t16", "* Someday", "home", { child_order: 6 }),
    // An object the client cannot read: must be skipped without breaking the sync.
    { content: "No id on this one" },
  ];
}

let items = baseItems();
// Changed tasks waiting for the next incremental sync, one entry per task.
let pending = [];
let counter = 0;
let nextId = 100;
// Command ids already carried out and how they fared: a repeated command is not run twice.
const done = new Map();
const log = [];
const faults = [];
// How a write is answered: "on" with the tasks it changed, "off" without them,
// "bare" as if the commands had been sent on their own.
let echo = "on";
let slowMs = 0;
// Ids of the tasks every change to which is refused.
const refusing = new Set();
// Completed tasks, oldest first: each a copy of the task as it was, and when.
// A repeating task's completion is here too, with the date that was done.
let history = baseHistory();

/** The demo has a few tasks done earlier today, for the pictures of "done today"; the test tasks have none. */
function baseHistory() {
  if (!DEMO) return [];
  const now = Date.now();
  const midnight = new Date();
  midnight.setHours(0, 1, 0, 0);
  const earlier = (minutes) => new Date(Math.max(now - minutes * 60_000, midnight.getTime())).toISOString().replace(/\.\d{3}Z$/, ".000000Z");
  return [
    { task: item("d20", "Pay the electricity bill", "home"), completed_at: earlier(190) },
    { task: item("d21", "Send the slides to Maria", "work"), completed_at: earlier(95) },
    { task: item("d22", "Book a table for Friday", "personal"), completed_at: earlier(25) },
  ];
}
// How the completed-tasks endpoint answers: "ok", "403", "500" or "drop".
let completedMode = "ok";

/** Puts a completion in the history: the task as it was just before. */
function remember(task) {
  history.push({ task: structuredClone(task), completed_at: new Date().toISOString().replace(/\.\d{3}Z$/, ".000000Z") });
}

/** Local wall-clock time as Todoist writes a floating time, to the second. */
function floating(date) {
  return `${dayOf(date)}T${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
}

/** Completes a task as Todoist's apps do: a repeating one moves on, any other goes to the history with its subtasks. */
function close(task) {
  remember(task);
  if (task.due?.is_recurring) {
    task.due = { ...task.due, date: nextOccurrence(task.due) };
    changed(task);
    return;
  }
  for (const each of [task, ...descendants(task.id)]) {
    if (each !== task) remember(each);
    items = items.filter((other) => other !== each);
    changed({ ...each, checked: true });
  }
}

/** Brings a completed task back, and the completed tasks it is under: last in their parent or project. */
function uncomplete(id) {
  const record = [...history].reverse().find((each) => each.task.id === id);
  if (!record) throw refusal("ITEM_NOT_FOUND", "Item not found");
  const chain = [];
  for (let current = record.task; current; ) {
    if (!find(current.id)) chain.unshift(current);
    const parent = current.parent_id;
    current = parent && !find(parent) ? [...history].reverse().find((each) => each.task.id === parent)?.task : null;
  }
  for (const each of chain) {
    const siblings = items.filter((other) => other.project_id === each.project_id && other.parent_id === each.parent_id);
    const back = { ...structuredClone(each), checked: false, child_order: Math.max(0, ...siblings.map((other) => other.child_order ?? 0)) + 1 };
    items.push(back);
    changed(back);
    history = history.filter((other) => other.task.id !== each.id);
  }
}

/** Queues a task's present state for the next incremental sync. */
function changed(task) {
  pending = pending.filter((each) => each.id !== task.id);
  pending.push(structuredClone(task));
}

const find = (id) => items.find((each) => each.id === id);

function descendants(id) {
  const direct = items.filter((each) => each.parent_id === id);
  return direct.flatMap((each) => [each, ...descendants(each.id)]);
}

const refusal = (error_tag, error, extra = {}) => ({ error_tag, error_code: 20, error, http_code: 400, error_extra: extra });

// The three shapes the documentation gives: a day, a wall-clock time, an instant in UTC.
const DATE = /^\d{4}-\d{2}-\d{2}(T\d{2}:\d{2}:\d{2}(\.\d+)?Z?)?$/;

/** The next date of a repeating task: the day after today (or after its date, if later), on a weekday if the rule says so. */
function nextOccurrence(current) {
  const today = new Date();
  const [year, month, date] = current.date.slice(0, 10).split("-").map(Number);
  const from = new Date(Math.max(new Date(year, month - 1, date).getTime(), new Date(today.getFullYear(), today.getMonth(), today.getDate()).getTime()));
  do {
    from.setDate(from.getDate() + 1);
  } while (/weekday/.test(current.string) && (from.getDay() === 0 || from.getDay() === 6));
  return dayOf(from) + current.date.slice(10);
}

function dueFrom(input) {
  if (typeof input !== "object" || Array.isArray(input)) throw refusal("INVALID_ARGUMENT_VALUE", "Invalid argument value", { argument: "due" });
  if (typeof input.date === "string") {
    if (!DATE.test(input.date)) throw refusal("INVALID_ARGUMENT_VALUE", "Invalid date format", { argument: "due" });
    return {
      date: input.date,
      timezone: input.timezone ?? null,
      string: input.string ?? input.date,
      lang: input.lang ?? "en",
      is_recurring: input.is_recurring ?? false,
    };
  }
  throw refusal("INVALID_ARGUMENT_VALUE", "Date is invalid", { argument: "due" });
}

function execute({ type, args = {} }) {
  if (refusing.has(args.id)) throw refusal("FORBIDDEN", "You are not allowed to change this task");
  if (type === "item_uncomplete") {
    // An open task that does not repeat has nothing to take back.
    if (find(args.id) && !find(args.id).due?.is_recurring) return;
    return uncomplete(args.id);
  }

  const task = find(args.id);
  if (!task) throw refusal("ITEM_NOT_FOUND", "Item not found");

  if (type === "item_close") {
    close(task);
    return;
  }

  if (type === "item_update_date_complete") {
    if (!task.due?.is_recurring) throw refusal("INVALID_ARGUMENT_VALUE", "The task does not repeat", { argument: "id" });
    if (args.is_forward === false || args.is_forward === 0) {
      // "Undo": back to the date given, and that completion leaves the history.
      if (args.due) task.due = { ...dueFrom(args.due), is_recurring: true, string: args.due.string ?? task.due.string };
      const latest = history.findLastIndex((each) => each.task.id === task.id);
      if (latest !== -1) history.splice(latest, 1);
      changed(task);
    } else {
      remember(task);
      task.due = args.due ? { ...dueFrom(args.due), is_recurring: true } : { ...task.due, date: nextOccurrence(task.due) };
      changed(task);
    }
    return;
  }

  if (type === "item_update") {
    const known = ["id", "content", "priority", "due"];
    const unknown = Object.keys(args).find((key) => !known.includes(key));
    if (unknown) throw refusal("INVALID_ARGUMENT", "Invalid argument", { argument: unknown });
    if ("content" in args) {
      if (typeof args.content !== "string" || args.content.trim() === "") throw refusal("INVALID_ARGUMENT_VALUE", "Invalid argument value", { argument: "content" });
      task.content = args.content;
    }
    if ("priority" in args) {
      if (![1, 2, 3, 4].includes(args.priority)) throw refusal("INVALID_ARGUMENT_VALUE", "Invalid argument value", { argument: "priority" });
      task.priority = args.priority;
    }
    if ("due" in args) task.due = args.due === null ? null : dueFrom(args.due);
    changed(task);
    return;
  }

  if (type === "item_move") {
    const targets = ["project_id", "section_id", "parent_id"].filter((key) => key in args);
    if (targets.length !== 1) throw refusal("INVALID_ARGUMENT", "Only one of parent_id, section_id or project_id must be set");
    if (targets[0] !== "project_id") throw refusal("NOT_IMPLEMENTED", "The mock only moves tasks between projects");
    if (!projects.some((each) => each.id === args.project_id)) throw refusal("PROJECT_NOT_FOUND", "Project not found");
    const last = Math.max(0, ...items.filter((each) => each.project_id === args.project_id && !each.parent_id).map((each) => each.child_order ?? 0));
    Object.assign(task, { project_id: args.project_id, section_id: null, parent_id: null, child_order: last + 1 });
    changed(task);
    for (const each of descendants(task.id)) {
      Object.assign(each, { project_id: args.project_id, section_id: null });
      changed(each);
    }
    return;
  }

  throw refusal("INVALID_COMMAND", `Unknown command ${type}`);
}

/** A small part of what Quick Add reads out of a line of text. What it cannot read stays in the name. */
function quickAdd(text) {
  let rest = ` ${text} `;
  const take = (pattern) => {
    const match = pattern.exec(rest);
    if (match) rest = rest.replace(match[0], " ");
    return match;
  };

  const added = item(`q${nextId++}`, "", "inbox", { child_order: 99 });
  for (const match of [...rest.matchAll(/\s#(\S+)/g)]) {
    const named = projects.find((each) => each.name.replace(/\s/g, "").toLowerCase() === match[1].replace(/\\/g, "").toLowerCase());
    if (named) {
      added.project_id = named.id;
      rest = rest.replace(match[0], " ");
    }
  }
  for (const match of [...rest.matchAll(/\s@(\S+)/g)]) {
    added.labels.push(match[1]);
    rest = rest.replace(match[0], " ");
  }
  const priority = take(/\s(?:p|!!)([1-4])(?=\s)/i);
  if (priority) added.priority = 5 - Number(priority[1]);

  const when = take(/\s(today|tod|tomorrow|tom)(?=\s)/i);
  const time = take(/\s(?:at\s+)?(\d{1,2})(?::(\d{2}))?\s*(am|pm)(?=\s)/i) ?? take(/\s(?:at\s+)?(\d{1,2}):(\d{2})(?=\s)/);
  if (when || time) {
    let date = day(when && /^tom/i.test(when[1]) ? 1 : 0);
    if (time) {
      let hour = Number(time[1]);
      if (time[3]) hour = (hour % 12) + (time[3].toLowerCase() === "pm" ? 12 : 0);
      date += `T${pad(hour)}:${pad(Number(time[2] ?? 0))}:00`;
    }
    added.due = due(date, { string: [when?.[0], time?.[0]].filter(Boolean).map((part) => part.trim()).join(" ") });
  }

  added.content = rest.trim().replace(/\s+/g, " ");
  return added;
}

function send(res, status, body) {
  const text = JSON.stringify(body);
  res.writeHead(status, { "content-type": "application/json", "content-length": Buffer.byteLength(text) });
  res.end(text);
}

function readBody(req) {
  return new Promise((resolve) => {
    let text = "";
    req.on("data", (chunk) => (text += chunk));
    req.on("end", () => resolve(text));
  });
}

const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

function control(path, url, res) {
  if (path === "/control/add") {
    const added = item("t-new", "Added by an AI chat", "inbox", { priority: 4, due: due(day(0)), child_order: 9 });
    items.push(added);
    changed(added);
    console.log("control: queued a new task");
  } else if (path === "/control/complete") {
    const t5 = find("t5");
    if (t5) remember(t5);
    items = items.filter((each) => each.id !== "t5");
    changed(item("t5", "Water the plants", "home", { checked: true }));
    console.log("control: queued a completion");
  } else if (path === "/control/due-soon") {
    const seconds = Number(url.searchParams.get("seconds") ?? 0) + 60 * Number(url.searchParams.get("minutes") ?? 0);
    const id = url.searchParams.get("id") ?? "r1";
    const when = new Date(Date.now() + seconds * 1000);
    const fixed = url.searchParams.get("fixed") === "1";
    const repeat = url.searchParams.get("repeat") === "1";
    const date = fixed ? when.toISOString().replace(/\.\d{3}Z$/, "Z") : floating(when);
    const dueNow = due(date, { timezone: fixed ? "Europe/Madrid" : null, string: repeat ? "every day" : "soon", is_recurring: repeat });
    const existing = find(id);
    if (existing) existing.due = dueNow;
    else items.push(item(id, `Reminder test ${id}`, "home", { due: dueNow, child_order: 20 }));
    changed(find(id));
    console.log(`control: ${id} is due at ${date}`);
    return send(res, 200, find(id));
  } else if (path === "/control/reschedule") {
    const task = find(url.searchParams.get("id"));
    if (!task) return send(res, 404, { error: "No such task" });
    const when = new Date(Date.now() + 60_000 * Number(url.searchParams.get("minutes") ?? 0));
    task.due = due(floating(when), { string: task.due?.string ?? "", is_recurring: task.due?.is_recurring ?? false });
    changed(task);
    console.log(`control: ${task.id} moved to ${task.due.date}`);
    return send(res, 200, task);
  } else if (path === "/control/done-elsewhere") {
    const task = find(url.searchParams.get("id"));
    if (!task) return send(res, 404, { error: "No such task" });
    close(task);
    console.log(`control: ${task.id} completed elsewhere`);
  } else if (path === "/control/completed") {
    completedMode = url.searchParams.get("mode") ?? "ok";
    console.log(`control: the completed tasks are answered: ${completedMode}`);
  } else if (path === "/control/history") {
    return send(res, 200, history);
  } else if (path === "/control/fail") {
    const mode = url.searchParams.get("mode") ?? "command";
    const times = Number(url.searchParams.get("times") ?? 1);
    for (let count = 0; count < times; count++) faults.push(mode);
    console.log(`control: the next ${times} write(s) will fail (${mode})`);
  } else if (path === "/control/offline") {
    offline = url.searchParams.get("on") === "1";
    console.log(`control: offline ${offline}`);
  } else if (path === "/control/echo") {
    echo = { 0: "off", bare: "bare" }[url.searchParams.get("on")] ?? "on";
    console.log(`control: answers to writes: echo ${echo}`);
  } else if (path === "/control/slow") {
    slowMs = Number(url.searchParams.get("ms") ?? 0);
    console.log(`control: writes are answered after ${slowMs} ms`);
  } else if (path === "/control/refuse") {
    const id = url.searchParams.get("id") ?? "";
    if (id === "") refusing.clear();
    else refusing.add(id);
    console.log(`control: refusing changes to ${[...refusing].join(", ") || "no task"}`);
  } else if (path === "/control/overdue") {
    const more = [
      item("o1", "Pay the electricity bill", "home", { due: due(`${day(-1)}T18:00:00`), child_order: 7 }),
      item("o2", "Take vitamins", "personal", { due: due(day(-2), { string: "every day", is_recurring: true }), child_order: 1 }),
      item("o3", "Send the invoice", "work", { priority: 3, due: due(`${day(-3)}T14:00:00Z`, { timezone: "Europe/Madrid" }), child_order: 5 }),
    ];
    for (const each of more) {
      if (find(each.id)) continue;
      items.push(each);
      changed(each);
    }
    console.log("control: queued three more overdue tasks");
  } else if (path === "/control/state") {
    return send(res, 200, { items: items.filter((each) => each.id), pending: pending.length, offline });
  } else if (path === "/control/log") {
    return send(res, 200, log);
  } else if (path === "/control/reset") {
    items = baseItems();
    pending = [];
    faults.length = 0;
    log.length = 0;
    done.clear();
    refusing.clear();
    history = baseHistory();
    completedMode = "ok";
    offline = false;
    echo = "on";
    slowMs = 0;
    console.log("control: reset");
  } else {
    return send(res, 404, { error: "Unknown control endpoint" });
  }
  send(res, 200, { ok: true });
}

const server = http.createServer(async (req, res) => {
  const url = new URL(req.url, `http://${req.headers.host}`);
  const path = url.pathname;

  if (path.startsWith("/control/")) return control(path, url, res);

  if (offline) {
    console.log(`${req.method} ${path} -> offline, connection dropped`);
    return req.socket.destroy();
  }

  if (req.headers.authorization !== `Bearer ${TOKEN}`) {
    console.log(`${req.method} ${path} -> 401`);
    return send(res, 401, { error: "Unauthorized", http_code: 401 });
  }

  if (req.method === "POST" && path === "/api/v1/sync") {
    const request = JSON.parse((await readBody(req)) || "{}");
    const commands = request.commands ?? [];
    let fault = null;
    if (commands.length > 0) {
      log.push({ at: new Date().toISOString(), path, body: request });
      fault = faults.shift() ?? null;
      if (slowMs > 0) await wait(slowMs);
      if (fault === "drop") {
        console.log(`POST ${path} ${commands.length} command(s) -> connection dropped`);
        return req.socket.destroy();
      }
      if (fault === "http") {
        console.log(`POST ${path} ${commands.length} command(s) -> 503`);
        return send(res, 503, { error: "Service unavailable", http_code: 503 });
      }
      if (fault === "unauthorized") {
        console.log(`POST ${path} ${commands.length} command(s) -> 401`);
        return send(res, 401, { error: "Unauthorized", http_code: 401 });
      }
    }

    const sync_status = {};
    for (const command of commands) {
      if (!done.has(command.uuid)) {
        let status = "ok";
        try {
          if (fault === "command") throw refusal("ITEM_NOT_FOUND", "Item not found");
          execute(command);
        } catch (error) {
          if (!error.error_tag) throw error;
          status = error;
        }
        done.set(command.uuid, status);
      }
      sync_status[command.uuid] = done.get(command.uuid);
      console.log(`  ${command.type} ${JSON.stringify(command.args)} -> ${sync_status[command.uuid] === "ok" ? "ok" : sync_status[command.uuid].error}`);
    }
    if (fault === "lost") {
      console.log(`POST ${path} ${commands.length} command(s) carried out -> answer lost`);
      return req.socket.destroy();
    }

    const answer = { sync_token: `s${++counter}`, temp_id_mapping: {} };
    if (commands.length > 0) answer.sync_status = sync_status;
    // Commands sent on their own are answered without any resources, as in Todoist's
    // examples. With `echo` set to "bare", so are commands sent along with a sync.
    const bare = commands.length > 0 && echo === "bare";
    const reads = !bare && Array.isArray(request.resource_types) && request.resource_types.length > 0;
    answer.full_sync = !reads || request.sync_token === "*";
    if (reads) {
      const full = request.sync_token === "*";
      // With `echo` off, what the commands changed stays queued for the next sync.
      const hold = commands.length > 0 && echo === "off" && !full;
      const delivered = full ? items : hold ? [] : pending;
      if (!hold) pending = [];
      Object.assign(answer, {
        items: delivered,
        projects: full ? projects : [],
        sections: full ? sections : [],
        labels: full ? labels : [],
        filters: full ? filters : [],
      });
      console.log(`POST ${path} sync_token=${request.sync_token} ${commands.length} command(s) -> ${full ? "full" : "incremental"}, ${delivered.length} item(s)`);
    } else {
      console.log(`POST ${path} ${commands.length} command(s), nothing read`);
    }
    return send(res, 200, answer);
  }

  if (req.method === "POST" && path === "/api/v1/tasks/quick") {
    const request = JSON.parse((await readBody(req)) || "{}");
    const requestId = req.headers["x-request-id"] ?? null;
    const earlier = requestId ? requestIds.get(requestId) : null;
    log.push({ at: new Date().toISOString(), path, body: request, requestId, ...(earlier ? { repeatOf: requestId } : {}) });
    const fault = faults.shift() ?? null;
    if (slowMs > 0) await wait(slowMs);
    if (fault === "drop") {
      console.log(`POST ${path} -> connection dropped`);
      return req.socket.destroy();
    }
    if (fault === "unauthorized") {
      console.log(`POST ${path} -> 401`);
      return send(res, 401, { error: "Unauthorized", http_code: 401 });
    }
    if (fault && fault !== "lost") {
      console.log(`POST ${path} -> 503`);
      return send(res, 503, { error: "Service unavailable", http_code: 503 });
    }
    if (typeof request.text !== "string" || request.text.trim() === "") {
      return send(res, 400, { error: "Text is required", error_tag: "INVALID_ARGUMENT_VALUE", http_code: 400 });
    }
    if (earlier) {
      console.log(`POST ${path} X-Request-Id ${requestId} seen before -> the first task again, nothing added`);
      if (fault === "lost") return req.socket.destroy();
      return send(res, 200, earlier);
    }
    const added = quickAdd(request.text);
    items.push(added);
    changed(added);
    if (requestId) requestIds.set(requestId, added);
    console.log(`POST ${path} ${JSON.stringify(request.text)} -> ${JSON.stringify({ content: added.content, project_id: added.project_id, priority: added.priority, due: added.due?.date ?? null, labels: added.labels })}`);
    if (fault === "lost") return req.socket.destroy();
    return send(res, 200, added);
  }

  if (req.method === "GET" && path === "/api/v1/tasks/filter") {
    const query = url.searchParams.get("query") ?? "";
    console.log(`GET ${path} query=${JSON.stringify(query)}`);
    if (query.startsWith("bad")) {
      return send(res, 400, { error: "Invalid search query", error_tag: "INVALID_SEARCH_QUERY", http_code: 400 });
    }
    const open = items.filter((each) => each.id && each.project_id !== "archived");
    let results = [];
    if (query === "p1") results = open.filter((each) => each.priority === 4);
    else if (query === "@phone") results = open.filter((each) => each.labels.includes("phone"));
    return send(res, 200, { results, next_cursor: null });
  }

  if (req.method === "GET" && path === "/api/v1/tasks/completed/by_completion_date") {
    const instant = (name) => {
      const text = url.searchParams.get(name) ?? "";
      return /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?(Z|[+-]\d{2}:\d{2})$/.test(text) ? Date.parse(text) : NaN;
    };
    const [since, until] = [instant("since"), instant("until")];
    const limit = Math.min(200, Number(url.searchParams.get("limit") ?? 50));
    const offset = Number(/^c(\d+)\.x$/.exec(url.searchParams.get("cursor") ?? "")?.[1] ?? 0);
    console.log(`GET ${path} since=${url.searchParams.get("since")} until=${url.searchParams.get("until")} -> ${completedMode}`);
    if (completedMode === "drop") return req.socket.destroy();
    if (completedMode === "403") return send(res, 403, { error: "Forbidden", error_tag: "FORBIDDEN", http_code: 403 });
    if (completedMode === "500") return send(res, 500, { error: "Internal server error", http_code: 500 });
    if (Number.isNaN(since) || Number.isNaN(until) || until <= since) {
      return send(res, 400, { error: "Invalid date range", error_tag: "INVALID_ARGUMENT_VALUE", http_code: 400 });
    }
    const matching = history
      .filter((each) => Date.parse(each.completed_at) >= since && Date.parse(each.completed_at) < until)
      .reverse()
      .map((each) => ({ ...each.task, checked: true, completed_at: each.completed_at, completed_by_uid: "1" }));
    const page = matching.slice(offset, offset + limit);
    const answer = { items: page };
    if (offset + limit < matching.length) answer.next_cursor = `c${offset + limit}.x`;
    return send(res, 200, answer);
  }

  console.log(`${req.method} ${path} -> 404`);
  send(res, 404, { error: "Not found" });
});

server.listen(PORT, "127.0.0.1", () => console.log(`mock Todoist API on http://127.0.0.1:${server.address().port}${DEMO ? " with the demo tasks" : ""}`));
