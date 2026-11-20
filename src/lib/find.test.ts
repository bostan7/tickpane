import { describe, expect, it } from "vitest";
import { markParts, placeCandidates, sameView, SEARCH_HINT, searchStatus, searchTitle } from "./find";

describe("markParts", () => {
  it("cuts the text at the marks", () => {
    expect(markParts("Write the report", [{ start: 0, end: 5 }, { start: 10, end: 16 }])).toEqual([
      { text: "Write", marked: true },
      { text: " the ", marked: false },
      { text: "report", marked: true },
    ]);
  });

  it("gives the whole text unmarked without marks, even an empty one", () => {
    expect(markParts("plain", [])).toEqual([{ text: "plain", marked: false }]);
    expect(markParts("", [])).toEqual([{ text: "", marked: false }]);
  });

  it("clips marks that overlap or run past the text, and leaves out empty ones", () => {
    expect(markParts("abcdef", [{ start: 1, end: 3 }, { start: 2, end: 4 }, { start: 5, end: 5 }, { start: 5, end: 99 }])).toEqual([
      { text: "a", marked: false },
      { text: "bc", marked: true },
      { text: "d", marked: true },
      { text: "e", marked: false },
      { text: "f", marked: true },
    ]);
  });

  it("keeps every character of the text, in order", () => {
    const text = "Școală și țară";
    const parts = markParts(text, [{ start: 0, end: 6 }, { start: 10, end: 14 }]);
    expect(parts.map((part) => part.text).join("")).toBe(text);
  });
});

describe("searchTitle", () => {
  const all = { descriptions: true, projects: true, labels: true };

  it("names what Todoist searches", () => {
    expect(searchTitle("todoist", all)).toBe("Searches names, descriptions, projects and labels");
  });

  it("uses Google Tasks' and Notion's words", () => {
    expect(searchTitle("googletasks", { descriptions: true, projects: true, labels: false })).toBe("Searches names, notes and lists");
    expect(searchTitle("notion", { descriptions: false, projects: true, labels: true })).toBe("Searches names, projects and tags");
    // Markdown notes: a task's project is the note it is in, its labels are #tags.
    expect(searchTitle("markdown", { descriptions: false, projects: true, labels: true })).toBe("Searches names, notes and tags");
  });

  it("says names alone when nothing else is searched", () => {
    expect(searchTitle("notion", { descriptions: false, projects: false, labels: false })).toBe("Searches names");
    expect(searchTitle("notion", { descriptions: false, projects: true, labels: false })).toBe("Searches names and projects");
  });
});

describe("searchStatus", () => {
  it("gives the hint while nothing is typed", () => {
    expect(searchStatus("", 0, 0)).toBe(SEARCH_HINT);
    expect(searchStatus("   ", 0, 0)).toBe(SEARCH_HINT);
  });

  it("counts the matches", () => {
    expect(searchStatus("report", 0, 0)).toBe("No tasks match");
    expect(searchStatus("report", 1, 1)).toBe("1 task");
    expect(searchStatus("report", 7, 7)).toBe("7 tasks");
  });

  it("says when only some are listed", () => {
    expect(searchStatus("a", 50, 132)).toBe("Showing 50 of 132. Type more to narrow it.");
  });
});

describe("placeCandidates", () => {
  const projects = [{ id: "p1" }, { id: "p2" }];

  it("looks in the view on screen, Today, Upcoming, the task's project, then every project", () => {
    expect(placeCandidates({ kind: "filter", query: "@phone" }, { project_id: "p2" }, projects, true)).toEqual([
      { kind: "filter", query: "@phone" },
      { kind: "today" },
      { kind: "upcoming" },
      { kind: "project", projectId: "p2" },
      { kind: "projects" },
    ]);
  });

  it("leaves out a project the source does not have, or that is not known", () => {
    expect(placeCandidates({ kind: "today" }, { project_id: "p2" }, projects, false)).toEqual([{ kind: "today" }, { kind: "upcoming" }, { kind: "projects" }]);
    expect(placeCandidates({ kind: "today" }, { project_id: "gone" }, projects, true)).toEqual([{ kind: "today" }, { kind: "upcoming" }, { kind: "projects" }]);
    expect(placeCandidates({ kind: "today" }, null, projects, true)).toEqual([{ kind: "today" }, { kind: "upcoming" }, { kind: "projects" }]);
  });

  it("does not look at the same view twice", () => {
    expect(placeCandidates({ kind: "project", projectId: "p1" }, { project_id: "p1" }, projects, true)).toEqual([
      { kind: "project", projectId: "p1" },
      { kind: "today" },
      { kind: "upcoming" },
      { kind: "projects" },
    ]);
    expect(placeCandidates({ kind: "upcoming" }, null, projects, true)).toEqual([{ kind: "upcoming" }, { kind: "today" }, { kind: "projects" }]);
  });

  it("on the Timeline, looks there and not again in Today, which lists the same tasks", () => {
    expect(placeCandidates({ kind: "day" }, { project_id: "p1" }, projects, true)).toEqual([
      { kind: "day" },
      { kind: "upcoming" },
      { kind: "project", projectId: "p1" },
      { kind: "projects" },
    ]);
    // From another view, Today is still the one looked in, not the Timeline.
    expect(placeCandidates({ kind: "projects" }, null, projects, true)).toEqual([{ kind: "projects" }, { kind: "today" }, { kind: "upcoming" }]);
  });
});

describe("sameView", () => {
  it("compares the kind and what the view is of", () => {
    expect(sameView({ kind: "today" }, { kind: "today" })).toBe(true);
    expect(sameView({ kind: "today" }, { kind: "upcoming" })).toBe(false);
    // The Timeline lists what Today lists, but it is another view to switch to.
    expect(sameView({ kind: "day" }, { kind: "day" })).toBe(true);
    expect(sameView({ kind: "day" }, { kind: "today" })).toBe(false);
    expect(sameView({ kind: "project", projectId: "a" }, { kind: "project", projectId: "a" })).toBe(true);
    expect(sameView({ kind: "project", projectId: "a" }, { kind: "project", projectId: "b" })).toBe(false);
    expect(sameView({ kind: "filter", query: "x", name: "X" }, { kind: "filter", query: "x" })).toBe(true);
    expect(sameView({ kind: "filter", query: "x" }, { kind: "filter", query: "y" })).toBe(false);
  });
});
