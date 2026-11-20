// Google Calendar and Outlook Calendar each have an engine and a reading of
// their own. The widget shows one list: this merges the two readings. Pure
// functions, so the rules can be tested.

import type { CalendarData, CalendarEvent, CalendarState } from "./backend";
import { dayOf } from "./dates";

/** From the worst to the quietest: the merged state is the first of these that either reading has. */
const WORST: CalendarState[] = ["signedOut", "error", "offline", "syncing", "ok", "off"];

/** The day an event starts on, the PC's local day for a timed one, and whether it is all-day. */
function startOf(event: CalendarEvent): { day: string; allDay: boolean; at: number } {
  const date = event.start?.date?.trim();
  if (date) return { day: date, allDay: true, at: 0 };
  const text = event.start?.dateTime?.trim();
  const at = text ? new Date(text).getTime() : Number.NaN;
  // Unreadable starts go last; the widget leaves them out anyway.
  if (Number.isNaN(at)) return { day: "9999-99-99", allDay: false, at: 0 };
  return { day: dayOf(new Date(at)), allDay: false, at };
}

function compareEvents(a: CalendarEvent, b: CalendarEvent): number {
  const x = startOf(a);
  const y = startOf(b);
  if (x.day !== y.day) return x.day < y.day ? -1 : 1;
  if (x.allDay !== y.allDay) return x.allDay ? -1 : 1;
  if (x.at !== y.at) return x.at - y.at;
  if (a.title !== b.title) return a.title < b.title ? -1 : 1;
  return a.key < b.key ? -1 : a.key > b.key ? 1 : 0;
}

function worse(a: CalendarState, b: CalendarState): CalendarState {
  return WORST.indexOf(a) <= WORST.indexOf(b) ? a : b;
}

/**
 * Both readings as one. Null only when both are null. With one reading, its
 * events and state are kept as they are (sorted), so Google alone looks as it
 * did before Outlook existed.
 */
export function mergeCalendars(google: CalendarData | null, outlook: CalendarData | null): CalendarData | null {
  if (!google && !outlook) return null;
  const base = (google ?? outlook)!;
  const events = [...(google?.events ?? []), ...(outlook?.events ?? [])].sort(compareEvents);
  if (!google || !outlook) return { ...base, events };

  // Each message carries its provider's name only when both have one.
  const both = Boolean(google.message && outlook.message);
  const messages = [
    google.message ? (both ? `Google Calendar: ${google.message}` : google.message) : null,
    outlook.message ? (both ? `Outlook: ${outlook.message}` : outlook.message) : null,
  ].filter((text): text is string => text !== null);
  const synced = [google.syncedAt, outlook.syncedAt].filter((at): at is number => typeof at === "number");
  return {
    ...base,
    events,
    state: worse(google.state, outlook.state),
    message: messages.length > 0 ? messages.join(" ") : null,
    syncedAt: synced.length > 0 ? Math.min(...synced) : null,
  };
}

/** What the footer says about the calendars, only when the user has to know; the cached events stay shown. */
export function calendarNote(google: CalendarData | null, outlook: CalendarData | null): string | null {
  const notes: string[] = [];
  if (google?.state === "signedOut") notes.push("Google Calendar: sign in to Google again in Settings.");
  else if (google?.state === "error") notes.push(google.message ?? "Google Calendar could not be read.");
  if (outlook?.state === "signedOut") notes.push("Outlook: sign in to Microsoft again in Settings.");
  else if (outlook?.state === "error") notes.push(outlook.message ?? "Outlook could not be read.");
  return notes.length > 0 ? notes.join(" ") : null;
}
