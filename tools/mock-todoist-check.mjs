// Checks the parts of tools/mock-todoist.mjs that Tickpane's offline queue relies on:
// the offline switch, a lost answer to a quick add, and X-Request-Id on a quick add.
// Starts the mock on a free port as a child process, prints PASS or FAIL for each
// check and exits non-zero if any failed.   node tools/mock-todoist-check.mjs
// (Not named *.test.* on purpose: vitest would pick that up.)
import { spawn } from "node:child_process";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const child = spawn(process.execPath, [path.join(here, "mock-todoist.mjs"), "0"], { stdio: ["ignore", "pipe", "inherit"] });
let BASE = "";
const started = new Promise((resolve, reject) => {
  child.stdout.on("data", (d) => {
    const m = /on (http:\/\/127\.0\.0\.1:\d+)/.exec(String(d));
    if (m) resolve(m[1]);
  });
  child.on("exit", () => reject(new Error("mock exited early")));
  setTimeout(() => reject(new Error("mock did not start")), 10000);
});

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
const ctl = async (p) => (await fetch(BASE + "/control/" + p)).json();
async function call(method, p, body, headers = {}) {
  const r = await fetch(BASE + p, { method, headers: { authorization: "Bearer test-token", "content-type": "application/json", ...headers }, body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await r.text();
  let json = null;
  try { json = JSON.parse(text); } catch { /* not json */ }
  return { status: r.status, json };
}
const quick = (text, id) => call("POST", "/api/v1/tasks/quick", { text }, id ? { "x-request-id": id } : {});
const fails = async (fn) => { try { await fn(); return false; } catch { return true; } };
const count = async (content) => (await ctl("state")).items.filter((t) => t.content === content).length;

try {
  BASE = await started;

  // --- offline
  check("state shows offline false at first", (await ctl("state")).offline === false);
  await ctl("offline?on=1");
  check("state shows offline true", (await ctl("state")).offline === true);
  check("offline: a sync gets no answer", await fails(() => call("POST", "/api/v1/sync", { sync_token: "*", resource_types: ["items"] })));
  check("offline: a quick add gets no answer", await fails(() => quick("Offline add")));
  check("offline: even a request with a bad token gets no answer", await fails(() => fetch(BASE + "/api/v1/sync", { method: "POST", body: "{}" })));
  check("offline: controls keep working", Array.isArray((await ctl("state")).items));
  await ctl("offline?on=0");
  check("offline off: a sync is answered again", (await call("POST", "/api/v1/sync", { sync_token: "*", resource_types: ["items"] })).status === 200);
  check("offline: the dropped quick add made no task", (await count("Offline add")) === 0);
  await ctl("offline?on=1");
  await ctl("reset");
  check("reset ends offline", (await ctl("state")).offline === false);

  // --- X-Request-Id
  const a = await quick("Buy milk today", "req-1");
  check("quick add with a request id adds a task", a.status === 200 && a.json.content === "Buy milk" && (await count("Buy milk")) === 1);
  const b = await quick("Buy milk today", "req-1");
  check("the same request id again: 200 with the first task, nothing added", b.status === 200 && b.json.id === a.json.id && (await count("Buy milk")) === 1);
  const b2 = await quick("Different text entirely", "req-1");
  check("a repeated id answers with the first task even if the text differs", b2.status === 200 && b2.json.id === a.json.id && (await count("Different text entirely")) === 0);
  const c = await quick("Buy milk today", "req-2");
  check("another request id adds another task", c.status === 200 && c.json.id !== a.json.id && (await count("Buy milk")) === 2);
  const d1 = await quick("No header task");
  const d2 = await quick("No header task");
  check("without the header every request adds a task", d1.json.id !== d2.json.id && (await count("No header task")) === 2);
  const log = await ctl("log");
  const quickLog = log.filter((e) => e.path === "/api/v1/tasks/quick");
  check("the log shows the request ids and marks the repeats", quickLog[0].requestId === "req-1" && !quickLog[0].repeatOf && quickLog[1].repeatOf === "req-1" && quickLog[2].repeatOf === "req-1" && quickLog[3].requestId === "req-2" && quickLog[4].requestId === null);

  // --- lost answer on a quick add
  await ctl("fail?mode=lost&times=1");
  const lost = await fails(() => quick("Lost answer", "req-3"));
  check("lost: the quick add gets no answer", lost);
  check("lost: but the task was added", (await count("Lost answer")) === 1);
  const retry = await quick("Lost answer", "req-3");
  check("lost: the retry with the same id adds nothing and returns the task", retry.status === 200 && retry.json.content === "Lost answer" && (await count("Lost answer")) === 1);
  check("lost is one-shot", (await quick("After lost", "req-4")).status === 200);
  await ctl("fail?mode=lost&times=1");
  check("lost on a repeat of a known id: answer lost, still one task", (await fails(() => quick("Lost answer", "req-3"))) && (await count("Lost answer")) === 1);
  check("lost still works for sync commands", (await (async () => {
    await ctl("fail?mode=lost&times=1");
    const gone = await fails(() => call("POST", "/api/v1/sync", { commands: [{ type: "item_close", uuid: "c-1", args: { id: "t-new" } }] }));
    return gone;
  })()));
} catch (e) {
  failed++;
  console.log(`FAIL  check script crashed: ${e?.stack ?? e}`);
} finally {
  child.kill();
}
console.log(`\n${passed} passed, ${failed} failed`);
process.exit(failed ? 1 : 0);
