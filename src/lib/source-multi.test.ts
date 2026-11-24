import { describe, expect, it } from "vitest";
import type { Capabilities, SourceInfo, SourceKind } from "./backend";
import {
  addPlaceholder,
  addProjectId,
  addTargetFor,
  addTitle,
  capabilitiesFor,
  capabilitiesOf,
  chosenAddProject,
  defaultKind,
  effectiveView,
  filtersHeading,
  isMulti,
  quickAddHint,
  searchFieldsFor,
  shownKinds,
  shownSources,
  sourceInfoFor,
  sourceNameFor,
  TODOIST_CAPABILITIES,
  unionCapabilities,
  viewOptions,
  viewOptionsFor,
  type SourcesState,
} from "./source";
import type { Project } from "./todoist";

const NOTION_CAPS: Capabilities = {
  projects: false,
  labels: false,
  priorities: false,
  timesOfDay: true,
  repeating: false,
  subtasks: false,
  descriptions: "onDemand",
  naturalLanguageAdd: false,
  completedToday: true,
  filters: false,
  editDescriptions: false,
  chooseProjectOnAdd: false,
  moveTasks: true,
};
const GOOGLE_CAPS: Capabilities = { ...NOTION_CAPS, projects: true, chooseProjectOnAdd: true, timesOfDay: false, editDescriptions: true, descriptions: "inline", completedToday: false };
const CAPS: Record<SourceKind, Capabilities> = {
  todoist: TODOIST_CAPABILITIES,
  notion: NOTION_CAPS,
  googletasks: GOOGLE_CAPS,
  markdown: { ...NOTION_CAPS, projects: true, labels: true, moveTasks: false, descriptions: "none" },
  microsofttodo: { ...GOOGLE_CAPS, completedToday: true },
};
const NAMES: Record<SourceKind, string> = { todoist: "Todoist", notion: "Notion", googletasks: "Google Tasks", markdown: "Markdown notes", microsofttodo: "Microsoft To Do" };
const ALL: SourceKind[] = ["todoist", "notion", "googletasks", "markdown", "microsofttodo"];

function state(shown: SourceKind[] | undefined, fallback: SourceKind, parseAddText?: boolean): SourcesState {
  const sources: SourceInfo[] = ALL.map((kind) => ({
    kind,
    name: NAMES[kind],
    capabilities: CAPS[kind],
    tokenEntry: kind,
    connected: true,
    active: (shown ?? [fallback]).includes(kind),
    isDefault: kind === fallback,
    setup: null,
  }));
  return { source: sources.find((each) => each.kind === fallback)!, sources, shown, parseAddText };
}

function project(id: string, fields: Partial<Project> = {}): Project {
  return { id, name: id, color: "blue", parent_id: null, child_order: 0, inbox_project: false, ...fields };
}

describe("which sources are shown", () => {
  it("is the default source alone when the state does not say, and nothing before there is a state", () => {
    expect(shownKinds(state(undefined, "notion"))).toEqual(["notion"]);
    expect(shownKinds(state([], "notion"))).toEqual(["notion"]);
    expect(shownKinds(null)).toEqual([]);
    expect(isMulti(state(["notion"], "notion"))).toBe(false);
    expect(isMulti(null)).toBe(false);
  });

  it("keeps the shown sources in the usual order, each once", () => {
    const ui = state(["markdown", "todoist", "markdown"], "markdown");
    expect(shownKinds(ui)).toEqual(["todoist", "markdown"]);
    expect(shownSources(ui).map((each) => each.name)).toEqual(["Todoist", "Markdown notes"]);
    expect(isMulti(ui)).toBe(true);
  });

  it("knows the default source: the one marked, else the one in `source`", () => {
    expect(defaultKind(state(["todoist", "notion"], "notion"))).toBe("notion");
    const older = state(["notion"], "notion");
    older.sources = older.sources.map(({ isDefault: _, ...rest }) => rest);
    expect(defaultKind(older)).toBe("notion");
    expect(defaultKind(null)).toBe("todoist");
  });
});

describe("each task by its own source", () => {
  const ui = state(["todoist", "notion", "googletasks"], "todoist");

  it("gives a source's capabilities and name, and the default's without a kind", () => {
    expect(capabilitiesFor(ui, "notion")).toBe(NOTION_CAPS);
    expect(capabilitiesFor(ui, "googletasks").chooseProjectOnAdd).toBe(true);
    expect(capabilitiesFor(ui, undefined)).toBe(TODOIST_CAPABILITIES);
    expect(sourceNameFor(ui, "googletasks")).toBe("Google Tasks");
    expect(sourceNameFor(ui, null)).toBe("Todoist");
    expect(sourceInfoFor(ui, "markdown")?.active).toBe(false);
  });

  it("falls back to Todoist's, or the usual name, before the backend has said", () => {
    expect(capabilitiesFor(null, "notion")).toBe(TODOIST_CAPABILITIES);
    expect(sourceNameFor(null, "microsofttodo")).toBe("Microsoft To Do");
    expect(sourceNameFor(null, null)).toBe("Todoist");
  });
});

