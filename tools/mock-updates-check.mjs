// Checks tools/mock-updates.mjs: every route and control. Starts the mock on a free
// port with a temp folder holding a small fake setup file and fake .sig files, prints
// PASS or FAIL for each check and exits non-zero if any failed.
//   node tools/mock-updates-check.mjs
// (Not named *.test.* on purpose: vitest would pick that up.)
import { spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const dir = fs.mkdtempSync(path.join(os.tmpdir(), "tickpane-mock-updates-"));
const SETUP = "Tickpane_1.0.1_x64-setup.exe";
const OTHER = "Tickpane_1.0.0_x64-setup.exe";
const setupBytes = Buffer.from("fake setup bytes 0123456789");
fs.writeFileSync(path.join(dir, SETUP), setupBytes);
fs.writeFileSync(path.join(dir, `${SETUP}.sig`), "SIG-OF-101\n");
fs.writeFileSync(path.join(dir, OTHER), "other");
fs.writeFileSync(path.join(dir, `${OTHER}.sig`), "SIG-OF-100");

const child = spawn(process.execPath, [path.join(here, "mock-updates.mjs"), "0", dir], { stdio: ["ignore", "pipe", "inherit"] });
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
const ctl = async (p, init) => {
  const r = await fetch(BASE + "/control/" + p, init);
  return { status: r.status, json: await r.json() };
};
const get = (p, headers) => fetch(BASE + p, { headers });
const fails = async (fn) => { try { await fn(); return false; } catch { return true; } };
const rel = (extra = "") => ctl(`release?version=1.0.1&file=${SETUP}&notes=${encodeURIComponent("Two fixes")}&date=2026-12-01T10:00:00Z${extra}`);

try {
  BASE = await started;

  // --- no manifest at first
  let r = await get("/latest.json");
  check("no manifest at first: 204", r.status === 204 && (await r.text()) === "");

  // --- release
  let c = await rel();
  check("release is accepted", c.status === 200 && c.json.ok === true, JSON.stringify(c.json));
  r = await get("/latest.json", { accept: "application/json", "user-agent": "tauri-plugin-updater/2.12.0" });
  const m = await r.json();
  check("manifest: 200 and json", r.status === 200 && /json/.test(r.headers.get("content-type") ?? ""));
  check("manifest: version, notes and pub_date", m.version === "1.0.1" && m.notes === "Two fixes" && m.pub_date === "2026-12-01T10:00:00Z");
  check("manifest: both platform keys with the .sig text (trailing newline cut) and the mock url",
    ["windows-x86_64-nsis", "windows-x86_64"].every((k) => m.platforms[k]?.signature === "SIG-OF-101" && m.platforms[k]?.url === `${BASE}/files/${SETUP}`));

  // --- options
  await rel("&only=nsis");
  let mm = await (await get("/latest.json")).json();
  check("only=nsis: just the nsis key", Object.keys(mm.platforms).join() === "windows-x86_64-nsis");
  await rel("&only=plain");
  mm = await (await get("/latest.json")).json();
  check("only=plain: just the plain key", Object.keys(mm.platforms).join() === "windows-x86_64");
  await rel(`&sig=${OTHER}.sig`);
  mm = await (await get("/latest.json")).json();
  check("sig=: the signature of another file", mm.platforms["windows-x86_64-nsis"].signature === "SIG-OF-100");
  await rel("&url=" + encodeURIComponent("https://example.invalid/x.exe"));
  mm = await (await get("/latest.json")).json();
  check("url=: the given address is used as it is", mm.platforms["windows-x86_64-nsis"].url === "https://example.invalid/x.exe");
  c = await ctl(`release?version=1.0.1&file=${OTHER}&sig=nope.sig`);
  check("release with a missing .sig is refused", c.status === 400);
  c = await ctl(`release?version=1.0.1&file=${encodeURIComponent("..\\x")}`);
  check("release with a path in file= is refused", c.status === 400);
  c = await ctl(`release?file=${SETUP}`);
  check("release without a version is refused", c.status === 400);

  // --- files
  await rel();
  r = await get(`/files/${SETUP}`, { accept: "application/octet-stream" });
  const body = Buffer.from(await r.arrayBuffer());
  check("file: 200 with the bytes and Content-Length", r.status === 200 && body.equals(setupBytes) && r.headers.get("content-length") === String(setupBytes.length));
  check("file: 404 when missing", (await get("/files/nothing.exe")).status === 404);
  check("file: .. is refused", (await get("/files/..%2Fpackage.json")).status === 400);
  check("file: a backslash is refused", (await get("/files/a%5Cb")).status === 400);
  check("file: a forward slash (nested) is refused", (await get("/files/sub%2Ffile")).status === 400);

  // --- raw manifest
  const raw = '{"version": "9.9.9", "platforms": {';
  c = await ctl("manifest", { method: "POST", headers: { "content-type": "application/json" }, body: raw });
  check("manifest POST is accepted", c.status === 200);
  r = await get("/latest.json");
  check("manifest POST: served as it is (even malformed)", r.status === 200 && (await r.text()) === raw);
  check("manifest with GET is refused", (await ctl("manifest")).status === 405);

  // --- none
  await ctl("none");
  check("none: back to 204", (await get("/latest.json")).status === 204);

  // --- faults
  await rel();
  await ctl("fail?mode=500&what=manifest&times=2");
  check("fail 500 on the manifest, first time", (await get("/latest.json")).status === 500);
  check("fail does not hit files when what=manifest", (await get(`/files/${SETUP}`)).status === 200);
  check("fail 500 on the manifest, second time", (await get("/latest.json")).status === 500);
  check("fault used up: normal again", (await get("/latest.json")).status === 200);
  await ctl("fail?mode=404&what=file");
  check("fail 404 on a file", (await get(`/files/${SETUP}`)).status === 404);
  check("fail 404 used up", (await get(`/files/${SETUP}`)).status === 200);
  await ctl("fail?mode=drop&what=manifest");
  check("fail drop: no answer", await fails(() => get("/latest.json")));
  check("fail drop used up", (await get("/latest.json")).status === 200);
  await ctl("fail?mode=slow&ms=700&what=file");
  const t0 = Date.now();
  r = await get(`/files/${SETUP}`);
  const took = Date.now() - t0;
  check("fail slow: answered after the wait, with the real file", r.status === 200 && took >= 600 && Buffer.from(await r.arrayBuffer()).equals(setupBytes), `took ${took} ms`);
  check("fail with a bad mode is refused", (await ctl("fail?mode=banana")).status === 400);
  await ctl("fail?mode=500&times=5");
  check("state lists the queued fault", (await ctl("state")).json.faults.length === 1);

  // --- log and state
  const lg = (await ctl("log")).json.requests;
  const first = lg.find((x) => x.path === "/latest.json");
  check("log: has requests with time, method, path and query", first && first.method === "GET" && typeof first.time === "string" && typeof first.query === "object");
  const withHdr = lg.find((x) => x.headers["user-agent"] === "tauri-plugin-updater/2.12.0");
  check("log: keeps all request headers (user-agent, accept)", withHdr && withHdr.headers.accept === "application/json");
  check("log: includes control calls with their query", lg.some((x) => x.path === "/control/release" && x.query.version === "1.0.1"));
  check("log: does not list its own reads", !lg.some((x) => x.path === "/control/log" || x.path === "/control/state"));
  const st = (await ctl("state")).json;
  check("state: base, folder, files", st.base === BASE && st.folder === dir && st.files.includes(SETUP) && st.manifest?.version === "1.0.1");

  // --- reset
  await ctl("reset");
  const st2 = (await ctl("state")).json;
  check("reset: no manifest, no faults, empty log", st2.manifest === null && st2.faults.length === 0 && (await ctl("log")).json.requests.length === 0);
  check("reset: 204 again", (await get("/latest.json")).status === 204);
  check("unknown control: 404", (await ctl("bogus")).status === 404);
  check("unknown path: 404", (await get("/other")).status === 404);
} catch (e) {
  failed++;
  console.log(`FAIL  the check itself crashed -> ${e?.stack ?? e}`);
} finally {
  child.kill();
  fs.rmSync(dir, { recursive: true, force: true });
}
console.log(`\n${passed} passed, ${failed} failed`);
process.exit(failed ? 1 : 0);
