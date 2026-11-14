// Compares two folder trees byte for byte. It is the tester's proof that
// Tickpane's writes to a notes folder changed only the intended bytes.
//   node tools/vault-diff.mjs <a> <b> [--json]
// Typical use: make a vault with `--pristine`, let Tickpane edit <name>, then
//   node tools/vault-diff.mjs .tickpane-test/vaults/basic.pristine .tickpane-test/vaults/basic
//
// Reports added files, removed files, and for every changed file the changed
// lines (the file is split on LF; the bytes stay visible: a carriage return is
// shown as ␍, a BOM as ⟨BOM⟩, trailing spaces as · and tabs as →, a NUL as ␀).
// Then a summary: "N files changed, M lines changed, K lines added, J removed",
// and whether any line ending or a BOM changed. Folder junctions and symlinks
// are never followed; they are compared by their link target text. File
// times are ignored; the read-only attribute is compared.
//
// Exit code: 0 identical, 1 different, 2 bad usage or an unreadable folder.
// Nothing is written anywhere. --json prints the same facts as one JSON object.
import fs from "node:fs";
import path from "node:path";

const args = process.argv.slice(2);
const json = args.includes("--json");
const dirs = args.filter((a) => !a.startsWith("--"));
if (dirs.length !== 2 || args.some((a) => a.startsWith("--") && a !== "--json")) {
  console.error("usage: node tools/vault-diff.mjs <a> <b> [--json]");
  process.exit(2);
}
for (const d of dirs) {
  let st;
  try { st = fs.statSync(d); } catch { st = null; }
  if (!st || !st.isDirectory()) { console.error(`not a folder: ${d}`); process.exit(2); }
}

/** Every entry under `root`: Map<relative path with '/', {kind, size?, readOnly?, target?}>. */
function walk(root) {
  const out = new Map();
  const rec = (dir, rel) => {
    for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
      const full = path.join(dir, e.name);
      const r = rel ? `${rel}/${e.name}` : e.name;
      if (e.isSymbolicLink()) {
        let target = "?";
        try { target = fs.readlinkSync(full); } catch { /* keep ? */ }
        out.set(r, { kind: "link", target: path.basename(target.replace(/[\\/]+$/, "")) });
      } else if (e.isDirectory()) {
        out.set(r, { kind: "dir" });
        rec(full, r);
      } else if (e.isFile()) {
        const st = fs.statSync(full);
        out.set(r, { kind: "file", size: st.size, readOnly: (st.mode & 0o200) === 0, full });
      }
    }
  };
  rec(root, "");
  return out;
}

const decoder = new TextDecoder("utf-8", { fatal: true });
function show(buf, first) {
  let s;
  try { s = decoder.decode(buf); } catch { s = buf.toString("latin1"); }
  let bom = "";
  if (first && s.charCodeAt(0) === 0xfeff) { bom = "⟨BOM⟩"; s = s.slice(1); }
  else if (first && buf[0] === 0xef && buf[1] === 0xbb && buf[2] === 0xbf) { bom = "⟨BOM⟩"; s = s.replace(/^ï»¿/, ""); }
  s = s.replace(/\r/g, "␍").replace(/\0/g, "␀");
  s = s.replace(/[ \t]+(?=␍?$)/, (m) => m.replace(/ /g, "·"));
  s = s.replace(/\t/g, "→");
  if (s.length > 160) s = `${s.slice(0, 160)}… (${buf.length} bytes)`;
  return bom + s;
}

/** Split a buffer on LF into line buffers (the LF is not part of a line). */
function lines(buf) {
  const out = [];
  let start = 0;
  for (;;) {
    const i = buf.indexOf(0x0a, start);
    if (i < 0) { out.push(buf.subarray(start)); break; }
    out.push(buf.subarray(start, i));
    start = i + 1;
  }
  return out;
}
const keyOf = (b) => b.toString("latin1");

