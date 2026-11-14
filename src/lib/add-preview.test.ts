import { describe, expect, it } from "vitest";
import { addExtra, dayChipText, idleLines, labelChipText, NAME_NEEDED, planAdd, QUOTES_HINT, timeChipText, type AddInput } from "./add-preview";
import type { Project } from "./todoist";

// Friday 13 November 2026, 10:00 on the PC's clock.
const TODAY = "2026-11-13";
const NOW = new Date(2026, 10, 13, 10, 0);

const project = (id: string, name: string, color = "berry_red"): Project => ({ id, name, color, parent_id: null, child_order: 0, inbox_project: false });
const PROJECTS = [project("p-work", "Work", "blue"), project("p-home", "Home", "green")];

const NOTION = { timesOfDay: true, priorities: true, labels: true, projects: true };
const GOOGLE = { timesOfDay: false, priorities: false, labels: false, projects: true };

function input(text: string, over: Partial<AddInput> = {}): AddInput {
  return {
    text,
    now: NOW,
    today: TODAY,
    weekStart: 1,
    caps: NOTION,
    sourceKind: "notion",
    sourceName: "Notion",
    projects: PROJECTS,
    labels: ["Urgent"],
    pickedDay: null,
    pickedTime: "",
    listId: null,
    ...over,
  };
}

describe("planAdd", () => {
  it("has nothing to say about a plain name", () => {
    const plan = planAdd(input("Buy milk"));
    expect(plan.title).toBe("Buy milk");
    expect(plan.idle).toBe(true);
    expect(plan.chips).toEqual([]);
    expect(plan.summary).toBeNull();
    expect(plan.problem).toBeNull();
    expect(plan.due).toBeNull();
  });

  it("is idle for no text at all, with no problem", () => {
    const plan = planAdd(input("   "));
    expect(plan.idle).toBe(true);
    expect(plan.problem).toBeNull();
  });

  it("shows day, time, priority, project and label chips and what the name will be", () => {
    const plan = planAdd(input("Dentist tomorrow 9am p1 #work @urgent"));
    expect(plan.title).toBe("Dentist");
    expect(plan.chips.map((chip) => chip.kind)).toEqual(["day", "time", "priority", "project", "label"]);
    expect(plan.chips[0].text).toContain("Tomorrow");
    expect(plan.chips[2]).toMatchObject({ text: "P1", level: 1 });
    expect(plan.chips[3].project?.id).toBe("p-work");
    expect(plan.chips[4].text).toBe("@Urgent");
    expect(plan.summary).toBe("Adds “Dentist”");
    expect(plan.idle).toBe(false);
    expect(plan.due).toEqual({ date: "2026-11-14T09:00:00" });
    expect(plan.projectId).toBe("p-work");
    expect(plan.priority).toBe(4);
    expect(plan.labels).toEqual(["Urgent"]);
  });

  it("says nothing about the name when nothing was taken out", () => {
    expect(planAdd(input("Call  Ann")).summary).toBeNull();
  });

  it("keeps the list chosen when the text names no project", () => {
    expect(planAdd(input("Buy milk", { listId: "p-home" })).projectId).toBe("p-home");
    expect(planAdd(input("Buy milk #work", { listId: "p-home" })).projectId).toBe("p-work");
    expect(planAdd(input("Buy milk")).projectId).toBeNull();
  });

  it("cannot add a name that is only a day", () => {
    const plan = planAdd(input("tomorrow"));
    expect(plan.title).toBe("");
    expect(plan.problem).toBe(NAME_NEEDED);
    expect(plan.summary).toBeNull();
  });

  it("cannot add quotes alone", () => {
    expect(planAdd(input('""')).problem).toBe(NAME_NEEDED);
  });

  it("keeps quoted words as typed", () => {
    const plan = planAdd(input('Read "Friday Night Lights"'));
    expect(plan.title).toBe("Read Friday Night Lights");
    expect(plan.due).toBeNull();
  });

  it("carries the parser's hints", () => {
    const plan = planAdd(input("Call Ann 15:00 p1", { caps: GOOGLE, sourceKind: "googletasks", sourceName: "Google Tasks" }));
    expect(plan.hints.length).toBeGreaterThan(0);
    expect(plan.priority).toBeNull();
    expect(plan.idle).toBe(false);
  });

  it("labels Markdown tags with #", () => {
    const plan = planAdd(input("Write @ideas", { caps: { ...NOTION, timesOfDay: false }, sourceKind: "markdown", sourceName: "Markdown notes" }));
    expect(plan.labels).toEqual(["ideas"]);
    expect(plan.chips[0].text).toBe("#ideas");
    expect(labelChipText("x", "markdown")).toBe("#x");
    expect(labelChipText("x", "notion")).toBe("@x");
  });
});

