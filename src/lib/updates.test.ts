import { describe, expect, it } from "vitest";
import {
  canCheckNow,
  checkedWhen,
  checkLabel,
  errorLine,
  installLabel,
  isBusy,
  NO_KEY_FALLBACK,
  percent,
  plainNotes,
  releasedLine,
  showInstall,
  statusLine,
  type UpdateState,
} from "./updates";

const base: UpdateState = {
  currentVersion: "1.0.0",
  canCheck: true,
  cannotCheckReason: null,
  automatic: true,
  phase: "idle",
  lastChecked: null,
  lastError: null,
  update: null,
  progress: null,
  mock: false,
};
const make = (patch: Partial<UpdateState>): UpdateState => ({ ...base, ...patch });

const NOW = new Date(2026, 10, 25, 15, 0).getTime();
const at = (day: number, hour: number, minute: number) => new Date(2026, 10, day, hour, minute).getTime();

describe("checkedWhen", () => {
  it("says today, yesterday and a date", () => {
    expect(checkedWhen(at(25, 14, 5), NOW)).toMatch(/^today at /);
    expect(checkedWhen(at(24, 9, 30), NOW)).toMatch(/^yesterday at /);
    expect(checkedWhen(at(10, 9, 30), NOW)).toMatch(/^on .+ at /);
  });
});

describe("percent", () => {
  it("is null without progress or a total", () => {
    expect(percent(null)).toBeNull();
    expect(percent({ received: 5, total: null })).toBeNull();
    expect(percent({ received: 5, total: 0 })).toBeNull();
  });
  it("rounds down and stays within 0 to 100", () => {
    expect(percent({ received: 42, total: 100 })).toBe(42);
    expect(percent({ received: 1, total: 3 })).toBe(33);
    expect(percent({ received: 300, total: 100 })).toBe(100);
    expect(percent({ received: -5, total: 100 })).toBe(0);
  });
});

describe("statusLine", () => {
  it("gives the reason when checking is not possible, whatever else is true", () => {
    expect(statusLine(make({ canCheck: false, cannotCheckReason: "No key.", phase: "checking" }))).toBe("No key.");
    expect(statusLine(make({ canCheck: false }))).toBe(NO_KEY_FALLBACK);
  });
  it("says a check is under way", () => {
    expect(statusLine(make({ phase: "checking" }))).toBe("Checking…");
  });
  it("says the download, with a percent only when the total is known", () => {
    expect(statusLine(make({ phase: "downloading", progress: { received: 42, total: 100 } }))).toBe("Downloading the update… 42%");
    expect(statusLine(make({ phase: "downloading", progress: { received: 42, total: null } }))).toBe("Downloading the update…");
    expect(statusLine(make({ phase: "downloading" }))).toBe("Downloading the update…");
  });
  it("says the installation", () => {
    expect(statusLine(make({ phase: "installing" }))).toBe("Installing… Tickpane restarts by itself.");
  });
  it("says an update is ready", () => {
    expect(statusLine(make({ update: { version: "1.0.1", notes: null, date: null }, lastChecked: NOW }))).toBe("Tickpane 1.0.1 is ready to install.");
  });
  it("says never checked", () => {
    expect(statusLine(make({}))).toBe("Not checked yet.");
  });
  it("says up to date with the time", () => {
    const line = statusLine(make({ lastChecked: at(25, 14, 5) }), NOW);
    expect(line).toMatch(/^Tickpane 1\.0\.0 is up to date\. Checked today at .+\.$/);
  });
  it("does not say up to date when the last check failed", () => {
    const line = statusLine(make({ lastChecked: at(25, 14, 5), lastError: "GitHub did not give the update information just now. Try again later." }), NOW);
    expect(line).toMatch(/^Tickpane 1\.0\.0\. Last successful check today at .+\.$/);
  });
});

describe("errorLine", () => {
  it("shows the error only when idle", () => {
    expect(errorLine(make({ lastError: "Could not reach GitHub." }))).toBe("Could not reach GitHub.");
    expect(errorLine(make({ lastError: "x", phase: "checking" }))).toBeNull();
    expect(errorLine(make({}))).toBeNull();
  });
});

describe("buttons", () => {
  it("allows Check now only when idle and able", () => {
    expect(canCheckNow(make({}))).toBe(true);
    for (const phase of ["checking", "downloading", "installing"] as const) {
      expect(canCheckNow(make({ phase }))).toBe(false);
      expect(isBusy(make({ phase }))).toBe(true);
    }
    expect(canCheckNow(make({ canCheck: false }))).toBe(false);
    expect(isBusy(make({}))).toBe(false);
  });
  it("shows Install only for a found update when idle", () => {
    const update = { version: "1.0.1", notes: null, date: null };
    expect(showInstall(make({ update }))).toBe(true);
    expect(showInstall(make({}))).toBe(false);
    expect(showInstall(make({ update, phase: "downloading" }))).toBe(false);
    expect(showInstall(make({ update, canCheck: false }))).toBe(false);
  });
  it("words the buttons", () => {
    expect(checkLabel(make({}))).toBe("Check now");
    expect(checkLabel(make({ phase: "checking" }))).toBe("Checking…");
    expect(installLabel(make({}))).toBe("Install and restart");
    expect(installLabel(make({ phase: "downloading" }))).toBe("Installing…");
  });
});

describe("plainNotes", () => {
  it("is null when empty", () => {
    expect(plainNotes(null)).toBeNull();
    expect(plainNotes("  \n ")).toBeNull();
  });
  it("tidies line endings and blank runs", () => {
    expect(plainNotes("a  \r\n\r\n\r\n\r\nb\r\n")).toBe("a\n\nb");
  });
  it("cuts long text and keeps short text whole", () => {
    expect(plainNotes("short")).toBe("short");
    expect(plainNotes("x".repeat(50), 10)).toBe(`${"x".repeat(10)}…`);
  });
  it("does not split a surrogate pair", () => {
    expect(plainNotes("ab" + "\u{1F600}".repeat(5), 3)).toBe("ab…");
  });
  it("leaves markup as text", () => {
    expect(plainNotes("<b>hi</b>")).toBe("<b>hi</b>");
  });
});

describe("releasedLine", () => {
  it("is null for missing or bad dates", () => {
    expect(releasedLine(null)).toBeNull();
    expect(releasedLine("not a date")).toBeNull();
  });
  it("words a date", () => {
    expect(releasedLine("2026-11-12T10:00:00Z")).toMatch(/^Released .*2026/);
  });
});
