// The wording and decisions of the Troubleshooting and Back up and restore
// blocks of the settings. Pure functions, so that they can be tested; the
// components only show what these return.
import type { BackupPreview, BackupSkin, NotionMappingChange } from "./backend";

/** What the diagnostics hold, said under the button. */
export const DIAGNOSTICS_HINT =
  "A summary for a bug report: versions, the state of the sync and the queue, and recent errors — no tokens, task names or notes.";

/** Shown for a moment after the diagnostics are on the clipboard. */
export const COPIED_TEXT = "Copied";

/** The text after a successful export; nothing when the dialog was cancelled. */
export const savedText = (name: string | null | undefined): string | null => (name ? `Saved as ${name}.` : null);

/** Said when the restore went through. */
export const RESTORED_TEXT = "Restored.";

/** A message for the user from whatever a command rejected with. */
export const errorText = (reason: unknown): string => {
  if (typeof reason === "string" && reason.trim()) return reason;
  if (reason instanceof Error && reason.message.trim()) return reason.message;
  return "Something went wrong. Try again.";
};

/** "Glass opacity: 60 → 35". */
export const changeLine = (change: { setting: string; from: string; to: string }): string =>
  `${change.setting}: ${change.from} → ${change.to}`;

/** What happens to the Notion mapping; null when the file says nothing about it. */
export const notionMappingLine = (mapping: NotionMappingChange): string | null => {
  switch (mapping) {
    case "same":
      return "Notion mapping: unchanged";
    case "new":
      return "Notion mapping: replaced";
    case "invalid":
      return "Notion mapping: skipped, it could not be read";
    default:
      return null;
  }
};

/** What happens to one skin of the file. */
export const skinLine = (skin: BackupSkin): string => {
  if (!skin.ok) return `${skin.name}: skipped${skin.problem ? `, ${skin.problem}` : ""}`;
  return skin.replaces ? `${skin.name}: replaces the installed one` : `${skin.name}: installed`;
};

/** The calendars chosen in the file; null when there are none. */
export const calendarsLine = (count: number): string | null => {
  if (count <= 0) return null;
  return count === 1 ? "1 calendar chosen for the widget" : `${count} calendars chosen for the widget`;
};

/** The settings that could not be read; null when all could. */
export const ignoredLine = (ignored: string[]): string | null =>
  ignored.length === 0 ? null : `Could not be read, kept as they are: ${ignored.join(", ")}`;

/** The line naming the file, its version and the day it was made. */
export const originLine = (preview: Pick<BackupPreview, "file" | "app" | "exportedAt">): string => {
  const made = readableDate(preview.exportedAt);
  const version = preview.app ? `Tickpane ${preview.app}` : "an unknown version";
  return `${preview.file}, made by ${version}${made ? ` on ${made}` : ""}`;
};

/** "2026-11-12 09:30" from an RFC 3339 time; the text itself when it cannot be read; "" when empty. */
export const readableDate = (rfc3339: string): string => {
  const text = (rfc3339 ?? "").trim();
  if (!text) return "";
  const match = /^(\d{4}-\d{2}-\d{2})[T ](\d{2}:\d{2})/.exec(text);
  return match ? `${match[1]} ${match[2]}` : text;
};

/** Every line of the preview in order, as the page lists them (not the heading or the origin). */
export const previewLines = (preview: BackupPreview): string[] => {
  const lines: string[] = preview.changes.map(changeLine);
  preview.skins.forEach((skin) => lines.push(skinLine(skin)));
  const notion = notionMappingLine(preview.notionMapping);
  if (notion) lines.push(notion);
  const calendars = calendarsLine(preview.calendars);
  if (calendars) lines.push(calendars);
  return lines;
};

/** Whether applying the file would change anything: a setting, a skin to install, or the Notion mapping replaced. */
export const hasAnythingToRestore = (preview: BackupPreview): boolean =>
  preview.changes.length > 0 || preview.skins.some((skin) => skin.ok) || preview.notionMapping === "new";

/** Said when there is nothing to restore. */
export const NOTHING_TO_RESTORE = "Nothing in this file would change anything: your settings already match it.";