describe("a day or a time chosen with the buttons", () => {
  it("wins, and the words in the text stay in the name", () => {
    const plan = planAdd(input("Dentist tomorrow p1", { pickedDay: "2026-11-20" }));
    expect(plan.title).toBe("Dentist tomorrow");
    expect(plan.datesPicked).toBe(true);
    expect(plan.due).toEqual({ date: "2026-11-20" });
    expect(plan.chips[0].kind).toBe("day");
    expect(plan.chips[0].title).toMatch(/buttons/);
    expect(plan.hints[0]).toContain("tomorrow");
    expect(plan.priority).toBe(4);
  });

  it("does not hint when the text has no date words", () => {
    const plan = planAdd(input("Dentist", { pickedDay: "2026-11-20" }));
    expect(plan.hints).toEqual([]);
    expect(plan.due).toEqual({ date: "2026-11-20" });
  });

  it("takes a picked time, alone meaning today", () => {
    const plan = planAdd(input("Call Ann at 5pm", { pickedTime: "14:30" }));
    expect(plan.title).toBe("Call Ann at 5pm");
    expect(plan.due).toEqual({ date: "2026-11-13T14:30:00" });
    expect(plan.chips.map((chip) => chip.kind)).toEqual(["day", "time"]);
  });

  it("reports a time that cannot be read, and sends nothing", () => {
    const plan = planAdd(input("Call Ann", { pickedTime: "soon" }));
    expect(plan.problem).toMatch(/time/);
    expect(plan.due).toBeNull();
  });

  it("ignores the time where the source has none", () => {
    const plan = planAdd(input("Call Ann", { caps: GOOGLE, pickedDay: "2026-11-20", pickedTime: "14:30" }));
    expect(plan.due).toEqual({ date: "2026-11-20" });
    expect(plan.chips.map((chip) => chip.kind)).toEqual(["day"]);
  });

  it("still reports an empty name", () => {
    expect(planAdd(input("p1", { pickedDay: "2026-11-20" })).problem).toBe(NAME_NEEDED);
  });
});

describe("addExtra", () => {
  it("is undefined when the text gave neither", () => {
    expect(addExtra({ priority: null, labels: [] })).toBeUndefined();
  });
  it("holds only what was given", () => {
    expect(addExtra({ priority: 3, labels: [] })).toEqual({ priority: 3 });
    expect(addExtra({ priority: null, labels: ["a"] })).toEqual({ labels: ["a"] });
    expect(addExtra({ priority: 1, labels: ["a", "b"] })).toEqual({ priority: 1, labels: ["a", "b"] });
  });
});

describe("chip and note texts", () => {
  it("words the day with its weekday and date", () => {
    expect(dayChipText(TODAY, TODAY)).toContain("Today");
    expect(dayChipText("2026-11-14", TODAY)).toContain("Tomorrow");
    expect(dayChipText("2026-11-30", TODAY)).not.toContain("2026");
    expect(dayChipText("2027-01-04", TODAY)).toContain("2027");
  });
  it("words a time", () => {
    expect(timeChipText("15:30")).toMatch(/3:30|15:30/);
    expect(timeChipText("nonsense")).toBe("nonsense");
  });
  it("puts the quotes line after the usual hint", () => {
    expect(idleLines("Enter adds it · Esc closes")).toEqual(["Enter adds it · Esc closes", QUOTES_HINT]);
    expect(idleLines("")).toEqual([QUOTES_HINT]);
  });
});
