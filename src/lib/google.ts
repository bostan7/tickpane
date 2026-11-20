// What the Google section of the settings and the widget's connect screen say
// and allow for a given Google status. Pure functions, so the rules can be
// tested; the components only show what these return.

import type { CalendarInfo, GoogleSignIn, GoogleStatus, SourceInfo } from "./backend";

/** Which of the four screens of the Google section applies. */
export type GoogleStage = "noClient" | "signedOut" | "waiting" | "signedIn";

/**
 * `waiting` is the page's own knowledge that a sign-in was started and its end
 * has not come yet (the command has returned, the event has not).
 */
export function googleStage(status: GoogleStatus, waiting: boolean): GoogleStage {
  // A sign-in waiting for the browser comes first, also while signed in: signing in again.
  if (waiting || status.signingIn) return "waiting";
  if (status.signedIn) return "signedIn";
  return status.clientSaved ? "signedOut" : "noClient";
}

/** What was allowed at sign-in, as a phrase; null while signed out or when nothing was allowed. */
export function allowedText(tasks: boolean, calendar: boolean): string | null {
  if (tasks && calendar) return "Google Tasks and Google Calendar (read only)";
  if (tasks) return "Google Tasks";
  if (calendar) return "Google Calendar (read only)";
  return null;
}

/** The line that says what a signed-in Google allows, from the status or from how a sign-in ended. */
export function allowedLine(allowed: Pick<GoogleStatus, "tasksAllowed" | "calendarAllowed">): string {
  const text = allowedText(allowed.tasksAllowed, allowed.calendarAllowed);
  return text ? `Allowed: ${text}.` : "Nothing is allowed yet.";
}

/**
 * Google does not let a desktop app add permissions later, so what was left
 * out can only be added by signing in again: a sentence saying so, or null
 * when both were allowed.
 */
export function addLaterHint(allowed: Pick<GoogleStatus, "tasksAllowed" | "calendarAllowed">): string | null {
  if (allowed.tasksAllowed && allowed.calendarAllowed) return null;
  const missing = allowed.tasksAllowed ? "Google Calendar" : "Google Tasks";
  return `To add ${missing}, sign out and sign in again with it ticked. Google does not let a desktop app add permissions later.`;
}

/** Whether the sign-in button can be pressed: at least one of the two ticks is needed. */
export const canSignIn = (tasks: boolean, calendar: boolean) => tasks || calendar;

/** Whether the client can be saved: both fields hold something. The backend checks their shape. */
export const canSaveClient = (clientId: string, clientSecret: string) => clientId.trim() !== "" && clientSecret.trim() !== "";

/** The question before signing out. */
export const SIGN_OUT_QUESTION = "Sign out of Google?";
export const SIGN_OUT_TEXT =
  "This signs Google Tasks and Google Calendar out on this PC, removes their copies kept here, and asks Google to revoke Tickpane’s access. Nothing changes in your Google account’s tasks or calendars. Your OAuth client stays saved.";

/** What a finished sign-in says: a failure in the error style, a note (such as a setup sentence) in the warning style. */
export function signInOutcome(result: GoogleSignIn): { tone: "error" | "note" | "ok"; text: string } | null {
  if (result.state === "cancelled") return null;
  if (result.state === "failed") return { tone: "error", text: result.message ?? "Google did not sign you in. Try again." };
  return result.message ? { tone: "note", text: result.message } : { tone: "ok", text: allowedLine(result) };
}

/** The list of calendars the widget shows after one is ticked or unticked. */
export function toggledCalendars(chosen: string[], id: string, on: boolean): string[] {
  const without = chosen.filter((each) => each !== id);
  return on ? [...without, id] : without;
}

/** The calendars as the list shows them: the primary one first, then by name. */
export function sortedCalendars(calendars: CalendarInfo[]): CalendarInfo[] {
  return [...calendars].sort((a, b) => Number(b.primary) - Number(a.primary) || a.name.localeCompare(b.name));
}

/** What the Google Tasks card says in place of a token field, or null when it is not Google's card. */
export function googleTasksCardNote(source: Pick<SourceInfo, "kind" | "connected" | "setup">, status: Pick<GoogleStatus, "tasksAllowed">): string | null {
  if (source.kind !== "googletasks") return null;
  if (!source.connected || !status.tasksAllowed) return "Sign in with Google in the Google section below.";
  return null;
}

/**
 * Whether the Google Tasks card may say "Connected.": not while the sign-in
 * stands without Google Tasks allowed (for Google Calendar alone), where the
 * card's sentence says Google Tasks was not allowed instead.
 */
export function googleTasksShowsConnected(status: Pick<GoogleStatus, "signedIn" | "tasksAllowed">): boolean {
  return !(status.signedIn && !status.tasksAllowed);
}
