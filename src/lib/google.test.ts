import { describe, expect, it } from "vitest";
import type { CalendarInfo, GoogleSignIn, GoogleStatus } from "./backend";
import {
  CALENDAR_WRITE_NOTE,
  CALENDAR_WRITE_SCOPE,
  addLaterHint,
  allowedLine,
  allowedText,
  calendarEventsLine,
  calendarWriteHint,
  calendarsNote,
  canSaveClient,
  canSignIn,
  googleStage,
  googleTasksCardNote,
  googleTasksShowsConnected,
  readOnlyCalendar,
  signInOutcome,
  sortedCalendars,
  startingCalendarTicks,
  toggledCalendars,
} from "./google";

const status = (fields: Partial<GoogleStatus> = {}): GoogleStatus => ({
  clientSaved: false,
  clientIdHint: null,
  signedIn: false,
  tasksAllowed: false,
  calendarAllowed: false,
  calendarWriteAllowed: false,
  calendarWriteGranted: false,
  signingIn: false,
  problem: null,
  clientEntry: "Tickpane: Google OAuth client",
  tokenEntry: "Tickpane: Google refresh token",
  calendars: [],
  ...fields,
});

describe("which Google screen shows", () => {
  it("asks for the client first, then the sign-in", () => {
    expect(googleStage(status(), false)).toBe("noClient");
    expect(googleStage(status({ clientSaved: true }), false)).toBe("signedOut");
  });

  it("waits while a sign-in is open, whether the backend or the page knows", () => {
    expect(googleStage(status({ clientSaved: true, signingIn: true }), false)).toBe("waiting");
    expect(googleStage(status({ clientSaved: true }), true)).toBe("waiting");
  });

  it("shows signed in, unless it is signing in again", () => {
    expect(googleStage(status({ clientSaved: true, signedIn: true }), false)).toBe("signedIn");
    expect(googleStage(status({ clientSaved: true, signedIn: true }), true)).toBe("waiting");
  });
});

