// A stand-in for Tickpane's update server, for testing the updater without GitHub.
// Nothing here talks to GitHub or any real address; it listens on 127.0.0.1 only.
//   node mock-updates.mjs [port] [folder]   (port 0 picks a free one and prints it)
// It stands in for https://github.com/bostan7/tickpane/releases/latest/download/latest.json
// and for the release downloads. `folder` holds the setup files and their .sig files
// (default: .tickpane-test\updates under this checkout). A debug build reaches it
// through TICKPANE_UPDATE_BASE=http://127.0.0.1:<port> (tools\rig.ps1 start sets it).
//
// What it serves
//   GET /latest.json        the manifest set now, in the Tauri updater's format; at the
//                           start there is none, and it answers 204 No Content (the
//                           updater reads that as "no update")
//   GET /files/<name>       a file from the folder, with Content-Length; 404 if there is
//                           none; a name with a path separator or ".." is refused (400)
//
// Controls (GET with a query, no token), for driving tests
//   /control/release?version=1.0.1&file=<setup name>&notes=<text>&date=<RFC 3339>
//                           sets the manifest: { version, notes, pub_date, platforms:
//                           { "windows-x86_64-nsis": { signature, url },
//                             "windows-x86_64": { signature, url } } }
//                           url = <base>/files/<file>, signature = the text of
//                           <folder>/<file>.sig (refused if missing). Options:
//                           sig=<other .sig file name>  the signature of another file
//                                                       (the bad-signature test)
//                           url=<absolute url>          a download address of your own
//                                                       (the app must refuse one outside
//                                                       the mock base)
//                           only=nsis|plain             only one of the two platform keys
//   /control/manifest       POST, raw JSON body: serve that body as it is (malformed or
//                           hand-made manifests; "Content-Type: application/json")
//   /control/none           back to 204
//   /control/fail?mode=500|404|drop|slow&ms=N&times=N&what=manifest|file
//                           a queued fault used by the next N (default 1) matching
//                           requests: 500 or 404 instead of the answer, the connection
//                           dropped, or the real answer after ms (default 3000) of
//                           waiting. what= limits it to latest.json or to /files/*
//                           (default: both)
//   /control/log            every request so far (time, method, path, query and ALL its
//                           headers) as JSON; the controls log and state are not listed
//   /control/state          what is set now: base, folder, manifest, queued faults,
//                           the files in the folder
//   /control/reset          back to the start (no manifest, no faults, empty log)
// Every request is also printed to stdout as one line.
import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const PORT = Number(process.argv[2] ?? 8795);
const FOLDER = path.resolve(process.argv[3] ?? path.join(here, "..", ".tickpane-test", "updates"));
let BASE = "";

/** The manifest as a raw string (served as it is), or null for 204. */
let manifest = null;
let faults = [];
let log = [];

const json = (res, status, body) => {
  const text = JSON.stringify(body, null, 2);
  res.writeHead(status, { "content-type": "application/json", "content-length": Buffer.byteLength(text) });
  res.end(text);
};
const plain = (res, status, text) => {
  res.writeHead(status, { "content-type": "text/plain", "content-length": Buffer.byteLength(text) });
  res.end(text);
};
const safeName = (n) => typeof n === "string" && n.length > 0 && !/[\\/]/.test(n) && !n.includes("..") && !n.includes("\0");

function readSig(name) {
  if (!safeName(name)) return null;
  try {
    return fs.readFileSync(path.join(FOLDER, name), "utf8").replace(/\r?\n$/, "");
  } catch {
    return null;
  }
}

function listFiles() {
  try {
    return fs.readdirSync(FOLDER).filter((n) => fs.statSync(path.join(FOLDER, n)).isFile());
  } catch {
    return [];
  }
}

/** Takes the first queued fault that matches this kind of request, used once more. */
function takeFault(kind) {
  const f = faults.find((x) => x.times > 0 && (x.what === "any" || x.what === kind));
  if (!f) return null;
  f.times--;
  faults = faults.filter((x) => x.times > 0);
  return f;
}

const wait = (ms) => new Promise((r) => setTimeout(r, ms));

async function serve(req, res, url, kind, answer) {
  const f = takeFault(kind);
  if (f) {
    if (f.mode === "drop") return req.socket.destroy();
    if (f.mode === "500") return plain(res, 500, "mock fault: 500");
    if (f.mode === "404") return plain(res, 404, "mock fault: 404");
    if (f.mode === "slow") await wait(f.ms);
  }
  answer();
}

