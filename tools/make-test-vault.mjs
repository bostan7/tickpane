// Generates fixture vaults (folders of Markdown notes) for testing Tickpane's
// "Markdown notes" source. NEVER test on the user's real notes: everything the
// tester opens comes from here, inside this checkout's git-ignored
// .tickpane-test\ folder, which is also the only folder a test copy may open
// (tools\rig.ps1 passes it as TICKPANE_MARKDOWN_ROOT).
//
//   node tools/make-test-vault.mjs <name>... [--root <dir>] [--pristine] [--force]
//
// <name> is basic, odd, recurring, huge, or "all". Default root:
// <checkout>/.tickpane-test/vaults. The root must be inside this checkout (its
// real path is resolved first), otherwise the script refuses. An existing vault
// is never overwritten without --force (then it is deleted first; folder
// junctions are removed as links, never followed). --pristine also writes an
// identical copy to <name>.pristine next to the vault; compare the two with
// tools/vault-diff.mjs after a test to prove which bytes a write changed.
//
//   basic      an Obsidian-like vault: .obsidian/.trash/.git (must stay
//              invisible), folders, headings, subtasks, every Tasks emoji,
//              priorities, tags, Dataview fields, statuses, list markers,
//              callouts, code fences, a Templates folder, a #task mix, the
//              Tickpane.md inbox, Romanian text, same file name twice.
//   odd        byte-level oddities, one per file (CRLF, BOM, CR only, no final
//              newline, 200,000-character line, 0 bytes, Latin-1, UTF-16, 9 MB,
//              read-only, a junction out of the vault, ...).
//   recurring  one task per supported repeat rule x (due / scheduled / start /
//              all three) x (plain / when done), plus unsupported rules.
//   huge       5,000 notes with about 25,000 task lines (seeded PRNG) and
//              2,000 notes without tasks.
//
// Each vault has a README-vault.md (a note without tasks) saying what every
// file tests and what Tickpane should show. Dates in the tasks are relative to
// the day of generation, so Today / Overdue / Upcoming have tasks; everything
// else is deterministic: generating twice on one day gives identical bytes.
// No npm packages. Exit code 1 on any refusal.
import fs from "node:fs";
import path from "node:path";
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const checkout = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const NAMES = ["basic", "odd", "recurring", "huge"];

// ---------------------------------------------------------------- arguments
const argv = process.argv.slice(2);
const names = [];
let rootArg = null, pristine = false, force = false;
for (let i = 0; i < argv.length; i++) {
  const a = argv[i];
  if (a === "--root") rootArg = argv[++i];
  else if (a === "--pristine") pristine = true;
  else if (a === "--force") force = true;
  else if (a.startsWith("--")) die(`unknown option ${a}`);
  else if (a === "all") names.push(...NAMES);
  else if (NAMES.includes(a)) names.push(a);
  else die(`unknown vault "${a}" (known: ${NAMES.join(", ")}, all)`);
}
function die(msg) {
  console.error(`make-test-vault: ${msg}`);
  console.error("usage: node tools/make-test-vault.mjs <basic|odd|recurring|huge|all>... [--root <dir>] [--pristine] [--force]");
  process.exit(1);
}
if (!names.length) die("name at least one vault");
const uniqueNames = [...new Set(names)];

/** Real path of `p` even if it does not exist yet: the deepest existing ancestor is resolved. */
function realish(p) {
  let cur = path.resolve(p);
  const rest = [];
  while (!fs.existsSync(cur)) { rest.unshift(path.basename(cur)); const up = path.dirname(cur); if (up === cur) break; cur = up; }
  return path.join(fs.realpathSync.native(cur), ...rest);
}
const checkoutReal = fs.realpathSync.native(checkout);
const root = realish(rootArg ?? path.join(checkout, ".tickpane-test", "vaults"));
const rel = path.relative(checkoutReal, root);
if (rel === "" || rel.startsWith("..") || path.isAbsolute(rel)) die(`refused: the root ${root} is not inside this checkout (${checkoutReal})`);
if (/^\.git([\\/]|$)/i.test(rel) || /^node_modules([\\/]|$)/i.test(rel) || /^src([\\/]|$)/i.test(rel)) die(`refused: the root ${root} is inside a source folder of the checkout; use .tickpane-test\\`);

// ---------------------------------------------------------------- dates
const today = new Date();
const pad = (n) => String(n).padStart(2, "0");
const fmt = (d) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
const dayOff = (n) => new Date(today.getFullYear(), today.getMonth(), today.getDate() + n);
/** ISO date n days from today (local). */
const iso = (n) => fmt(dayOff(n));
const TODAY = iso(0);
// UTC day numbers for the repeat oracle (no DST in them).
const toDays = (s) => { const [y, m, d] = s.split("-").map(Number); return Math.round(Date.UTC(y, m - 1, d) / 86400000); };
const fromDays = (n) => { const d = new Date(n * 86400000); return `${d.getUTCFullYear()}-${pad(d.getUTCMonth() + 1)}-${pad(d.getUTCDate())}`; };
const dowOf = (n) => (((n + 4) % 7) + 7) % 7; // 1970-01-01 was a Thursday; 0 = Sunday
const dim = (y, m) => new Date(Date.UTC(y, m, 0)).getUTCDate(); // m 1..12
const WEEKDAYS = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

// ---------------------------------------------------------------- emoji
const E = { due: "📅", sched: "⏳", start: "🛫", done: "✅", created: "➕", cancelled: "❌", repeat: "🔁", id: "🆔", dep: "⛔", p1: "🔺", p2: "⏫", p3: "🔼", p4: "🔽", p5: "⏬" };
const VS = "️";

// ---------------------------------------------------------------- file helpers
function safeRemove(dir) {
  if (!fs.existsSync(dir) && !isLink(dir)) return;
  const walk = (d) => {
    for (const e of fs.readdirSync(d, { withFileTypes: true })) {
      const full = path.join(d, e.name);
      if (e.isSymbolicLink()) { try { fs.rmdirSync(full); } catch { fs.unlinkSync(full); } }
      else if (e.isDirectory()) walk(full);
      else { try { fs.chmodSync(full, 0o666); } catch { /* ignore */ } }
    }
  };
  if (isLink(dir)) { try { fs.rmdirSync(dir); } catch { fs.unlinkSync(dir); } return; }
  walk(dir);
  fs.rmSync(dir, { recursive: true, force: true });
}
function isLink(p) { try { return fs.lstatSync(p).isSymbolicLink(); } catch { return false; } }
function insideRoot(p) { const r = path.relative(root, realish(p)); return r !== "" && !r.startsWith("..") && !path.isAbsolute(r); }