describe("what is allowed", () => {
  it("names both, either, or none", () => {
    expect(allowedText(true, true)).toBe("Google Tasks and Google Calendar (read only)");
    expect(allowedText(true, false)).toBe("Google Tasks");
    expect(allowedText(false, true)).toBe("Google Calendar (read only)");
    expect(allowedText(false, false)).toBeNull();
    expect(allowedLine({ tasksAllowed: true, calendarAllowed: false })).toBe("Allowed: Google Tasks.");
  });

  it("says when events can be added and changed", () => {
    expect(allowedText(true, true, true)).toBe("Google Tasks and Google Calendar (add and change events)");
    expect(allowedText(false, true, true)).toBe("Google Calendar (add and change events)");
    // Without Calendar there are no events to change.
    expect(allowedText(true, false, true)).toBe("Google Tasks");
    expect(allowedText(false, false, true)).toBeNull();
    expect(allowedLine({ tasksAllowed: true, calendarAllowed: true, calendarWriteAllowed: true })).toBe("Allowed: Google Tasks and Google Calendar (add and change events).");
    expect(allowedLine({ tasksAllowed: true, calendarAllowed: true, calendarWriteAllowed: false })).toBe("Allowed: Google Tasks and Google Calendar (read only).");
    expect(allowedLine(status({ signedIn: true, calendarAllowed: true, calendarWriteAllowed: true }))).toBe("Allowed: Google Calendar (add and change events).");
  });

  it("says what the widget can do with events, and how to be allowed more", () => {
    expect(calendarEventsLine({ tasksAllowed: true, calendarAllowed: false })).toBeNull();
    expect(calendarEventsLine({ tasksAllowed: true, calendarAllowed: true, calendarWriteAllowed: false })).toBe("Events are read only.");
    expect(calendarEventsLine({ tasksAllowed: true, calendarAllowed: true, calendarWriteAllowed: true })).toMatch(/^Tickpane can add and change your own events without guests, on calendars you own\. It never sends invitations or updates to guests\.$/);
    expect(CALENDAR_WRITE_NOTE).toMatch(/never sends invitations or updates to guests/);

    expect(CALENDAR_WRITE_SCOPE).toBe("https://www.googleapis.com/auth/calendar.events.owned");
    const hint = calendarWriteHint({ tasksAllowed: false, calendarAllowed: true, calendarWriteAllowed: false });
    expect(hint).toContain(CALENDAR_WRITE_SCOPE);
    expect(hint).toMatch(/under Data Access in your Google Cloud project, then sign in again with “Add and change events on my own calendars” ticked/);
    expect(calendarWriteHint({ tasksAllowed: false, calendarAllowed: true, calendarWriteAllowed: true })).toBeNull();
    expect(calendarWriteHint({ tasksAllowed: true, calendarAllowed: false, calendarWriteAllowed: false })).toBeNull();
  });

  it("says how to add what was left out, and nothing when both are in", () => {
    expect(addLaterHint({ tasksAllowed: true, calendarAllowed: true })).toBeNull();
    expect(addLaterHint({ tasksAllowed: true, calendarAllowed: false })).toMatch(/add Google Calendar.*sign out and sign in again/);
    expect(addLaterHint({ tasksAllowed: false, calendarAllowed: true })).toMatch(/add Google Tasks/);
  });

  it("keeps “Add and change events” ticked for signing in again after Google refused a sign-in that had it", () => {
    const refused = (calendarWriteGranted: boolean) => status({ clientSaved: true, signedIn: false, problem: "Google signed Tickpane out. Sign in with Google again.", calendarWriteGranted });
    // The boxes as they start: Calendar ticked, changing events not.
    const fresh = { calendar: true, write: false };
    expect(startingCalendarTicks(refused(true), fresh)).toEqual({ calendar: true, write: true });
    // Calendar's tick comes back with it.
    expect(startingCalendarTicks(refused(true), { calendar: false, write: false })).toEqual({ calendar: true, write: true });
    // Without the permission it starts unticked, as on a first sign-in; Calendar's tick stays as it is.
    expect(startingCalendarTicks(refused(false), fresh)).toEqual({ calendar: true, write: false });
    expect(startingCalendarTicks(refused(false), { calendar: true, write: true })).toEqual({ calendar: true, write: false });
    expect(startingCalendarTicks(refused(false), { calendar: false, write: false })).toEqual({ calendar: false, write: false });
    // After a sign-out the saved sign-in is gone, and the box with it.
    expect(startingCalendarTicks(status({ clientSaved: true }), fresh)).toEqual({ calendar: true, write: false });
  });

  it("never ticks “Add and change events” without Calendar", () => {
    for (const calendarWriteGranted of [false, true]) {
      for (const calendar of [false, true]) {
        for (const write of [false, true]) {
          const ticks = startingCalendarTicks({ calendarWriteGranted }, { calendar, write });
          expect(!ticks.write || ticks.calendar, `granted ${calendarWriteGranted}, calendar ${calendar}, write ${write}`).toBe(true);
        }
      }
    }
  });

  it("needs at least one tick to sign in, and both client fields to save", () => {
    expect(canSignIn(false, false)).toBe(false);
    expect(canSignIn(true, false)).toBe(true);
    expect(canSignIn(false, true)).toBe(true);
    expect(canSaveClient("id.apps.googleusercontent.com", "")).toBe(false);
    expect(canSaveClient(" ", "secret")).toBe(false);
    expect(canSaveClient("id.apps.googleusercontent.com", "secret")).toBe(true);
  });
});

