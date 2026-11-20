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

/** The permission that lets Tickpane add and change events on the user's own calendars. */
export const CALENDAR_WRITE_SCOPE = "https://www.googleapis.com/auth/calendar.events.owned";

/**
 * What was allowed at sign-in, as a phrase; null while signed out or when
 * nothing was allowed. `calendarWrite` counts only with `calendar`.
 */
export function allowedText(tasks: boolean, calendar: boolean, calendarWrite = false): string | null {
  const calendarText = calendarWrite ? "Google Calendar (add and change events)" : "Google Calendar (read only)";
  if (tasks && calendar) return `Google Tasks and ${calendarText}`;
  if (tasks) return "Google Tasks";
  if (calendar) return calendarText;
  return null;
}

type Allowed = Pick<GoogleStatus, "tasksAllowed" | "calendarAllowed"> & Partial<Pick<GoogleStatus, "calendarWriteAllowed">>;

/** The line that says what a signed-in Google allows, from the status or from how a sign-in ended. */
export function allowedLine(allowed: Allowed): string {
  const text = allowedText(allowed.tasksAllowed, allowed.calendarAllowed, allowed.calendarWriteAllowed ?? false);
  return text ? `Allowed: ${text}.` : "Nothing is allowed yet.";
}

/** Under the tick for adding and changing events at sign-in. */
export const CALENDAR_WRITE_NOTE = "Tickpane never sends invitations or updates to guests. Events with guests stay read only.";

/** What a signed-in Google Calendar lets the widget do with events; null without Calendar. */
export function calendarEventsLine(allowed: Allowed): string | null {
  if (!allowed.calendarAllowed) return null;
  return allowed.calendarWriteAllowed
    ? "Tickpane can add and change your own events without guests, on calendars you own. It never sends invitations or updates to guests."
    : "Events are read only.";
}

/**
 * How to let Tickpane add and change events once Calendar is allowed read
 * only: the permission has to be added to the user's own Google Cloud project
 * first, and a desktop app cannot ask for more later, so it takes signing in
 * again. Null when it is allowed already, or without Calendar.
 */
export function calendarWriteHint(allowed: Allowed): string | null {
  if (!allowed.calendarAllowed || allowed.calendarWriteAllowed) return null;
  return `To add and change events from the widget, add the scope ${CALENDAR_WRITE_SCOPE} under Data Access in your Google Cloud project, then sign in again with “Add and change events on my own calendars” ticked. Google does not let a desktop app add permissions later.`;
}

/** What the list of calendars says about them. */
export function calendarsNote(allowed: Pick<GoogleStatus, "calendarWriteAllowed">): string {
  return allowed.calendarWriteAllowed
    ? "Their events show in Today, the Timeline and Upcoming. On the ones you own, Tickpane can add and change your events without guests."
    : "Tickpane only reads them. Their events show in Today, the Timeline and Upcoming.";
}

/** Whether the list marks a calendar "read only": chosen for the widget, events may be changed, but not on this one. */
export function readOnlyCalendar(calendar: Pick<CalendarInfo, "id" | "writable">, chosen: readonly string[], allowed: Pick<GoogleStatus, "calendarWriteAllowed">): boolean {
  return allowed.calendarWriteAllowed && chosen.includes(calendar.id) && !calendar.writable;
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

/** The two Calendar ticks of the sign-in boxes. */
export interface CalendarTicks {
  calendar: boolean;
  /** Add and change events on my own calendars; only with `calendar`. */
  write: boolean;
}

/**
 * The Calendar ticks once the saved sign-in's permission to change events is
 * known (`calendarWriteGranted`, which stays true after Google has refused the
 * sign-in): with it, "Add and change events" starts ticked, and Calendar's
 * tick with it, so that signing in again keeps it; without it, unticked, as on
 * a first sign-in. The page applies this only when that permission changes,
 * so the user can still untick the box. Never ticked without Calendar.
 */
export function startingCalendarTicks(status: Pick<GoogleStatus, "calendarWriteGranted">, ticks: CalendarTicks): CalendarTicks {
  return status.calendarWriteGranted ? { calendar: true, write: true } : { calendar: ticks.calendar, write: false };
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