/** A vault being built: files go to disk as they are added. */
class Vault {
  constructor(name, dir) { this.name = name; this.dir = dir; this.rows = []; this.count = 0; this.bytes = 0; }
  put(relPath, data) {
    const full = path.join(this.dir, ...relPath.split("/"));
    fs.mkdirSync(path.dirname(full), { recursive: true });
    fs.writeFileSync(full, data);
    this.count++; this.bytes += Buffer.byteLength(data);
    return full;
  }
  /** README row: file, what it tests, what Tickpane should show. */
  row(file, tests, shows) { this.rows.push([file, tests, shows]); }
}

/** A text note that records which of its task lines Tickpane should list. */
class Note {
  constructor(vault, file, { hidden = false, template = false } = {}) { this.vault = vault; this.file = file; this.lines = []; this.tasks = []; this.hidden = hidden; this.template = template; vault.notes ??= []; vault.notes.push(this); }
  raw(...l) { this.lines.push(...l); return this; }
  /** A task line. meta.d = the date it sits on (due, else scheduled), meta.open = false for done/cancelled. */
  t(line, meta = {}) { this.lines.push(line); this.tasks.push({ line, open: meta.open ?? true, d: meta.d ?? null, doneToday: !!meta.doneToday }); return this; }
  text(eol = "\n") { return this.lines.join(eol) + eol; }
  get open() { return this.tasks.filter((x) => x.open); }
}

function counts(notes, filter = () => true) {
  const c = { open: 0, overdue: 0, today: 0, upcoming: 0, undated: 0, doneToday: 0, notesWithOpen: 0 };
  for (const n of notes) {
    if (n.hidden || !filter(n)) continue;
    const o = n.open.filter((x) => filter(n, x));
    if (o.length) c.notesWithOpen++;
    for (const x of o) {
      c.open++;
      if (!x.d) c.undated++; else if (x.d < TODAY) c.overdue++; else if (x.d === TODAY) c.today++; else c.upcoming++;
    }
    c.doneToday += n.tasks.filter((x) => x.doneToday && filter(n, x)).length;
  }
  return c;
}

function writeReadme(v, intro, extra = []) {
  const lines = [
    `# Test vault: ${v.name}`, "",
    `Generated by tools/make-test-vault.mjs on ${TODAY}. Dates inside the notes are relative to that day (today = ${TODAY}). This note holds no task lines on purpose.`, "",
    "**Only for tests.** Open this folder only through a test copy started with tools\\rig.ps1 (its Markdown root is .tickpane-test\\vaults). Never point Tickpane at real notes with a test run.", "",
    ...intro, "",
    "## Files", "", "| File | What it tests | What Tickpane should show |", "| --- | --- | --- |",
    ...v.rows.map(([f, t, s]) => `| ${f.replace(/\|/g, "\\|")} | ${t.replace(/\|/g, "\\|")} | ${s.replace(/\|/g, "\\|")} |`),
    "", ...extra, "",
  ];
  v.put("README-vault.md", lines.join("\n"));
}

const cell = (c) => `Today ${c.today}, Overdue ${c.overdue}, Upcoming ${c.upcoming}, No date ${c.undated}`;