const server = http.createServer((req, res) => {
  const url = new URL(req.url ?? "/", "http://127.0.0.1");
  const p = url.pathname;
  const q = url.searchParams;
  const isControl = p.startsWith("/control/");
  const quiet = p === "/control/log" || p === "/control/state";
  if (!quiet) {
    log.push({ time: new Date().toISOString(), method: req.method, path: p, query: Object.fromEntries(q), headers: { ...req.headers } });
  }
  console.log(`${new Date().toISOString()} ${req.method} ${p}${url.search}`);

  if (isControl) return control(req, res, p, q);

  if (req.method === "GET" && p === "/latest.json") {
    return serve(req, res, url, "manifest", () => {
      if (manifest === null) {
        res.writeHead(204);
        return res.end();
      }
      res.writeHead(200, { "content-type": "application/json", "content-length": Buffer.byteLength(manifest) });
      res.end(manifest);
    });
  }

  if (req.method === "GET" && p.startsWith("/files/")) {
    let name;
    try { name = decodeURIComponent(p.slice("/files/".length)); } catch { return plain(res, 400, "bad name"); }
    if (!safeName(name)) return plain(res, 400, "bad file name");
    return serve(req, res, url, "file", () => {
      const file = path.join(FOLDER, name);
      let st;
      try { st = fs.statSync(file); } catch { return plain(res, 404, "no such file"); }
      if (!st.isFile()) return plain(res, 404, "no such file");
      res.writeHead(200, { "content-type": "application/octet-stream", "content-length": st.size });
      fs.createReadStream(file).pipe(res);
    });
  }

  plain(res, 404, "not found");
});

function control(req, res, p, q) {
  const what = p.slice("/control/".length);
  if (what === "release") {
    const version = q.get("version");
    const file = q.get("file");
    if (!version) return json(res, 400, { error: "version= is required" });
    if (!safeName(file)) return json(res, 400, { error: "file= must be a plain file name" });
    const sigName = q.get("sig") ?? `${file}.sig`;
    const signature = readSig(sigName);
    if (signature === null) return json(res, 400, { error: `no signature file ${sigName} in ${FOLDER}` });
    const url = q.get("url") ?? `${BASE}/files/${encodeURIComponent(file)}`;
    const entry = { signature, url };
    const only = q.get("only");
    const platforms = {};
    if (only !== "plain") platforms["windows-x86_64-nsis"] = { ...entry };
    if (only !== "nsis") platforms["windows-x86_64"] = { ...entry };
    manifest = JSON.stringify({ version, notes: q.get("notes") ?? "", pub_date: q.get("date") ?? new Date().toISOString(), platforms });
    return json(res, 200, { ok: true, manifest: JSON.parse(manifest) });
  }
  if (what === "manifest") {
    if (req.method !== "POST") return json(res, 405, { error: "POST the raw body" });
    const chunks = [];
    req.on("data", (c) => chunks.push(c));
    req.on("end", () => {
      manifest = Buffer.concat(chunks).toString("utf8");
      json(res, 200, { ok: true, bytes: Buffer.byteLength(manifest) });
    });
    return;
  }
  if (what === "none") {
    manifest = null;
    return json(res, 200, { ok: true });
  }
  if (what === "fail") {
    const mode = q.get("mode");
    if (!["500", "404", "drop", "slow"].includes(mode ?? "")) return json(res, 400, { error: "mode= must be 500, 404, drop or slow" });
    const target = q.get("what") ?? "any";
    if (!["manifest", "file", "any"].includes(target)) return json(res, 400, { error: "what= must be manifest or file" });
    const times = Number(q.get("times") ?? 1);
    const ms = Number(q.get("ms") ?? 3000);
    if (!Number.isInteger(times) || times < 1 || !Number.isFinite(ms) || ms < 0) return json(res, 400, { error: "times= and ms= must be numbers" });
    faults.push({ mode, ms, times, what: target });
    return json(res, 200, { ok: true, faults });
  }
  if (what === "log") return json(res, 200, { requests: log });
  if (what === "state") {
    return json(res, 200, {
      base: BASE,
      folder: FOLDER,
      manifest: manifest === null ? null : (() => { try { return JSON.parse(manifest); } catch { return manifest; } })(),
      faults,
      requests: log.length,
      files: listFiles(),
    });
  }
  if (what === "reset") {
    manifest = null;
    faults = [];
    log = [];
    return json(res, 200, { ok: true });
  }
  json(res, 404, { error: "unknown control" });
}

server.listen(PORT, "127.0.0.1", () => {
  BASE = `http://127.0.0.1:${server.address().port}`;
  console.log(`mock update server on ${BASE} (files in ${FOLDER})`);
});
