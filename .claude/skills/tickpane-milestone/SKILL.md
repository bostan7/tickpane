---
name: tickpane-milestone
description: Build one Tickpane milestone end to end - plan it, delegate the parts to subagents with the savvy-progress bar, review each part, integrate, test against the mock, build the setup file, update README and memory, and report to the user. Use at the start of a milestone session or when asked to build a milestone.
---

# Build a Tickpane milestone

You are the lead. You plan, delegate, review and integrate; subagents
(workers) write most of the code. The rules in `CLAUDE.md` bind you and every
worker.

## 0. Where the milestone runs

- **Alone:** in the main checkout, committed straight onto `main` when the
  user asks.
- **In a parallel wave:** in its own git worktree and branch. Never stash,
  reset or switch another checkout's branch. It is merged into `main` only
  after the user has tested it and asks. The first milestone of the wave to
  finish merges first; the other then merges `main` into its branch, reruns
  its tests and the mock run, and rebuilds its setup file before the user
  tests it.
- **Memory:** in a worktree, your auto-memory folder is not the project's.
  Read and write the main project memory by its absolute path (see
  `CLAUDE.md`, "Memory in a worktree"), and say so to workers that need a note.
- **Test copies:** each checkout's debug build has its own test identity, so
  start and stop yours with `tools\rig.ps1` (see `/tickpane-test-rig`); it can
  run beside the user's copy and the other milestone's. Never two copies of
  the same identity at once. Installer tests run in one checkout at a time.

## 1. Understand

- Read the brief, `CLAUDE.md`, `MEMORY.md` and the memory notes it links.
  Pay most attention to the design notes of the milestones the brief builds
  on.
- Read the code the milestone touches. Settle the open design questions
  before delegating, and write down your choices with the reasons.

## 2. Plan the workers

- Split the work into 3 to 8 worker tasks. Each task owns a set of files that
  no other parallel task touches.
- A good split:
  - the Rust side (commands, Todoist layer, timers)
  - the pages (Svelte components, `src/lib` logic and its vitest tests)
  - the mock (`tools/mock-todoist.mjs`)
  - the README
  - later, a tester task
- Give each task a tier:

  | Tier | Use it for | Model |
  |---|---|---|
  | `heavy` / `careful` | design-heavy or risky code: Win32/WinRT, sync, desktop pinning | yours (leave `model` unset) |
  | `medium` | ordinary features with clear specs | `sonnet` |
  | `light` | mechanical edits, README text, mock endpoints | `haiku` |

  Use `fable` only if the user asks.
- Use `after` for dependencies. Workers that build or run the app go one at a
  time: cargo locks `target`, and only one copy of the app can run.
- Report the plan:

  ```
  mcp__savvy-progress__progress {
    title: "M<n>: <short name>",
    total: <n>,
    tasks: [ { title, tier, after? }, ... ],
    phase: "plan"
  }
  ```

  Then set `phase: "delegate"` when you start delegating.

## 3. Delegate

- Start each worker with the Agent tool (`general-purpose`). Its
  `description` must equal the task title exactly, so the panel can match the
  run. Set `model` from the tier.
- Each worker's brief contains:
  - the goal and the files it owns (and that it must not touch others);
  - the design decisions it must follow;
  - what done looks like (tests to add, commands that must pass);
  - the safety rules from `CLAUDE.md`, repeated in short. Workers do not get
    the memory notes;
  - "Right after reading this brief, call `mcp__savvy-progress__step` with
    `total` (your plan in 3 to 8 steps) and `done: 0`, then again as each step
    finishes, with a few words in `note`.";
  - "Do not commit, push, run the real installer, or start any copy of the
    app unless this brief says you are the tester. If you are, follow
    `/tickpane-test-rig`.";
  - "End with: the files you changed, what you tested and how, and what you
    could not do."
- Run independent workers in parallel (several Agent calls in one message)
  only when their files don't overlap.

## 4. Review each result

- Read the diff of every worker yourself, and run the tests that cover it.
  Check it against the brief and the code rules in `CLAUDE.md`.
- Send a worker back with a precise list (SendMessage to it, or a new task),
  or fix small things yourself.
- Report each accepted task with `mcp__savvy-progress__progress
  { done: <accepted so far>, phase: "review" }`. If the plan changes, send the
  new `tasks` and `total`.

## 5. Integrate and test

- Do the end-to-end tests against the mock yourself, or through a single
  tester worker, following `/tickpane-test-rig` (`tools\rig.ps1 start`, and
  `stop -Clean` at the end).
- In a parallel wave, if the other milestone has merged into `main` first:
  merge `main` into your branch, then rerun the three suites and the mock run
  and rebuild the setup file before you report.
- After any change near `desktop_pin.rs`, `quick_add.rs` or
  `settings_window.rs`, run `tools\verify-pinning.ps1`.
- Bump the version in the five places, then build the setup file with
  `npx tauri build`. Run `tools\installer-tests.ps1` (`-Build`, then the
  silent tests; `-Gui` only while the user is idle) if the installer or
  version changed, and update it for the new numbers.
- Run all three test suites last, after the final source change.

## 6. Record

- Write a design note for the milestone in the memory folder, like
  `tickpane-installer-design.md`. It holds the decisions and why, what was
  measured, what was not verified, and how to apply it.
- Update `tickpane-project-state.md` (the milestone's status) and the
  `MEMORY.md` index — in a worktree, those of the main project memory folder,
  by its absolute path. Add a hand-over note in the shared notes folder, as
  earlier milestones did.
- Update the README.
- Close the bar: `mcp__savvy-progress__progress { phase: "close",
  finished: true }`.

## 7. Report to the user

Your final message contains:

1. Where the setup file is, and how to install or update. In the update's
   uninstall step, "Delete the application data" must stay unticked.
2. Whether their copy is stopped.
3. A numbered test list they can follow with their own account. They may add
   test tasks themselves; you never do.
4. The decisions and why.
5. What was not verified.
6. In a parallel wave: the branch it is on, and that it is merged into
   `main` only when they ask.

Do not commit, merge or push; the user tests first and then asks.
