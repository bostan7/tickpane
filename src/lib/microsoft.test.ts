import { describe, expect, it } from "vitest";
import type { MicrosoftSignIn, MicrosoftStatus } from "./backend";
import {
  canSaveMicrosoftClient,
  canSignInMicrosoft,
  MICROSOFT_SETUP_STEPS,
  microsoftAddLaterHint,
  microsoftAllowedLine,
  microsoftAllowedText,
  microsoftSignInOutcome,
  microsoftStage,
  microsoftTodoCardNote,
  microsoftTodoShowsConnected,
  outcomeRepeatsProblem,
  signedInLine,
} from "./microsoft";

const status = (fields: Partial<MicrosoftStatus> = {}): MicrosoftStatus => ({
  clientSaved: false,
  clientIdHint: null,
  tenant: "common",
  signedIn: false,
  tasksAllowed: false,
  calendarAllowed: false,
  account: null,
  signingIn: false,
  problem: null,
  clientEntry: "Tickpane: Microsoft app registration",
  tokenEntry: "Tickpane: Microsoft refresh token",
  calendars: [],
  ...fields,
});

describe("which Microsoft screen shows", () => {
  it("asks for the app registration first", () => expect(microsoftStage(status(), false)).toBe("noClient"));
  it("offers signing in once it is saved", () => expect(microsoftStage(status({ clientSaved: true }), false)).toBe("signedOut"));
  it("shows signed in", () => expect(microsoftStage(status({ clientSaved: true, signedIn: true }), false)).toBe("signedIn"));
  it("waiting comes first, from the page or the backend", () => {
    expect(microsoftStage(status({ clientSaved: true, signedIn: true }), true)).toBe("waiting");
    expect(microsoftStage(status({ signingIn: true }), false)).toBe("waiting");
  });
});

describe("what is allowed", () => {
  it("words each case", () => {
    expect(microsoftAllowedText(true, true)).toBe("Microsoft To Do and Outlook Calendar (read only)");
    expect(microsoftAllowedText(true, false)).toBe("Microsoft To Do");
    expect(microsoftAllowedText(false, true)).toBe("Outlook Calendar (read only)");
    expect(microsoftAllowedText(false, false)).toBeNull();
    expect(microsoftAllowedLine({ tasksAllowed: false, calendarAllowed: false })).toBe("Nothing is allowed yet.");
    expect(microsoftAllowedLine({ tasksAllowed: true, calendarAllowed: false })).toBe("Allowed: Microsoft To Do.");
  });

  it("says the kind of account", () => {
    expect(signedInLine("personal")).toBe("Signed in to Microsoft (personal account).");
    expect(signedInLine("work")).toBe("Signed in to Microsoft (work or school account).");
    expect(signedInLine(null)).toBe("Signed in to Microsoft.");
  });

  it("hints at what was left out", () => {
    expect(microsoftAddLaterHint({ tasksAllowed: true, calendarAllowed: true })).toBeNull();
    expect(microsoftAddLaterHint({ tasksAllowed: true, calendarAllowed: false })).toContain("Outlook Calendar");
    expect(microsoftAddLaterHint({ tasksAllowed: false, calendarAllowed: true })).toContain("Microsoft To Do");
    // Signed in, Settings shows only "Sign out of Microsoft", so the hint has to say to sign out first.
    expect(microsoftAddLaterHint({ tasksAllowed: true, calendarAllowed: false })).toBe("To add Outlook Calendar, sign out of Microsoft and sign in again with it ticked.");
  });
});

describe("what can be pressed", () => {
  it("needs a tick to sign in", () => {
    expect(canSignInMicrosoft(false, false)).toBe(false);
    expect(canSignInMicrosoft(false, true)).toBe(true);
  });
  it("needs an ID to save", () => {
    expect(canSaveMicrosoftClient("  ")).toBe(false);
    expect(canSaveMicrosoftClient(" 1111 ")).toBe(true);
  });
  it("lists the setup steps", () => {
    expect(MICROSOFT_SETUP_STEPS.length).toBe(4);
    expect(MICROSOFT_SETUP_STEPS[2]).toContain("http://localhost");
  });
});

describe("how a sign-in ended", () => {
  const result = (fields: Partial<MicrosoftSignIn>): MicrosoftSignIn => ({ state: "done", message: null, tasksAllowed: true, calendarAllowed: false, ...fields });
  it("says nothing of a cancel", () => expect(microsoftSignInOutcome(result({ state: "cancelled" }))).toBeNull());
  it("shows a failure as an error", () => {
    expect(microsoftSignInOutcome(result({ state: "failed", message: "No." }))).toEqual({ tone: "error", text: "No." });
    expect(microsoftSignInOutcome(result({ state: "failed" }))?.text).toBe("Microsoft did not sign you in. Try again.");
  });
  it("shows a note, or what is allowed", () => {
    expect(microsoftSignInOutcome(result({ message: "Note." }))).toEqual({ tone: "note", text: "Note." });
    expect(microsoftSignInOutcome(result({}))).toEqual({ tone: "ok", text: "Allowed: Microsoft To Do." });
  });
});

describe("the Microsoft To Do card", () => {
  const source = (fields: object) => ({ kind: "microsofttodo" as const, connected: true, setup: null, ...fields });
  it("is only for its own card", () => expect(microsoftTodoCardNote({ kind: "todoist", connected: false, setup: null }, { tasksAllowed: false })).toBeNull());
  it("points to the section until connected and allowed", () => {
    expect(microsoftTodoCardNote(source({ connected: false }), { tasksAllowed: true })).toContain("Microsoft section");
    expect(microsoftTodoCardNote(source({}), { tasksAllowed: false })).toContain("Microsoft section");
    expect(microsoftTodoCardNote(source({}), { tasksAllowed: true })).toBeNull();
  });
  it("does not say Connected while signed in for Outlook Calendar alone", () => {
    expect(microsoftTodoShowsConnected(status({ signedIn: true, tasksAllowed: false, calendarAllowed: true }))).toBe(false);
    expect(microsoftTodoShowsConnected(status({ signedIn: true, tasksAllowed: true }))).toBe(true);
    // Signed out by Microsoft, the card says so in its own words.
    expect(microsoftTodoShowsConnected(status({ signedIn: false, tasksAllowed: false }))).toBe(true);
  });
});

describe("the Microsoft section", () => {
  const refused = "Microsoft did not accept the app registration. Check the Application (client) ID and the directory in Settings → Microsoft.";
  it("says a sign-in's outcome once when it is the problem on show", () => {
    expect(outcomeRepeatsProblem({ text: refused }, refused, true)).toBe(true);
  });
  it("shows an outcome that says something else, or when the problem is not on show", () => {
    expect(outcomeRepeatsProblem({ text: "Microsoft did not accept the answer from the browser. Try again." }, refused, true)).toBe(false);
    expect(outcomeRepeatsProblem({ text: refused }, refused, false)).toBe(false);
    expect(outcomeRepeatsProblem({ text: refused }, null, true)).toBe(false);
    expect(outcomeRepeatsProblem(null, refused, true)).toBe(false);
  });
});
