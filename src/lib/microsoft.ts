// What the Microsoft section of the settings and the widget's connect screen
// say and allow for a given Microsoft status. Pure functions, so the rules can
// be tested; the components only show what these return. Mirrors google.ts.

import type { MicrosoftSignIn, MicrosoftStatus, SourceInfo } from "./backend";

/** Which of the four screens of the Microsoft section applies. */
export type MicrosoftStage = "noClient" | "signedOut" | "waiting" | "signedIn";

/**
 * `waiting` is the page's own knowledge that a sign-in was started and its end
 * has not come yet (the command has returned, the event has not).
 */
export function microsoftStage(status: MicrosoftStatus, waiting: boolean): MicrosoftStage {
  if (waiting || status.signingIn) return "waiting";
  if (status.signedIn) return "signedIn";
  return status.clientSaved ? "signedOut" : "noClient";
}

/** What was allowed at sign-in, as a phrase; null when nothing was allowed. */
export function microsoftAllowedText(tasks: boolean, calendar: boolean): string | null {
  if (tasks && calendar) return "Microsoft To Do and Outlook Calendar (read only)";
  if (tasks) return "Microsoft To Do";
  if (calendar) return "Outlook Calendar (read only)";
  return null;
}

/** The line that says what a signed-in Microsoft allows. */
export function microsoftAllowedLine(allowed: Pick<MicrosoftStatus, "tasksAllowed" | "calendarAllowed">): string {
  const text = microsoftAllowedText(allowed.tasksAllowed, allowed.calendarAllowed);
  return text ? `Allowed: ${text}.` : "Nothing is allowed yet.";
}

/** "Signed in to Microsoft (personal account)", or the work or school wording; plain when the kind is unknown. */
export function signedInLine(account: MicrosoftStatus["account"]): string {
  if (account === "personal") return "Signed in to Microsoft (personal account).";
  if (account === "work") return "Signed in to Microsoft (work or school account).";
  return "Signed in to Microsoft.";
}

/** A sentence for when one of the two was left out at sign-in; null when both were allowed. */
export function microsoftAddLaterHint(allowed: Pick<MicrosoftStatus, "tasksAllowed" | "calendarAllowed">): string | null {
  if (allowed.tasksAllowed && allowed.calendarAllowed) return null;
  const missing = allowed.tasksAllowed ? "Outlook Calendar" : "Microsoft To Do";
  // Signed in, Settings offers no sign-in button: only "Sign out of Microsoft" (docs/sources.md says the same).
  return `To add ${missing}, sign out of Microsoft and sign in again with it ticked.`;
}

/** Whether the sign-in button can be pressed: at least one of the two ticks is needed. */
export const canSignInMicrosoft = (tasks: boolean, calendar: boolean) => tasks || calendar;

/** Whether the app registration can be saved: the Application (client) ID holds something. The backend checks its shape. */
export const canSaveMicrosoftClient = (clientId: string) => clientId.trim() !== "";

/** The question before signing out. */
export const MICROSOFT_SIGN_OUT_QUESTION = "Sign out of Microsoft?";
export const MICROSOFT_SIGN_OUT_TEXT =
  "This signs Microsoft To Do and Outlook Calendar out on this PC and removes their copies kept here. Nothing changes in your tasks or calendars. Microsoft has no way for an app to give up its own permission, so it stays until you remove it in your Microsoft account. Your app registration stays saved.";

/** What a finished sign-in says: a failure in the error style, a note in the warning style. */
export function microsoftSignInOutcome(result: MicrosoftSignIn): { tone: "error" | "note" | "ok"; text: string } | null {
  if (result.state === "cancelled") return null;
  if (result.state === "failed") return { tone: "error", text: result.message ?? "Microsoft did not sign you in. Try again." };
  return result.message ? { tone: "note", text: result.message } : { tone: "ok", text: microsoftAllowedLine(result) };
}

/** What the Microsoft To Do card says in place of a token field, or null when it is not that card. */
export function microsoftTodoCardNote(source: Pick<SourceInfo, "kind" | "connected" | "setup">, status: Pick<MicrosoftStatus, "tasksAllowed">): string | null {
  if (source.kind !== "microsofttodo") return null;
  if (!source.connected || !status.tasksAllowed) return "Sign in with Microsoft in the Microsoft section below.";
  return null;
}

/**
 * Whether the Microsoft To Do card may say "Connected.": not while the sign-in
 * stands without To Do allowed (for Outlook Calendar alone), where the card's
 * sentence says To Do was not allowed instead.
 */
export function microsoftTodoShowsConnected(status: Pick<MicrosoftStatus, "signedIn" | "tasksAllowed">): boolean {
  return !(status.signedIn && !status.tasksAllowed);
}

/**
 * Whether a sign-in's outcome only repeats the problem the section already
 * shows (Microsoft refusing the app registration, say): then it is shown once.
 */
export function outcomeRepeatsProblem(outcome: { text: string } | null, problem: string | null, problemShown: boolean): boolean {
  return outcome !== null && problemShown && problem !== null && outcome.text === problem;
}

/** The steps to register Tickpane's own app, for the section to number. */
export const MICROSOFT_SETUP_STEPS: readonly string[] = [
  "Open the Microsoft Entra admin center (entra.microsoft.com), then App registrations, then New registration.",
  "Name it Tickpane and choose “Accounts in any organizational directory and personal Microsoft accounts”.",
  "Under Redirect URI choose “Public client/native (mobile & desktop)” and enter http://localhost.",
  "Register, then copy the Application (client) ID and paste it here. No secret is needed.",
];