describe("how a sign-in ended", () => {
  const result = (fields: Partial<GoogleSignIn>): GoogleSignIn => ({ state: "done", message: null, tasksAllowed: true, calendarAllowed: false, calendarWriteAllowed: false, ...fields });

  it("says nothing for a cancel, and the message for a failure", () => {
    expect(signInOutcome(result({ state: "cancelled" }))).toBeNull();
    expect(signInOutcome(result({ state: "failed", message: "You did not allow Tickpane in the browser." }))).toEqual({ tone: "error", text: "You did not allow Tickpane in the browser." });
    expect(signInOutcome(result({ state: "failed" }))?.tone).toBe("error");
  });

  it("says what is allowed, or the note that came with it", () => {
    expect(signInOutcome(result({}))).toEqual({ tone: "ok", text: "Allowed: Google Tasks." });
    expect(signInOutcome(result({ calendarAllowed: true, calendarWriteAllowed: true }))).toEqual({ tone: "ok", text: "Allowed: Google Tasks and Google Calendar (add and change events)." });
    expect(signInOutcome(result({ message: "The Google Tasks API is not turned on." }))).toEqual({ tone: "note", text: "The Google Tasks API is not turned on." });
  });
});

describe("the calendar list", () => {
  const calendar = (id: string, name: string, primary = false): CalendarInfo => ({ id, name, color: null, primary, chosen: false, writable: false });

  it("adds and removes one id without repeating it", () => {
    expect(toggledCalendars(["a"], "b", true)).toEqual(["a", "b"]);
    expect(toggledCalendars(["a", "b"], "b", true)).toEqual(["a", "b"]);
    expect(toggledCalendars(["a", "b"], "a", false)).toEqual(["b"]);
    expect(toggledCalendars([], "a", false)).toEqual([]);
  });

  it("puts the primary calendar first, then sorts by name", () => {
    const sorted = sortedCalendars([calendar("w", "Work"), calendar("h", "Holidays"), calendar("p", "Personal", true)]);
    expect(sorted.map((each) => each.id)).toEqual(["p", "h", "w"]);
  });

  it("marks a chosen calendar read only only while events can be changed elsewhere", () => {
    const shared = calendar("s", "Shared");
    const own = { ...calendar("p", "Personal", true), writable: true };
    expect(readOnlyCalendar(shared, ["s", "p"], { calendarWriteAllowed: true })).toBe(true);
    expect(readOnlyCalendar(own, ["s", "p"], { calendarWriteAllowed: true })).toBe(false);
    // Not shown in the widget, or nothing can be changed anywhere: no mark.
    expect(readOnlyCalendar(shared, ["p"], { calendarWriteAllowed: true })).toBe(false);
    expect(readOnlyCalendar(shared, ["s"], { calendarWriteAllowed: false })).toBe(false);
  });

  it("says what Tickpane does with the calendars", () => {
    expect(calendarsNote({ calendarWriteAllowed: false })).toBe("Tickpane only reads them. Their events show in Today, the Timeline and Upcoming.");
    expect(calendarsNote({ calendarWriteAllowed: true })).toMatch(/On the ones you own, Tickpane can add and change your events without guests\./);
  });
});

describe("the Google Tasks card", () => {
  it("points to the Google section until Tasks is allowed", () => {
    const card = (connected: boolean) => ({ kind: "googletasks" as const, connected, setup: null });
    expect(googleTasksCardNote(card(false), { tasksAllowed: false })).toBe("Sign in with Google in the Google section below.");
    expect(googleTasksCardNote(card(true), { tasksAllowed: false })).toBe("Sign in with Google in the Google section below.");
    expect(googleTasksCardNote(card(true), { tasksAllowed: true })).toBeNull();
    expect(googleTasksCardNote({ kind: "notion", connected: false, setup: null }, { tasksAllowed: false })).toBeNull();
  });

  it("does not say Connected while signed in for Google Calendar alone", () => {
    expect(googleTasksShowsConnected(status({ signedIn: true, tasksAllowed: false, calendarAllowed: true }))).toBe(false);
    expect(googleTasksShowsConnected(status({ signedIn: true, tasksAllowed: true }))).toBe(true);
    // Signed out by Google, the card says so in its own words.
    expect(googleTasksShowsConnected(status({ signedIn: false, tasksAllowed: false }))).toBe(true);
  });
});
