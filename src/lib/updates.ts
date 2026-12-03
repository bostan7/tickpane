// The "Updates" block of the settings: what the state from Rust (see
// src-tauri/src/updates.rs) is worded as and which buttons it allows. Pure
// functions, so that they can be tested. Nothing here talks to the backend.

import { dayOf, daysBetween, formatDay, formatTime } from "./dates";

/** What `get_update_state` and the `update-state` event carry. Kept in step with UpdateState in src-tauri/src/updates.rs. */
export interface UpdateState {
  currentVersion: string;
  /** False: no update key in this copy, or a test copy without a mock update server. */
  canCheck: boolean;
  /** The sentence to show when `canCheck` is false. */
  cannotCheckReason: string | null;
  /** The "Check for updates automatically" setting. */
  automatic: boolean;
  phase: "idle" | "checking" | "downloading" | "installing";
  /** Milliseconds since the epoch of the last check that got an answer. */
  lastChecked: number | null;
  lastError: string | null;
  /** A newer version that was found. */
  update: { version: string; notes: string | null; date: string | null } | null;
  progress: { received: number; total: number | null } | null;
  /** A test run against the mock update server. */
  mock: boolean;
}

export const AUTOMATIC_NOTE =
  "Tickpane looks for a new version when it starts and once a day. It only asks GitHub for the latest version; nothing about you or your tasks is sent.";

export const INSTALL_NOTE = "Tickpane closes, installs the update and starts again. Tasks you ticked a moment ago are sent first.";

/** Shown when the state has not arrived yet. */
export const NO_KEY_FALLBACK = "This copy cannot check for updates.";

const NOTES_LIMIT = 600;

/** Whether a check, a download or an installation is under way. */
export const isBusy = (state: UpdateState): boolean => state.phase !== "idle";

/** "today at 14:05", "yesterday at 09:30", "on 3 Nov at 09:30". */
export function checkedWhen(at: number, now: number = Date.now()): string {
  const day = dayOf(new Date(at));
  const today = dayOf(new Date(now));
  const time = formatTime(at);
  const delta = daysBetween(today, day);
  if (delta === 0) return `today at ${time}`;
  if (delta === -1) return `yesterday at ${time}`;
  return `on ${formatDay(day, today)} at ${time}`;
}

/** The whole-number percent downloaded, or null when the size is not known. */
export function percent(progress: UpdateState["progress"]): number | null {
  if (!progress || progress.total === null || progress.total <= 0) return null;
  return Math.min(100, Math.max(0, Math.floor((progress.received / progress.total) * 100)));
}

/** The one line that says where things stand. Errors are a separate line (`errorLine`). */
export function statusLine(state: UpdateState, now: number = Date.now()): string {
  if (!state.canCheck) return state.cannotCheckReason ?? NO_KEY_FALLBACK;
  switch (state.phase) {
    case "checking":
      return "Checking…";
    case "downloading": {
      const done = percent(state.progress);
      return done === null ? "Downloading the update…" : `Downloading the update… ${done}%`;
    }
    case "installing":
      return "Installing… Tickpane restarts by itself.";
    case "idle":
      break;
  }
  if (state.update) return `Tickpane ${state.update.version} is ready to install.`;
  if (state.lastChecked === null) return "Not checked yet.";
  // The last check failed (its sentence is the error line): "up to date" would be a guess.
  if (state.lastError !== null) return `Tickpane ${state.currentVersion}. Last successful check ${checkedWhen(state.lastChecked, now)}.`;
  return `Tickpane ${state.currentVersion} is up to date. Checked ${checkedWhen(state.lastChecked, now)}.`;
}

/** The error to show, if any. Not shown while a new attempt is under way. */
export const errorLine = (state: UpdateState): string | null => (state.phase === "idle" ? state.lastError : null);

/** Whether "Check now" can be pressed. */
export const canCheckNow = (state: UpdateState): boolean => state.canCheck && !isBusy(state);

/** Whether the "Install and restart" button shows: a newer version is known and nothing is under way. */
export const showInstall = (state: UpdateState): boolean => state.canCheck && state.update !== null && state.phase === "idle";

/** What "Check now" says on the button. */
export const checkLabel = (state: UpdateState): string => (state.phase === "checking" ? "Checking…" : "Check now");

/** What "Install and restart" says on the button. */
export const installLabel = (state: UpdateState): string => (state.phase === "idle" ? "Install and restart" : "Installing…");

/** Release notes as plain text: line endings unified, blank runs squeezed, cut to a sensible length. Null when empty. */
export function plainNotes(notes: string | null | undefined, limit: number = NOTES_LIMIT): string | null {
  if (!notes) return null;
  const text = notes
    .replace(/\r\n?/g, "\n")
    .replace(/[ \t]+\n/g, "\n")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
  if (text === "") return null;
  if (text.length <= limit) return text;
  // Do not cut inside a surrogate pair.
  let end = limit;
  const code = text.charCodeAt(end - 1);
  if (code >= 0xd800 && code <= 0xdbff) end -= 1;
  return `${text.slice(0, end).trimEnd()}…`;
}

/** "Released 12 Nov 2026", or null when the date is missing or unreadable. */
export function releasedLine(date: string | null | undefined): string | null {
  if (!date) return null;
  const at = Date.parse(date);
  if (Number.isNaN(at)) return null;
  const text = new Intl.DateTimeFormat(undefined, { day: "numeric", month: "short", year: "numeric" }).format(at);
  return `Released ${text}`;
}
