// "Keep my tasks on this PC": the plain words and the small pure rules the
// first-start chooser, the connect screen and the settings card share.

import type { UiState } from "./backend";

/** The honest limits of keeping tasks in a file on this PC, in plain words. */
export const THIS_PC_LIMITS: readonly string[] = [
  "Dates only, no times of day.",
  "Each file is a list. To move a task to another list, move its line in a text editor.",
  "Calendar events still need a Google or Microsoft sign-in.",
  "To see your tasks on your phone, keep the folder in OneDrive or Dropbox.",
];

/** Where "On this PC" says its tasks live when the folder cannot be known. */
export const THIS_PC_FALLBACK_PLACE = "a Tickpane folder in your Documents folder";

/** The note new tasks go to under "On this PC", as a path; null when the folder is not known. */
export function thisPcNote(ui: { markdown: Pick<UiState["markdown"], "thisPcFolder"> & { options: Pick<UiState["markdown"]["options"], "inbox"> } }): string | null {
  const folder = ui.markdown.thisPcFolder;
  if (!folder) return null;
  const inbox = ui.markdown.options.inbox.replace(/\//g, "\\").replace(/^\\+/, "");
  return `${folder.replace(/\\+$/, "")}\\${inbox}`;
}

/** The last three parts of a path, joined with a backslash: `Documents\Tickpane\Tickpane.md`. */
export function shortPlace(path: string): string {
  const parts = path.split(/[\\/]+/).filter((part) => part !== "");
  return parts.slice(-3).join("\\");
}

/** The place to name in a sentence: the short note path, or the plain fallback. */
export function thisPcPlace(ui: Parameters<typeof thisPcNote>[0]): string {
  const note = thisPcNote(ui);
  return note ? shortPlace(note) : THIS_PC_FALLBACK_PLACE;
}

/** The sentence under "On this PC" saying what is kept where; `place` comes from `thisPcPlace`. */
export function thisPcSentence(place: string): string {
  return `Your tasks are kept in a file on this PC, ${place}, that you can open in any text editor.`;
}

/** In a test run, where the one-click folder is made. */
export const testRunNote = (testRoot: string) => `This test run makes the folder inside ${testRoot}.`;

/**
 * The first-start chooser shows while the widget is on its connect screen,
 * the backend says no source was ever chosen, and no account was picked on
 * this page yet.
 */
export function showsChooser(chooseSource: boolean, body: string, pickedAccount: boolean): boolean {
  return chooseSource && body === "connect" && !pickedAccount;
}
