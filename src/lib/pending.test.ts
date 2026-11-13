import { describe, expect, it } from "vitest";
import type { PendingItem, PendingMark } from "./backend";
import {
  discardQuestion,
  isPendingId,
  markFor,
  pendingLabel,
  pendingMarkTitle,
  pendingRows,
  pendingTries,
  pendingWhen,
  queuedAddMessage,
  rowActions,
  waitingForAccount,
} from "./pending";

const item = (over: Partial<PendingItem> = {}): PendingItem => ({
  id: "q1",
  kind: "edit",
  label: "Rename “Buy milk”",
  taskId: "t1",
  madeAt: 1000,
  attempts: 0,
  lastError: null,
  uncertain: false,
  ...over,
});
const time = (at: number) => `t${at}`;

describe("isPendingId", () => {
  it("knows temporary ids", () => {
    expect(isPendingId("pending:3f2a")).toBe(true);
    expect(isPendingId("8123")).toBe(false);
    expect(isPendingId("")).toBe(false);
    expect(isPendingId(null)).toBe(false);
    expect(isPendingId(undefined)).toBe(false);
    expect(isPendingId("a-pending:x")).toBe(false);
  });
});

describe("pendingLabel", () => {
  it("counts, and hides at 0", () => {
    expect(pendingLabel(2)).toBe("2 waiting to send");
    expect(pendingLabel(1)).toBe("1 waiting to send");
    expect(pendingLabel(0)).toBeNull();
    expect(pendingLabel(undefined)).toBeNull();
    expect(pendingLabel(null)).toBeNull();
  });
});

describe("messages", () => {
  it("names the source", () => {
    expect(queuedAddMessage("Todoist")).toBe("Saved. It is added when Todoist can be reached.");
    expect(pendingMarkTitle("Notion")).toBe("Waiting to be sent to Notion");
  });
});

describe("pendingWhen and pendingTries", () => {
  it("says since when and why", () => {
    expect(pendingWhen(item({ attempts: 1, lastError: "x" }), "Todoist", time)).toBe("Waiting since t1000 · could not reach Todoist");
  });
  it("says only since when before any attempt", () => {
    expect(pendingWhen(item(), "Todoist", time)).toBe("Waiting since t1000");
  });
  it("counts tries from the second", () => {
    expect(pendingTries(item({ attempts: 0 }))).toBeNull();
    expect(pendingTries(item({ attempts: 1 }))).toBeNull();
    expect(pendingTries(item({ attempts: 3 }))).toBe("Tried 3 times");
  });
  it("writes a real time by default", () => {
    expect(pendingWhen(item({ madeAt: Date.now(), attempts: 1 }), "Todoist")).toMatch(/^Waiting since .+ · could not reach Todoist$/);
  });
});

describe("discardQuestion", () => {
  it("asks only for an add that may have gone through", () => {
    expect(discardQuestion(item({ kind: "add", uncertain: true }), "Todoist")).toBe(
      "It may have reached Todoist already. Discard it here anyway?",
    );
    expect(discardQuestion(item({ kind: "add", uncertain: false }), "Todoist")).toBeNull();
    expect(discardQuestion(item({ kind: "edit", uncertain: true }), "Todoist")).toBeNull();
  });
});

describe("rowActions", () => {
  it("allows nothing on a task still waiting to be added", () => {
    expect(rowActions("pending:abc")).toEqual({ tick: false, edit: false });
    expect(rowActions("123")).toEqual({ tick: true, edit: true });
  });
});

describe("markFor", () => {
  const marks: PendingMark[] = [
    { id: "a", kind: "edit", queueId: "q1" },
    { id: "pending:b", kind: "add", queueId: "q2" },
  ];
  it("finds a task's mark", () => {
    expect(markFor(marks, "pending:b")?.kind).toBe("add");
    expect(markFor(marks, "zzz")).toBeNull();
    expect(markFor(undefined, "a")).toBeNull();
  });
});

describe("waitingForAccount", () => {
  it("says the waiting changes go to the account connected", () => {
    expect(waitingForAccount(1)).toBe("1 change made earlier is waiting, and will be sent to the account you connect here.");
    expect(waitingForAccount(3)).toMatch(/^3 changes made earlier are waiting/);
  });
});

describe("pendingRows", () => {
  it("shows a task name's Markdown as plain text, as the task rows do", () => {
    const label = "Reschedule “Reply to **Maria** about the [contract](https://example.com/c)”";
    const [row] = pendingRows([item({ label })], "Todoist", time);
    expect(row.label).toBe("Reschedule “Reply to Maria about the contract”");
  });

  it("lists oldest first with the words", () => {
    const rows = pendingRows(
      [
        item({ id: "b", madeAt: 2000, attempts: 3, lastError: "Todoist could not be reached.", kind: "add", uncertain: true }),
        item({ id: "a", madeAt: 1000 }),
      ],
      "Todoist",
      time,
    );
    expect(rows.map((row) => row.id)).toEqual(["a", "b"]);
    expect(rows[1]).toMatchObject({
      when: "Waiting since t2000 · could not reach Todoist",
      tries: "Tried 3 times",
      detail: "Todoist could not be reached.",
      question: "It may have reached Todoist already. Discard it here anyway?",
    });
    expect(rows[0].question).toBeNull();
  });
});