function endingCounts(buf) {
  let crlf = 0, lf = 0, cr = 0;
  for (let i = 0; i < buf.length; i++) {
    if (buf[i] === 0x0d) { if (buf[i + 1] === 0x0a) { crlf++; i++; } else cr++; }
    else if (buf[i] === 0x0a) lf++;
  }
  return { crlf, lf, cr };
}
const hasBom = (b) => b.length >= 3 && b[0] === 0xef && b[1] === 0xbb && b[2] === 0xbf;

/** Changed hunks between two line arrays: [{aStart, a: [...], bStart, b: [...]}]. */
function hunks(A, B) {
  const ka = A.map(keyOf), kb = B.map(keyOf);
  let pre = 0;
  while (pre < ka.length && pre < kb.length && ka[pre] === kb[pre]) pre++;
  let suf = 0;
  while (suf < ka.length - pre && suf < kb.length - pre && ka[ka.length - 1 - suf] === kb[kb.length - 1 - suf]) suf++;
  const am = ka.slice(pre, ka.length - suf), bm = kb.slice(pre, kb.length - suf);
  if (!am.length && !bm.length) return [];
  const n = am.length, m = bm.length;
  if (n * m > 4_000_000) return [{ aStart: pre, a: A.slice(pre, A.length - suf), bStart: pre, b: B.slice(pre, B.length - suf) }];
  // LCS table over the differing middle.
  const w = m + 1;
  const t = new Uint32Array((n + 1) * w);
  for (let i = n - 1; i >= 0; i--) for (let j = m - 1; j >= 0; j--) t[i * w + j] = am[i] === bm[j] ? t[(i + 1) * w + j + 1] + 1 : Math.max(t[(i + 1) * w + j], t[i * w + j + 1]);
  const res = [];
  let i = 0, j = 0, cur = null;
  const flush = () => { if (cur) { res.push(cur); cur = null; } };
  while (i < n || j < m) {
    if (i < n && j < m && am[i] === bm[j]) { flush(); i++; j++; continue; }
    if (!cur) cur = { aStart: pre + i, a: [], bStart: pre + j, b: [] };
    if (j >= m || (i < n && t[(i + 1) * w + j] >= t[i * w + j + 1])) { cur.a.push(A[pre + i]); i++; }
    else { cur.b.push(B[pre + j]); j++; }
  }
  flush();
  return res;
}

const [da, db] = dirs;
const ea = walk(da), eb = walk(db);
const result = { a: da, b: db, added: [], removed: [], changed: [], other: [], summary: null };
const text = [];
let linesChanged = 0, linesAdded = 0, linesRemoved = 0, endingsChanged = false, bomChanged = false;

for (const [rel, x] of ea) if (!eb.has(rel)) result.removed.push(rel + (x.kind === "dir" ? "/" : x.kind === "link" ? " (link)" : ""));
for (const [rel, y] of eb) if (!ea.has(rel)) result.added.push(rel + (y.kind === "dir" ? "/" : y.kind === "link" ? " (link)" : ""));

