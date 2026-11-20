import { describe, expect, it } from "vitest";
import type { CalendarInfo, GoogleSignIn, GoogleStatus } from "./backend";
import {
  addLaterHint,
  allowedLine,
  allowedText,
  canSaveClient,
  canSignIn,
  googleStage,
  googleTasksCardNote,
  googleTasksShowsConnected,
  signInOutcome,
  sortedCalendars,
  toggledCalendars,
} from "./google";

const status = (fields: Partial<GoogleStatus> = {}): GoogleStatus => ({
  clientSaved: false,
  clientIdHint: null,
  signedIn: false,
  tasksAllowed: false,
  calendarAllowed: false,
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

  it("says how to add what was left out, and nothing when both are in", () => {
    expect(addLaterHint({ tasksAllowed: true, calendarAllowed: true })).toBeNull();
    expect(addLaterHint({ tasksAllowed: true, calendarAllowed: false })).toMatch(/add Google Calendar.*sign out and sign in again/);
    expect(addLaterHint({ tasksAllowed: false, calendarAllowed: true })).toMatch(/add Google Tasks/);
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
  const result = (fields: Partial<GoogleSignIn>): GoogleSignIn => ({ state: "done", message: null, tasksAllowed: true, calendarAllowed: false, ...fields });

  it("says nothing for a cancel, and the message for a failure", () => {
    expect(signInOutcome(result({ state: "cancelled" }))).toBeNull();
    expect(signInOutcome(result({ state: "failed", message: "You did not allow Tickpane in the browser." }))).toEqual({ tone: "error", text: "You did not allow Tickpane in the browser." });
    expect(signInOutcome(result({ state: "failed" }))?.tone).toBe("error");
  });

  it("says what is allowed, or the note that came with it", () => {
    expect(signInOutcome(result({}))).toEqual({ tone: "ok", text: "Allowed: Google Tasks." });
    expect(signInOutcome(result({ message: "The Google Tasks API is not turned on." }))).toEqual({ tone: "note", text: "The Google Tasks API is not turned on." });
  });
});

describe("the calendar list", () => {
  const calendar = (id: string, name: string, primary = false): CalendarInfo => ({ id, name, color: null, primary, chosen: false });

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