describe("the view options of the shown sources", () => {
  it("are the one source's, unchanged, with one shown", () => {
    for (const kind of ALL) {
      const ui = state([kind], kind);
      expect(viewOptionsFor(ui)).toEqual(viewOptions(ui.source));
    }
    expect(viewOptionsFor(null)).toEqual(viewOptions(null));
  });

  it("give each source's rules, in the shown order, with several", () => {
    const options = viewOptionsFor(state(["notion", "todoist", "markdown"], "notion"));
    expect(options.multi).toBe(true);
    expect(Object.keys(options.sources!)).toEqual(["todoist", "notion", "markdown"]);
    expect(options.sources).toEqual({
      todoist: { projects: true, unfiled: false, name: "Todoist" },
      notion: { projects: false, unfiled: true, name: "Notion" },
      markdown: { projects: true, unfiled: true, name: "Markdown notes" },
    });
    expect(options).toMatchObject({ projects: true, unfiled: true, sourceName: "Todoist, Notion or Markdown notes" });
  });

  it("have no Projects view when no shown source has projects", () => {
    const notionOnly = state(["notion"], "notion");
    notionOnly.sources.find((each) => each.kind === "markdown")!.capabilities = NOTION_CAPS;
    notionOnly.shown = ["notion", "markdown"];
    expect(viewOptionsFor(notionOnly).projects).toBe(false);
  });
});

describe("what the shown sources can do between them", () => {
  it("is the one source's own with one shown", () => {
    expect(unionCapabilities(state(["notion"], "notion"))).toBe(NOTION_CAPS);
    expect(unionCapabilities(null)).toBe(TODOIST_CAPABILITIES);
    expect(searchFieldsFor(state(["notion"], "notion"))).toEqual({ descriptions: false, projects: false, labels: false });
  });

  it("has what any of them has, for the choices about the whole widget", () => {
    const caps = unionCapabilities(state(["notion", "googletasks"], "notion"));
    expect(caps).toMatchObject({ projects: true, filters: false, completedToday: true, descriptions: "inline", timesOfDay: true, labels: false });
    expect(effectiveView({ kind: "filter", query: "p1" }, caps)).toEqual({ kind: "today" });
    expect(effectiveView({ kind: "project", projectId: "list" }, caps)).toEqual({ kind: "project", projectId: "list" });
    expect(unionCapabilities(state(["notion", "markdown"], "notion")).descriptions).toBe("onDemand");
    expect(searchFieldsFor(state(["todoist", "notion"], "notion"))).toEqual({ descriptions: true, projects: true, labels: true });
  });

  it("calls the saved filters Todoist's in multi mode", () => {
    expect(filtersHeading(state(["todoist"], "todoist"))).toBe("Filters");
    expect(filtersHeading(state(["todoist", "notion"], "notion"))).toBe("Todoist filters");
  });
});

describe("the add box for the source a task goes to", () => {
  const projects = [project("inbox", { inbox_project: true, source: "todoist" }), project("list-1", { source: "googletasks" }), project("list-2", { source: "googletasks", inbox_project: true })];
  const ui = state(["todoist", "notion", "googletasks"], "todoist", true);

  it("is set for that source: its words, its parser, its projects", () => {
    const google = addTargetFor(ui, "googletasks", { kind: "today" }, projects);
    expect(google).toMatchObject({ kind: "googletasks", name: "Google Tasks", parses: true, viewedProject: null });
    expect(google.caps).toBe(GOOGLE_CAPS);
    expect(google.projects.map((each) => each.id)).toEqual(["list-1", "list-2"]);
    expect(google.title).toBe(addTitle(GOOGLE_CAPS, "Google Tasks", true));
    expect(google.placeholder).toBe(addPlaceholder(GOOGLE_CAPS, true));
    expect(google.hint).toBe(quickAddHint(GOOGLE_CAPS, "Google Tasks", true));
    // Its list chooser starts on its default list, not on another source's project.
    expect(chosenAddProject(google.caps, google.projects, null, google.viewedProject)).toBe("list-2");

    const todoist = addTargetFor(ui, "todoist", { kind: "today" }, projects);
    expect(todoist).toMatchObject({ parses: false, title: "Todoist reads dates, #project, @label and p1 to p4 from the text." });
    expect(todoist.projects.map((each) => each.id)).toEqual(["inbox"]);
  });

  it("starts on the viewed project only when it is the source's own", () => {
    const viewing = { kind: "project", projectId: "list-1" } as const;
    expect(addTargetFor(ui, "googletasks", viewing, projects).viewedProject).toBe("list-1");
    expect(addTargetFor(ui, "todoist", viewing, projects).viewedProject).toBeNull();
    const google = addTargetFor(ui, "googletasks", viewing, projects);
    expect(chosenAddProject(google.caps, google.projects, null, google.viewedProject)).toBe("list-1");
  });

  it("sends the viewed project with a task only when it is of the source the task goes to", () => {
    const markdown = CAPS.markdown;
    const viewing = { kind: "project", projectId: "md-notes.md" } as const;
    expect(addProjectId(viewing, markdown)).toBe("md-notes.md");
    expect(addProjectId(viewing, markdown, [{ id: "md-notes.md" }])).toBe("md-notes.md");
    expect(addProjectId(viewing, markdown, [{ id: "md-other.md" }])).toBeNull();
    expect(addProjectId(viewing, TODOIST_CAPABILITIES, [{ id: "md-notes.md" }])).toBeNull();
  });

  it("is what the add box was given before, with one source", () => {
    const one = state(["notion"], "notion", true);
    const caps = capabilitiesOf(one.source);
    expect(addTargetFor(one, null, { kind: "today" }, [])).toMatchObject({
      kind: "notion",
      name: "Notion",
      parses: true,
      title: addTitle(caps, "Notion", true),
      placeholder: addPlaceholder(caps, true),
      hint: quickAddHint(caps, "Notion", true),
      projects: [],
    });
    // The parser is on unless the user turned it off.
    expect(addTargetFor(state(["notion"], "notion"), null, { kind: "today" }, []).parses).toBe(true);
    expect(addTargetFor(state(["notion"], "notion", false), null, { kind: "today" }, []).parses).toBe(false);
  });
});