for (const [rel, x] of [...ea].sort((p, q) => (p[0] < q[0] ? -1 : 1))) {
  const y = eb.get(rel);
  if (!y) continue;
  if (x.kind !== y.kind) { result.other.push(`${rel}: was a ${x.kind}, is a ${y.kind}`); continue; }
  if (x.kind === "link") { if (x.target !== y.target) result.other.push(`${rel}: link target changed (${x.target} -> ${y.target})`); continue; }
  if (x.kind !== "file") continue;
  if (x.readOnly !== y.readOnly) result.other.push(`${rel}: read-only attribute ${x.readOnly ? "removed" : "added"}`);
  const ba = fs.readFileSync(x.full), bb = fs.readFileSync(y.full);
  if (ba.equals(bb)) continue;
  const A = lines(ba), B = lines(bb);
  const hs = hunks(A, B);
  const file = { path: rel, bytesBefore: ba.length, bytesAfter: bb.length, hunks: [], linesChanged: 0, linesAdded: 0, linesRemoved: 0, endingsChanged: false, bomChanged: hasBom(ba) !== hasBom(bb) };
  const ca = endingCounts(ba), cb = endingCounts(bb);
  file.endingsBefore = ca; file.endingsAfter = cb;
  if (ca.cr !== cb.cr) file.endingsChanged = true;
  for (const h of hs) {
    const pair = Math.min(h.a.length, h.b.length);
    file.linesChanged += pair;
    file.linesAdded += h.b.length - pair;
    file.linesRemoved += h.a.length - pair;
    for (let k = 0; k < pair; k++) {
      const sa = h.a[k], sb = h.b[k];
      const na = sa.length && sa[sa.length - 1] === 0x0d ? sa.subarray(0, sa.length - 1) : sa;
      const nb = sb.length && sb[sb.length - 1] === 0x0d ? sb.subarray(0, sb.length - 1) : sb;
      if (na.equals(nb)) file.endingsChanged = true;
    }
    file.hunks.push({
      lineBefore: h.aStart + 1, lineAfter: h.bStart + 1,
      before: h.a.map((l, k) => show(l, h.aStart + k === 0)),
      after: h.b.map((l, k) => show(l, h.bStart + k === 0)),
    });
  }
  // A different count of line endings with no changed line (e.g. only the final newline) is also an ending change.
  if (!hs.length) file.endingsChanged = true;
  linesChanged += file.linesChanged; linesAdded += file.linesAdded; linesRemoved += file.linesRemoved;
  endingsChanged ||= file.endingsChanged; bomChanged ||= file.bomChanged;
  result.changed.push(file);
}

const different = result.added.length + result.removed.length + result.changed.length + result.other.length > 0;
result.summary = {
  identical: !different, filesAdded: result.added.length, filesRemoved: result.removed.length, filesChanged: result.changed.length,
  linesChanged, linesAdded, linesRemoved, lineEndingsChanged: endingsChanged, bomChanged, otherDifferences: result.other.length,
};

if (json) {
  console.log(JSON.stringify(result, null, 2));
} else {
  text.push(`A: ${da}`, `B: ${db}`, "");
  for (const f of result.removed) text.push(`removed  ${f}`);
  for (const f of result.added) text.push(`added    ${f}`);
  for (const f of result.other) text.push(`other    ${f}`);
  for (const f of result.changed) {
    text.push("", `changed  ${f.path}  (${f.bytesBefore} -> ${f.bytesAfter} bytes${f.endingsChanged ? ", line endings changed" : ""}${f.bomChanged ? ", BOM changed" : ""})`);
    for (const h of f.hunks) {
      text.push(`  @@ line ${h.lineBefore} (before) / ${h.lineAfter} (after) @@`);
      const cap = 20;
      h.before.slice(0, cap).forEach((l) => text.push(`  - ${l}`));
      if (h.before.length > cap) text.push(`  - … ${h.before.length - cap} more lines`);
      h.after.slice(0, cap).forEach((l) => text.push(`  + ${l}`));
      if (h.after.length > cap) text.push(`  + … ${h.after.length - cap} more lines`);
    }
  }
  const s = result.summary;
  text.push("", different
    ? `${s.filesChanged} files changed, ${s.linesChanged} lines changed, ${s.linesAdded} lines added, ${s.linesRemoved} removed; ${s.filesAdded} files added, ${s.filesRemoved} files removed${s.otherDifferences ? `, ${s.otherDifferences} other differences` : ""}. Line endings changed: ${s.lineEndingsChanged ? "YES" : "no"}. BOM changed: ${s.bomChanged ? "YES" : "no"}.`
    : "identical: 0 files changed, 0 lines changed, 0 lines added, 0 removed.");
  console.log(text.join("\n"));
}
process.exit(different ? 1 : 0);