// ================================================================= basic
function makeBasic(v) {
  const N = (file, opts) => new Note(v, file, opts);
  const note = (file, tests, n, shows) => { v.row(file, tests, shows ?? `${n.open.length} open task${n.open.length === 1 ? "" : "s"}`); v.put(file, n.text()); };

  // Inbox
  let n = N("Tickpane.md");
  n.raw("# Tickpane inbox", "", "Tasks added from the widget go under the heading below.", "", "## Inbox")
    .t("- [ ] Inbox task A").t(`- [ ] Inbox task B ${E.due} ${TODAY}`, { d: TODAY }).t("- [ ] Inbox task C")
    .t(`  - [ ] Inbox subtask of C ${E.p2}`).raw("", "## Archive", "Nothing here.");
  note("Tickpane.md", "The inbox note with a `## Inbox` heading (the default inbox; adds go under that heading, after its last list item). A subtask.", n);

  // Project notes with headings and nesting
  n = N("Projects/Website.md");
  n.raw("# Website redesign", "", "Intro paragraph without tasks.", "", "## Design")
    .t(`- [ ] Sketch the home page ${E.p2} ${E.due} ${iso(2)}`, { d: iso(2) })
    .t(`  - [ ] Choose colours ${E.due} ${iso(1)}`, { d: iso(1) })
    .t("    - [ ] Pick a font pair (third level)")
    .t("  - [x] Moodboard done")
    .t("- [ ] Review the wireframes", {}).raw("", "## Build", "- A plain bullet, not a task")
    .t("  - [ ] A task under a plain bullet (no parent task)")
    .t(`- [ ] Set up hosting ${E.sched} ${iso(-3)}`, { d: iso(-3) })
    .raw("", "### Deep heading", "").t("- [ ] Task under a level 3 heading")
    .raw("", "## Launch").t(`- [ ] Announce ${E.due} ${iso(14)} ${E.p1}`, { d: iso(14) });
  n.tasks[3].open = false;
  note("Projects/Website.md", "Headings (sections), nested subtasks 3 levels deep, a task under a plain bullet, a done subtask, priorities.", n);

  n = N("Projects/Home/Ideas.md");
  n.raw("# Ideas (Projects/Home)").t("- [ ] Paint the hall").t(`- [ ] Fix the tap ${E.due} ${iso(-1)}`, { d: iso(-1) });
  note("Projects/Home/Ideas.md", "Same file name as Areas/Ideas.md: the two projects must be told apart, e.g. as `Ideas (Projects/Home)`.", n);
  n = N("Areas/Ideas.md");
  n.raw("# Ideas (Areas)").t("- [ ] Learn to juggle").t("- [ ] Read a book about bees");
  note("Areas/Ideas.md", "Same file name as Projects/Home/Ideas.md.", n);

  // Daily notes, a week either side of today
  for (let o = -6; o <= 6; o++) {
    const d = iso(o);
    n = N(`Daily/${d}.md`);
    n.raw(`# ${d}`, "", "## Tasks")
      .t(`- [ ] Daily review ${E.due} ${d}`, { d })
      .t(`- [ ] Plan tomorrow ${E.sched} ${d}`, { d });
    if (o <= 0) n.t(`- [x] Tidy desk ${E.done} ${d}`, { open: false, doneToday: o === 0 });
    n.raw("", "## Notes", "Free text.");
    if (o % 2 === 0) n.t("- [ ] Undated daily chore");
    note(`Daily/${d}.md`, o === 0 ? "Today's daily note: the same `## Tasks` heading as the other days, a task done today (✅ today: counts in Done today)." : o < 0 ? "A past daily note: overdue tasks, a done task." : "A future daily note: upcoming tasks.", n);
  }

  // Every Tasks field
  n = N("Fields/All fields.md");
  n.raw("# Every Tasks emoji", "")
    .t(`- [ ] Due only ${E.due} ${iso(3)}`, { d: iso(3) })
    .t(`- [ ] Scheduled only ${E.sched} ${iso(4)}`, { d: iso(4) })
    .t(`- [ ] Start only ${E.start} ${iso(5)}`)
    .t(`- [ ] Created ${E.created} ${iso(-9)}`)
    .t(`- [ ] Due and scheduled (due wins) ${E.sched} ${iso(1)} ${E.due} ${iso(6)}`, { d: iso(6) })
    .t(`- [ ] All three dates ${E.start} ${iso(1)} ${E.sched} ${iso(2)} ${E.due} ${iso(3)}`, { d: iso(3) })
    .t(`- [x] Done with a done date ${E.done} ${iso(-2)}`, { open: false })
    .t(`- [x] Done today ${E.done} ${TODAY}`, { open: false, doneToday: true })
    .t(`- [-] Cancelled ${E.cancelled} ${iso(-1)}`, { open: false })
    .t(`- [ ] Repeats ${E.repeat} every week ${E.due} ${iso(2)}`, { d: iso(2) })
    .t(`- [ ] With an id ${E.id} abc123`)
    .t(`- [ ] Blocked by another ${E.dep} abc123 ${E.due} ${iso(7)}`, { d: iso(7) })
    .t(`- [ ] With a block id ${E.due} ${iso(8)} ^block-one`, { d: iso(8) })
    .t(`- [ ] Everything ${E.p2} ${E.repeat} every month ${E.start} ${iso(1)} ${E.sched} ${iso(2)} ${E.due} ${iso(3)} ${E.created} ${iso(-1)} ${E.id} idx1 ${E.dep} abc123 ^everything`, { d: iso(3) });
  note("Fields/All fields.md", "Every Tasks emoji: 📅 ⏳ 🛫 ➕ ✅ ❌ 🔁 🆔 ⛔, a block id, due beating scheduled, a done task (✅ today counts in Done today).", n);

  n = N("Fields/Variation selectors.md");
  n.raw("# Emoji with U+FE0F after them (some keyboards add it)", "")
    .t(`- [ ] Due with selector ${E.due}${VS} ${iso(2)}`, { d: iso(2) })
    .t(`- [ ] Scheduled with selector ${E.sched}${VS} ${iso(3)}`, { d: iso(3) })
    .t(`- [ ] Start with selector ${E.start}${VS} ${iso(4)}`)
    .t(`- [ ] Priority with selector ${E.p2}${VS} ${E.due}${VS} ${iso(-2)}`, { d: iso(-2) })
    .t(`- [ ] Repeat with selector ${E.repeat}${VS} every day ${E.due}${VS} ${TODAY}`, { d: TODAY })
    .t(`- [x] Done with selector ${E.done}${VS} ${iso(-1)}`, { open: false });
  note("Fields/Variation selectors.md", "The same emoji followed by U+FE0F: read as fields, and kept byte for byte when a line is edited.", n);

  n = N("Fields/Priorities.md");
  n.raw("# Priorities")
    .t(`- [ ] Highest ${E.p1}`).t(`- [ ] High ${E.p2}`).t(`- [ ] Medium ${E.p3}`).t("- [ ] Normal (none)")
    .t(`- [ ] Low ${E.p4}`).t(`- [ ] Lowest ${E.p5}`).t(`- [ ] High with date ${E.p2} ${E.due} ${TODAY}`, { d: TODAY });
  note("Fields/Priorities.md", "🔺 = P1, ⏫ = P2, 🔼 = P3, none/🔽/⏬ = P4.", n);

  n = N("Fields/Tags.md");
  n.raw("# Tags")
    .t("- [ ] Trailing tags #errand #home")
    .t("- [ ] An inline #tag in the sentence stays in the title")
    .t(`- [ ] Mixed #inline and trailing ${E.p3} ${E.due} ${iso(1)} #later`, { d: iso(1) })
    .t("- [ ] Nested/tag #area/work/deep")
    .t("- [ ] Romanian tag #ședință");
  note("Fields/Tags.md", "Tags become labels; trailing tags are not part of the title, inline ones are.", n);

  n = N("Fields/Dataview.md");
  n.raw("# Dataview inline fields")
    .t(`- [ ] Bracket due [due:: ${iso(2)}]`, { d: iso(2) })
    .t(`- [ ] Paren scheduled (scheduled:: ${iso(3)})`, { d: iso(3) })
    .t(`- [ ] Start field [start:: ${iso(4)}]`)
    .t(`- [x] Completed [completion:: ${iso(-1)}]`, { open: false })
    .t(`- [ ] Created [created:: ${iso(-5)}] and due [due:: ${iso(5)}]`, { d: iso(5) })
    .t(`- [ ] Upper-case key [DUE:: ${iso(-1)}]`, { d: iso(-1) })
    .t("- [ ] Unknown field [project:: Home] stays in the title");
  note("Fields/Dataview.md", "`[due:: …]`, `(scheduled:: …)`, `[completion:: …]` read anywhere in the line, case-blind; unknown fields left alone.", n);

  n = N("Lists/Statuses.md");
  n.raw("# Statuses")
    .t("- [ ] Open space").t("- [x] Done lower x", { open: false }).t("- [X] Done upper X", { open: false })
    .t("- [-] Cancelled", { open: false }).t("- [/] In progress (open)").t("- [?] Other character (open)").t("- [!] Another character (open)")
    .t("- [ ]").t("- [x]", { open: false });
  note("Lists/Statuses.md", "`[ ]` open, `[x]`/`[X]` done, `[-]` cancelled, any other single character = open; an empty `- [ ]` is an open task with empty content.", n, `${n.open.length} open tasks (one with empty content); done and cancelled are not listed`);

  n = N("Lists/Markers.md");
  n.raw("# List markers")
    .t("- [ ] Dash").t("* [ ] Star").t("+ [ ] Plus").t("1. [ ] Numbered dot").t("2) [ ] Numbered paren").t("10. [ ] Two digits")
    .t("   - [ ] Indented three spaces").t("\t- [ ] Tab indented (child of the previous?)")
    .raw("-[ ] not a task (no space)", "- [] not a task (empty box)", "- [ab] not a task (two characters)", "- [ ]no space after the box is text", "[ ] no list marker");
  note("Lists/Markers.md", "`-`, `*`, `+`, `1.`, `1)` markers, indentation, and five lines that are NOT tasks.", n, "8 open tasks (the five trailing lines are not tasks; `- [ ]no space…` is not a task either)");

  n = N("Lists/Callouts.md");
  n.raw("# Blockquotes and callouts", "")
    .t("> - [ ] Task in a blockquote").t(">   - [ ] Subtask in a blockquote")
    .raw("", "> [!todo] A callout")
    .t("> - [ ] Task in a callout").t(`> - [ ] Callout task with a date ${E.due} ${iso(2)}`, { d: iso(2) })
    .raw("", "> > Nested quote").t("> > - [ ] Task in a nested quote");
  note("Lists/Callouts.md", "Tasks inside `>` blockquotes and callouts (read; written with the `> ` kept).", n);

  n = N("Lists/Code fences.md");
  n.raw("# Code fences", "").t("- [ ] Real task before the fence")
    .raw("", "```markdown", "- [ ] Task-like line in a backtick fence (must NOT show)", `- [ ] Another one ${E.due} ${iso(1)}`, "```", "")
    .t("- [ ] Real task between the fences")
    .raw("", "~~~", "- [ ] Task-like line in a tilde fence (must NOT show)", "~~~", "", "    - [ ] Indented four spaces after a blank line (a code block in CommonMark; Tickpane reads it as a task)")
    .t("- [ ] Real task at the end");
  note("Lists/Code fences.md", "Task-like lines inside ``` and ~~~ fences must not show.", n, "3 open tasks (before, between, at the end); the four-space-indented line is a grey area");

  n = N("Lists/Tag filter.md");
  n.raw("# A global task filter mix", "", "With the tag filter `#task` (Settings, Markdown notes) only lines with the tag are tasks.")
    .t("- [ ] With the tag #task").t(`- [ ] Tagged and dated #task ${E.due} ${iso(1)}`, { d: iso(1) }).t("- [ ] #task at the start of the text")
    .t("- [ ] Without the tag").t("- [ ] A different tag #taskforce").t("- [x] Done with the tag #task", { open: false });
  note("Lists/Tag filter.md", "A global-filter style mix: some lines have `#task`, some do not (`#taskforce` is a different tag).", n, `${n.open.length} open tasks without a filter; 3 with the filter #task`);

  // Templates, hidden folders, other files
  n = N("Templates/Daily template.md", { template: true });
  n.raw("# Daily template").t("- [ ] Template task: review").t(`- [ ] Template task: plan ${E.due} ${TODAY}`, { d: TODAY });
  note("Templates/Daily template.md", "For the ignore-pattern test: add `Templates/` to the ignore patterns and these tasks must disappear.", n, "2 open tasks (0 with the ignore pattern `Templates/`)");
  n = N("Templates/Project template.md", { template: true });
  n.raw("# Project template").t("- [ ] Template task: kick-off").t("- [ ] Template task: close");
  note("Templates/Project template.md", "As above.", n, "2 open tasks (0 with the ignore pattern `Templates/`)");

  const hiddenTask = (what) => `# ${what}\n\n- [ ] HIDDEN task: this must never show (${what})\n- [ ] HIDDEN task two ${E.due} ${TODAY}\n`;
  v.put(".obsidian/app.json", '{\n  "legacyEditor": false,\n  "promptDelete": false\n}\n');
  v.put(".obsidian/workspace.json", '{ "main": {} }\n');
  v.put(".obsidian/Hidden tasks.md", hiddenTask(".obsidian"));
  v.put(".trash/Deleted note.md", hiddenTask(".trash"));
  v.put(".git/HEAD", "ref: refs/heads/main\n");
  v.put(".git/notes.md", hiddenTask(".git"));
  v.row(".obsidian/ (app.json, workspace.json, Hidden tasks.md)", "Obsidian's own folder: a note with tasks inside it", "Nothing (hidden folder skipped at any depth)");
  v.row(".trash/Deleted note.md", "Obsidian's trash folder with tasks inside", "Nothing");
  v.row(".git/ (HEAD, notes.md)", "A git folder with a note with tasks inside", "Nothing");
  v.put("Projects/Website.canvas", '{ "nodes": [ { "id": "1", "type": "text", "text": "- [ ] A task inside a canvas file (not .md)" } ] }\n');
  v.put("attachments/readme.txt", "- [ ] A task in a .txt file (not .md)\n");
  v.row("Projects/Website.canvas, attachments/readme.txt", "Files that are not .md contain task-like text", "Nothing (only .md is read)");
  v.put("Empty note.md", "");
  v.row("Empty note.md", "A note with 0 bytes", "Nothing, no error");

  // Romanian and emoji names
  n = N("Română/Cumpărături și drumuri.md");
  n.raw("# Cumpărături și drumuri", "", "## Astăzi")
    .t(`- [ ] Cumpără pâine și lapte ${E.due} ${TODAY} #piață`, { d: TODAY })
    .t(`- [ ] Sună la bancă în legătură cu cardul ${E.p2} ${E.due} ${iso(1)}`, { d: iso(1) })
    .t("- [ ] Întâlnire cu Ștefan și Țuca la ședință")
    .t("  - [ ] Pregătește notițele ăâîșț")
    .t(`- [x] Plătit chiria ${E.done} ${TODAY}`, { open: false, doneToday: true });
  note("Română/Cumpărături și drumuri.md", "Romanian text with diacritics (ă â î ș ț) in the file name, folder name, headings, tasks and tags.", n);
  n = N("📌 Priorități 🚀.md");
  n.raw("# Priorități 🚀").t("- [ ] Termină raportul 📝 azi").t(`- [ ] Rezervă bilete ✈️ ${E.due} ${iso(10)}`, { d: iso(10) });
  note("📌 Priorități 🚀.md", "Emoji in the file name and in the task text (the emoji in the text are not fields).", n);

  // Empty-of-tasks note with text only
  v.put("Reference/Text only.md", "# Reference\n\nJust prose, a [[link]] and a list:\n\n- one\n- two\n- [[Projects/Website]]\n");
  v.row("Reference/Text only.md", "A note without tasks", "Nothing; not a project");

  // README
  const all = v.notes;
  const c = counts(all);
  const cNoTpl = counts(all, (nn) => !nn.template);
  const cFilter = counts(all, (nn, x) => !x || /#task(\s|$)/i.test(x.line));
  writeReadme(v, [
    "## Counts (everything open, default options)", "",
    `- Open tasks: **${c.open}** in **${c.notesWithOpen}** notes (plus the inbox project, which always exists). ${cell(c)}.`,
    `- Done today (a done task with a done date of today): **${c.doneToday}**.`,
    `- With the ignore pattern \`Templates/\`: **${cNoTpl.open}** open tasks in ${cNoTpl.notesWithOpen} notes (${cell(cNoTpl)}).`,
    `- With the tag filter \`#task\`: **${cFilter.open}** open tasks, all in Lists/Tag filter.md.`,
    "- \"Today\" and \"Overdue\" use due, else scheduled. Start dates, created dates and done dates never put a task in a view.",
    "- Not shown, ever: .obsidian, .trash, .git, task-like lines in code fences, .canvas and .txt files, done and cancelled tasks.",
    "- Per-note counts in the table are the number of OPEN tasks the generator wrote.",
  ]);
}

// ================================================================= odd
function makeOdd(v, doJunction) {
  const t = (...l) => l;
  const put = (file, data, tests, shows) => { v.put(file, data); v.row(file, tests, shows); return Buffer.byteLength(data); };
  const tasks3 = t("- [ ] First task", `- [ ] Second task ${E.due} ${iso(1)}`, "- [ ] Third task #tag");
  let shown = 0;

  put("crlf.md", tasks3.join("\r\n") + "\r\n", "Every line ends CR LF", "3 open tasks; a write must keep every CR LF"); shown += 3;
  put("lf.md", tasks3.join("\n") + "\n", "Every line ends LF", "3 open tasks; a write must keep every LF"); shown += 3;
  put("mixed-crlf-lf.md", "# Mixed endings\r\n- [ ] One (CRLF)\n- [ ] Two (LF)\r\n- [ ] Three (CRLF)\n- [ ] Four (LF)\n", "Lines alternate CR LF and LF", "4 open tasks; each line keeps its own ending after a write"); shown += 4;
  put("cr-only.md", "- [ ] Old Mac one\r- [ ] Old Mac two\r- [ ] Old Mac three\r", "Lines end in a lone CR (no LF anywhere)", "Undefined: the file is one LF-line; whatever shows, a write must not corrupt it");
  put("bom-crlf.md", Buffer.concat([Buffer.from([0xef, 0xbb, 0xbf]), Buffer.from(tasks3.join("\r\n") + "\r\n", "utf8")]), "UTF-8 BOM, then CR LF line endings", "3 open tasks; the BOM must survive every write, also on the first line"); shown += 3;
  put("no-final-newline.md", "- [ ] First\n- [ ] Second\n- [ ] Last line has no newline", "No newline after the last line", "3 open tasks; completing the last one must not add a newline"); shown += 3;
  put("trailing-spaces-tabs.md", "- [ ] Two trailing spaces  \n- [ ] A trailing tab\t\n- [ ] Spaces and a tab \t \n- [ ] Date then spaces " + E.due + " " + iso(2) + "   \n", "Trailing spaces and tabs on task lines", "4 open tasks; a write must keep the trailing bytes of the line"); shown += 4;
  put("two-trailing-spaces.md", "- [ ] A task ending in two spaces (a Markdown line break)  \ncontinues on the next line\n\n- [ ] Another task  \n", "Two trailing spaces = a Markdown hard line break", "2 open tasks; the two spaces are kept"); shown += 2;
  put("tab-indent.md", "- [ ] Parent task\n\t- [ ] Child indented with a tab\n\t\t- [ ] Grandchild with two tabs\n- [ ] Next parent\n", "Indentation with tabs", "4 open tasks; the child and grandchild are subtasks"); shown += 4;
  const longLine = `- [ ] Task on a very long line ${"lorem ipsum ".repeat(16660)}end ${E.due} ${iso(3)}`;
  put("long-line-200k.md", `${longLine}\n- [ ] Normal task after the long line\n- [ ] Another normal task\n`, `One line of ${longLine.length} characters holding a task`, "3 open tasks; the long one is shown (the title may be cut); editing a normal task leaves the long line untouched"); shown += 3;
  put("empty-0-bytes.md", Buffer.alloc(0), "A file of 0 bytes", "Nothing, no error");
  put("not-utf8-latin1.md", Buffer.concat([Buffer.from("- [ ] Caf"), Buffer.from([0xe9]), Buffer.from(" au lait (Latin-1 byte E9)\n- [ ] Second task\n")]), "Not valid UTF-8 (Latin-1 bytes)", "Nothing shown (skipped, a warning in the diagnostics); a write is refused");
  put("utf16le-bom.md", Buffer.from("﻿- [ ] UTF-16 task one\r\n- [ ] UTF-16 task two\r\n", "utf16le"), "UTF-16 LE with BOM", "Nothing shown (not UTF-8: skipped with a warning); never written");
  const bigLine = (i) => `- [ ] Big file task ${i} ${E.due} ${iso(i % 30)}\n`;
  let big = "", bi = 0;
  const parts = [];
  let size = 0;
  while (size < 9 * 1024 * 1024) { const l = bigLine(bi++); parts.push(l); size += Buffer.byteLength(l); if (parts.length >= 20000) { big += parts.join(""); parts.length = 0; } }
  big += parts.join("");
  put("over-8mb.md", big, `A file of ${size} bytes (over the 8 MB limit) with ${bi} task lines`, "Nothing shown (skipped as too big, a warning in the diagnostics)");
  put("NOTE.MD", "- [ ] Upper-case extension task one\n- [ ] Upper-case extension task two\n", "File name with an upper-case .MD", "2 open tasks (extension is case-blind)"); shown += 2;
  put("ștefan-țară-🚀.md", "- [ ] Task in a note with Romanian letters and an emoji in its name\n- [ ] Second one ăâîșț\n", "File name with ș ț and an emoji", "2 open tasks, project named after the file"); shown += 2;
  put("folder-named.md/inner.md", "- [ ] Task in a note inside a folder called folder-named.md\n", "A FOLDER whose name ends .md, with a note inside", "1 open task (the folder itself is not read as a file and must not break the walk)"); shown += 1;
  put("duplicate-lines.md", "- [ ] Water the plants\n- [ ] Water the plants\n- [ ] Water the plants\n- [ ] Something else\n", "Three identical task lines in one file", "4 open tasks with different ids; completing the second must change only the second line"); shown += 4;
  put("read-only.md", "- [ ] Task in a read-only file\n- [ ] Second task in the read-only file\n", "The read-only attribute is set", "2 open tasks; a write is refused (nothing changes)"); shown += 2;
  fs.chmodSync(path.join(v.dir, "read-only.md"), 0o444);

  // The junction and its target, next to the vault inside the root.
  const target = path.join(root, "outside-target");
  fs.mkdirSync(target, { recursive: true });
  fs.writeFileSync(path.join(target, "secret.md"), `# Outside the vault\n\n- [ ] OUTSIDE task one: must never show\n- [ ] OUTSIDE task two ${E.due} ${TODAY}\n`);
  let junction = "created";
  if (doJunction) {
    const link = path.join(v.dir, "link-outside");
    try {
      execFileSync("cmd.exe", ["/c", "mklink", "/J", link, target], { stdio: "pipe" });
      if (!isLink(link)) throw new Error("not a link after mklink");
    } catch (e) {
      junction = `FAILED (${String(e.message).split("\n")[0]})`;
      console.warn(`make-test-vault: could not create the directory junction: ${junction}`);
      fs.mkdirSync(path.join(v.dir, "link-outside"), { recursive: true });
      fs.writeFileSync(path.join(v.dir, "link-outside", "README.md"), "The junction could not be created on this PC, so this is an ordinary empty-of-tasks folder.\n");
    }
  } else junction = "skipped";
  v.row("link-outside/ -> ../outside-target", junction === "created" ? "A directory junction (made with `mklink /J`) to a folder next to the vault, inside the root, holding outside-target/secret.md with 2 tasks" : `The junction was ${junction}; see the note below`, "Nothing from it: reparse points are never followed or written");

  writeReadme(v, [
    "## Counts", "",
    `- Open tasks to show: **${shown}** (the sum of the rows that give a number; cr-only.md is undefined and not counted). Nothing else may show: not-utf8-latin1.md, utf16le-bom.md, over-8mb.md, empty-0-bytes.md and everything behind link-outside are skipped.`,
    "- Each file is its own project (the note).",
    "- The way to check a write: copy first with `--pristine`, edit one task in Tickpane, then `node tools/vault-diff.mjs odd.pristine odd`. Exactly the one line may differ.",
    `- Directory junction link-outside -> ../outside-target: **${junction}**.`,
    junction === "created" ? "" : "- The junction could not be created here, so the \"never follow a link\" test cannot be done with this vault. Create it by hand with `mklink /J` or test it another way.",
    "- Folder `../outside-target` sits next to this vault in the root (shared by the odd vault and its .pristine copy); its tasks must never show and the file must stay byte for byte as generated.",
  ]);
  return junction;
}

// ================================================================= recurring
const RULES = [
  { text: "every day", unit: "day", n: 1 }, { text: "every 3 days", unit: "day", n: 3 }, { text: "every weekday", unit: "weekday", n: 1 },
  { text: "every week", unit: "week", n: 1 }, { text: "every 2 weeks", unit: "week", n: 2 },
  { text: "every week on Monday", unit: "week", n: 1, days: [1] }, { text: "every week on Tuesday, Friday", unit: "week", n: 1, days: [2, 5] },
  { text: "every other week", unit: "week", n: 2 },
  { text: "every month", unit: "month", n: 1 }, { text: "every month on the 15th", unit: "month", n: 1, dom: 15 }, { text: "every month on the last", unit: "month", n: 1, dom: "last" },
  { text: "every 2 months", unit: "month", n: 2 }, { text: "every month", unit: "month", n: 1, fixed: "2026-01-31", label: "from a 31st" },
  { text: "every year", unit: "year", n: 1 }, { text: "every year", unit: "year", n: 1, fixed: "2028-02-29", label: "from Feb 29" },
];
function addMonthsClamp(day, n) {
  const d = new Date(day * 86400000);
  let y = d.getUTCFullYear(), m = d.getUTCMonth() + n, dd = d.getUTCDate();
  y += Math.floor(m / 12); m = ((m % 12) + 12) % 12;
  return Math.round(Date.UTC(y, m, Math.min(dd, dim(y, m + 1))) / 86400000);
}
/** The generator's own oracle (from the contract's wording), not Tickpane's code: next date strictly after `ref`. */
function nextAfter(rule, ref) {
  switch (rule.unit) {
    case "day": return ref + rule.n;
    case "weekday": { let d = ref + 1; while (dowOf(d) === 0 || dowOf(d) === 6) d++; return d; }
    case "week": {
      if (!rule.days) return ref + 7 * rule.n;
      const monday = ref - ((dowOf(ref) + 6) % 7);
      const days = [...rule.days].sort((a, b) => ((a + 6) % 7) - ((b + 6) % 7));
      for (let p = 0; p < 10; p++) for (const wd of days) { const c = monday + 7 * rule.n * p + ((wd + 6) % 7); if (c > ref) return c; }
      return null;
    }
    case "month": {
      if (rule.dom == null) return addMonthsClamp(ref, rule.n);
      const d0 = new Date(ref * 86400000);
      for (let p = 0; p < 48; p++) {
        const mi = d0.getUTCMonth() + rule.n * p;
        const y = d0.getUTCFullYear() + Math.floor(mi / 12), m = ((mi % 12) + 12) % 12;
        const day = rule.dom === "last" ? dim(y, m + 1) : rule.dom;
        if (day > dim(y, m + 1)) continue;
        const c = Math.round(Date.UTC(y, m, day) / 86400000);
        if (c > ref) return c;
      }
      return null;
    }
    case "year": {
      const d = new Date(ref * 86400000);
      const y = d.getUTCFullYear() + rule.n;
      return Math.round(Date.UTC(y, d.getUTCMonth(), Math.min(d.getUTCDate(), dim(y, d.getUTCMonth() + 1))) / 86400000);
    }
  }
  return null;
}

function makeRecurring(v) {
  const base = TODAY;
  const patterns = [
    { file: "due-only.md", title: "Due date only", build: (b) => ({ due: b }) },
    { file: "scheduled-only.md", title: "Scheduled date only", build: (b) => ({ sched: b }) },
    { file: "start-only.md", title: "Start date only", build: (b) => ({ start: b }) },
    { file: "all-three.md", title: "Start, scheduled and due", build: (b) => ({ start: fromDays(toDays(b) - 5), sched: fromDays(toDays(b) - 2), due: b }) },
  ];
  let total = 0;
  for (const p of patterns) {
    const n = new Note(v, p.file);
    const out = [`# Repeating tasks: ${p.title}`, "", `Each line gives its rule, then the date(s). Expected result after completing it on ${TODAY} (the generator's own calculation, for the plain rule from the reference date and for \`when done\` from today): see README-vault.md.`, ""];
    const expect = [];
    for (const rule of RULES) for (const wd of [false, true]) {
      const b = rule.fixed ?? base;
      const f = p.build(b);
      const ruleText = `${rule.text}${wd ? " when done" : ""}`;
      const parts = [`- [ ] ${rule.text}${rule.label ? ` (${rule.label})` : ""}${wd ? " (when done)" : ""} ${E.repeat} ${ruleText}`];
      if (f.start) parts.push(`${E.start} ${f.start}`);
      if (f.sched) parts.push(`${E.sched} ${f.sched}`);
      if (f.due) parts.push(`${E.due} ${f.due}`);
      const ref = f.due ?? f.sched ?? f.start;
      const basis = wd ? toDays(TODAY) : toDays(ref);
      const nx = nextAfter(rule, basis);
      const line = parts.join(" ");
      n.t(line, { d: f.due ?? f.sched ?? null });
      const shift = (s) => fromDays(nx + (toDays(s) - toDays(ref)));
      expect.push(`${rule.text}${rule.label ? ` (${rule.label})` : ""}${wd ? " when done" : ""}: ${[f.start && `start ${shift(f.start)}`, f.sched && `scheduled ${shift(f.sched)}`, f.due && `due ${shift(f.due)}`].filter(Boolean).join(", ")}`);
    }
    total += n.tasks.length;
    v.put(p.file, [...out, ...n.lines, ""].join("\n"));
    v.row(p.file, `${p.title}: ${RULES.length} rules x (plain, when done) = ${n.tasks.length} supported repeating tasks`, `${n.tasks.length} open tasks; completing one marks it done today and inserts the next occurrence above it`);
    (v.expects ??= []).push([p.title, expect]);
  }
  const un = new Note(v, "unsupported.md");
  un.raw("# Rules Tickpane cannot read", "", "Completing any of these must be REFUSED with a sentence and the line left untouched.", "")
    .t(`- [ ] every 2nd Tuesday ${E.repeat} every 2nd Tuesday ${E.due} ${TODAY}`, { d: TODAY })
    .t(`- [ ] every January on the 15th ${E.repeat} every January on the 15th ${E.due} ${TODAY}`, { d: TODAY })
    .t(`- [ ] every month on the last Friday ${E.repeat} every month on the last Friday ${E.due} ${TODAY}`, { d: TODAY })
    .t(`- [ ] nonsense rule ${E.repeat} every nonsense ${E.due} ${TODAY}`, { d: TODAY })
    .t(`- [ ] bare every ${E.repeat} every ${E.due} ${TODAY}`, { d: TODAY })
    .t(`- [ ] empty rule ${E.repeat} ${E.due} ${TODAY}`, { d: TODAY });
  v.put("unsupported.md", un.text());
  v.row("unsupported.md", "Rules the plugin knows but Tickpane does not (and nonsense)", `${un.tasks.length} open tasks (Today); completing one is refused, nothing written`);
  const nd = new Note(v, "no-date.md");
  nd.raw("# Repeating without a date", "", "A repeating task needs a due, scheduled or start date; with none, completing is refused.", "")
    .t(`- [ ] No date, every day ${E.repeat} every day`).t(`- [ ] No date, every week when done ${E.repeat} every week when done`);
  v.put("no-date.md", nd.text());
  v.row("no-date.md", "Repeating tasks with no date at all", `${nd.tasks.length} open tasks (No date); completing is refused`);
  const c = counts(v.notes);
  const extra = [];
  for (const [title, ex] of v.expects) extra.push(`## Expected next dates: ${title}`, "", "Oracle written by the generator from the contract (week starts Monday; plain rules count from the task's reference date = due, else scheduled, else start; `when done` from today; other dates keep their distance from the reference). If Tickpane differs, check both.", "", ...ex.map((x) => `    ${x}`), "");
  writeReadme(v, [
    "## Counts", "",
    `- Open tasks: **${c.open}** in ${c.notesWithOpen} notes: ${cell(c)}. (${total} supported + ${un.tasks.length} unsupported + ${nd.tasks.length} undated repeating.)`,
    `- Dates are relative to ${TODAY}; the two fixed ones are 2026-01-31 (\"from a 31st\") and 2028-02-29 (\"from Feb 29\"), which sit in the past or future of that day.`,
  ], extra);
}

// ================================================================= huge
function mulberry32(a) { return () => { a |= 0; a = (a + 0x6d2b79f5) | 0; let t = Math.imul(a ^ (a >>> 15), 1 | a); t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t; return ((t ^ (t >>> 14)) >>> 0) / 4294967296; }; }
function makeHuge(v) {
  const rnd = mulberry32(20261113);
  const pick = (arr) => arr[Math.floor(rnd() * arr.length)];
  const words = ["review", "write", "call", "plan", "fix", "send", "read", "buy", "book", "check", "update", "draft", "clean", "pay", "ask", "ship", "test", "tidy"];
  const things = ["report", "budget", "invoice", "roadmap", "garden", "bike", "contract", "slides", "backlog", "taxes", "inbox", "kitchen", "release", "notes", "plan"];
  const tags = ["#work", "#home", "#errand", "#later", "#waiting", "#ședință"];
  const stats = { open: 0, done: 0, cancelled: 0, inprog: 0, overdue: 0, today: 0, upcoming: 0, undated: 0, tagged: 0, lines: 0, doneToday: 0, notes: 0, notesWithOpen: 0 };
  const taskLines = (n, dailyDate) => {
    const out = [];
    let hasOpen = false;
    for (let i = 0; i < n; i++) {
      const r = rnd();
      const status = r < 0.55 ? " " : r < 0.62 ? "/" : r < 0.92 ? "x" : "-";
      let line = `- [${status}] ${pick(words)} the ${pick(things)} ${Math.floor(rnd() * 900 + 100)}`;
      if (rnd() < 0.25) line += ` ${pick(tags)}`;
      if (line.includes("#")) stats.tagged++;
      const pr = rnd();
      if (pr < 0.05) line += ` ${E.p1}`; else if (pr < 0.12) line += ` ${E.p2}`; else if (pr < 0.2) line += ` ${E.p3}`;
      let date = null;
      const dr = rnd();
      if (dailyDate && dr < 0.6) date = dailyDate; else if (!dailyDate && dr < 0.5) date = iso(Math.floor(rnd() * 121) - 60);
      if (date) line += ` ${E.due} ${date}`;
      if (status === "x") { const dd = iso(-Math.floor(rnd() * 5)); line += ` ${E.done} ${dd}`; if (dd === TODAY) stats.doneToday++; stats.done++; }
      else if (status === "-") stats.cancelled++;
      else {
        hasOpen = true; stats.open++; if (status === "/") stats.inprog++;
        if (!date) stats.undated++; else if (date < TODAY) stats.overdue++; else if (date === TODAY) stats.today++; else stats.upcoming++;
      }
      stats.lines++;
      out.push(line);
      if (rnd() < 0.15 && i < n - 1) { out.push(`  - [ ] subtask of the above ${Math.floor(rnd() * 90 + 10)}`); stats.open++; stats.undated++; stats.lines++; hasOpen = true; i += 0; }
    }
    return { out, hasOpen };
  };
  const dailyCount = 2000, projCount = 3000;
  for (let i = 0; i < dailyCount; i++) {
    const dd = new Date(Date.UTC(2021, 0, 1) + i * 86400000);
    const ds = `${dd.getUTCFullYear()}-${pad(dd.getUTCMonth() + 1)}-${pad(dd.getUTCDate())}`;
    const n = 3 + Math.floor(rnd() * 5);
    const { out, hasOpen } = taskLines(n, ds);
    stats.notes++; if (hasOpen) stats.notesWithOpen++;
    v.put(`Daily/${dd.getUTCFullYear()}/${pad(dd.getUTCMonth() + 1)}/${ds}.md`, [`# ${ds}`, "", "## Tasks", ...out, "", "## Notes", "Some text.", ""].join("\n"));
  }
  for (let i = 0; i < projCount; i++) {
    const n = 4 + Math.floor(rnd() * 7);
    const area = `Area ${pad(i % 40)}`;
    const { out, hasOpen } = taskLines(n, null);
    stats.notes++; if (hasOpen) stats.notesWithOpen++;
    const half = Math.ceil(out.length / 2);
    v.put(`Projects/${area}/Project ${String(i).padStart(4, "0")}.md`, [`# Project ${i}`, "", "## Now", ...out.slice(0, half), "", "## Later", ...out.slice(half), ""].join("\n"));
  }
  for (let i = 0; i < 2000; i++) {
    v.put(`Reference/Topic ${pad(i % 50)}/Note ${String(i).padStart(4, "0")}.md`, `# Note ${i}\n\nReference text without any task. ${"Lorem ipsum dolor sit amet. ".repeat(3 + (i % 5))}\n\n- a bullet\n- another bullet\n`);
  }
  v.row("Daily/YYYY/MM/YYYY-MM-DD.md (2,000 notes)", "Daily notes 2021-01-01 onward, 3 to 7 tasks each, 60% dated on the note's own (old) day", "Mostly overdue tasks");
  v.row("Projects/Area NN/Project NNNN.md (3,000 notes)", "40 area folders, 4 to 10 tasks each under ## Now and ## Later; half dated within 60 days either side of today", "Overdue, Today, Upcoming and undated tasks");
  v.row("Reference/Topic NN/Note NNNN.md (2,000 notes)", "Notes without any task", "Nothing; not projects");
  writeReadme(v, [
    "## Counts (seeded PRNG 20261113: the same bytes every day except the dates)", "",
    `- Notes with tasks: **${stats.notes}**; notes without tasks: **2,000** (7,000 notes in all); task lines: **${stats.lines}**.`,
    `- Open tasks (status \`[ ]\` or \`[/]\`): **${stats.open}** in ${stats.notesWithOpen} notes (plus the inbox project). Of those: Overdue ${stats.overdue}, Today ${stats.today}, Upcoming ${stats.upcoming}, No date ${stats.undated}. In progress (\`[/]\`, open): ${stats.inprog}.`,
    `- Done: ${stats.done} (done today: ${stats.doneToday}); cancelled: ${stats.cancelled}; lines with a tag: ${stats.tagged}.`,
    "- Speed targets for this vault (contract): first read with no index under 3 s; with the saved index under 1 s; a rescan with nothing changed under 200 ms; an edit in one note shown within 5 s.",
  ]);
  return stats;
}

// ================================================================= copying
function copyTree(from, to) {
  fs.mkdirSync(to, { recursive: true });
  for (const e of fs.readdirSync(from, { withFileTypes: true })) {
    const a = path.join(from, e.name), b = path.join(to, e.name);
    if (e.isSymbolicLink()) {
      const target = fs.readlinkSync(a);
      execFileSync("cmd.exe", ["/c", "mklink", "/J", b, target.replace(/^\\\\\?\\/, "")], { stdio: "pipe" });
    } else if (e.isDirectory()) copyTree(a, b);
    else fs.copyFileSync(a, b); // keeps the read-only attribute
  }
}

// ================================================================= main
fs.mkdirSync(root, { recursive: true });
const jobs = [];
for (const name of uniqueNames) {
  const dir = path.join(root, name);
  const targets = [dir, ...(pristine ? [`${dir}.pristine`] : []), ...(name === "odd" ? [path.join(root, "outside-target")] : [])];
  for (const p of targets) {
    if (!insideRoot(p)) die(`refused: ${p} is not inside the root`);
    if ((fs.existsSync(p) || isLink(p)) && !force) die(`${p} already exists; pass --force to replace it`);
  }
  jobs.push({ name, dir, targets });
}
for (const j of jobs) {
  const t0 = Date.now();
  for (const p of j.targets) safeRemove(p);
  const v = new Vault(j.name, j.dir);
  fs.mkdirSync(j.dir, { recursive: true });
  let extra = "";
  if (j.name === "basic") makeBasic(v);
  else if (j.name === "odd") extra = ` (junction: ${makeOdd(v, true)})`;
  else if (j.name === "recurring") makeRecurring(v);
  else makeHuge(v);
  if (pristine) { copyTree(j.dir, `${j.dir}.pristine`); extra += " + pristine copy"; }
  console.log(`${j.name}: ${v.count} files, ${(v.bytes / 1048576).toFixed(1)} MB, ${((Date.now() - t0) / 1000).toFixed(1)} s -> ${j.dir}${extra}`);
}
