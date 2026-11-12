import { describe, expect, it } from "vitest";
import type { NotionMapping, NotionProperty, NotionSchema } from "./backend";
import {
  buildMapping,
  choicesFor,
  formOf,
  guessLevel,
  guessLevels,
  mappingProblems,
  optionsByGroup,
  statusDefaults,
  withDoneOption,
  withDoneProperty,
  withPriorityProperty,
} from "./notion-mapping";

const option = (id: string, name: string) => ({ id, name, color: "default" });
const property = (id: string, name: string, type: string, extra: Partial<NotionProperty> = {}): NotionProperty => ({ id, name, type, options: [], groups: [], ...extra });

const STATUS = property("st", "Status", "status", {
  options: [option("o1", "Not started"), option("o2", "Doing"), option("o3", "Done"), option("o4", "Archived")],
  groups: [
    { id: "g1", name: "To-do", optionIds: ["o1"] },
    { id: "g2", name: "In progress", optionIds: ["o2"] },
    { id: "g3", name: "Complete", optionIds: ["o3", "o4"] },
  ],
});
const PRIORITY = property("pr", "Priority", "select", { options: [option("u", "Urgent"), option("h", "High"), option("m", "Medium"), option("l", "Low"), option("x", "Someday")] });

const MAPPING: NotionMapping = {
  dataSourceId: "ds",
  databaseId: "db",
  databaseName: "Tasks",
  title: { id: "title", name: "Name" },
  date: { id: "dt", name: "Due" },
  done: { kind: "checkbox", property: { id: "cb", name: "Done" } },
  priority: null,
  project: null,
  tags: null,
};

function schema(extra: NotionProperty[] = []): NotionSchema {
  return {
    dataSourceId: "ds",
    databaseId: "db",
    name: "Tasks",
    properties: [
      property("title", "Name", "title"),
      property("dt", "Due", "date"),
      property("dt2", "Review", "date"),
      property("cb", "Done", "checkbox"),
      PRIORITY,
      property("proj", "Project", "select", { options: [option("a", "Home"), option("b", "Work")] }),
      property("rel", "Area", "relation"),
      property("tg", "Tags", "multi_select", { options: [option("t1", "phone")] }),
      property("notes", "Notes", "rich_text"),
      ...extra,
    ],
    suggested: MAPPING,
    problems: [],
  };
}

describe("choosing properties", () => {
  it("offers each field the property types it accepts", () => {
    const all = schema([STATUS]);
    expect(choicesFor(all, "date").map((each) => each.id)).toEqual(["dt", "dt2"]);
    expect(choicesFor(all, "done").map((each) => each.id)).toEqual(["cb", "st"]);
    expect(choicesFor(all, "priority").map((each) => each.id)).toEqual(["pr", "proj"]);
    expect(choicesFor(all, "project").map((each) => each.id)).toEqual(["pr", "proj", "rel"]);
    expect(choicesFor(all, "tags").map((each) => each.id)).toEqual(["tg"]);
  });

  it("groups a status's options under its groups", () => {
    const groups = optionsByGroup(STATUS);
    expect(groups.map((group) => [group.name, group.options.map((each) => each.id)])).toEqual([
      ["To-do", ["o1"]],
      ["In progress", ["o2"]],
      ["Complete", ["o3", "o4"]],
    ]);
    const loose = property("s", "S", "status", { options: [option("a", "A")], groups: [] });
    expect(optionsByGroup(loose)).toEqual([{ id: "other", name: "Other", options: [option("a", "A")] }]);
    expect(optionsByGroup(undefined)).toEqual([]);
  });

  it("starts a status with the Complete group as done and the To-do group to restore to", () => {
    expect(statusDefaults(STATUS)).toEqual({ doneOptionIds: ["o3", "o4"], setDoneOptionId: "o3", setOpenOptionId: "o1" });
  });

  it("starts a status with unnamed groups from the last and the first", () => {
    const odd = property("s", "S", "status", {
      options: [option("a", "A"), option("b", "B")],
      groups: [
        { id: "g1", name: "Before", optionIds: ["a"] },
        { id: "g2", name: "After", optionIds: ["b"] },
      ],
    });
    expect(statusDefaults(odd)).toEqual({ doneOptionIds: ["b"], setDoneOptionId: "b", setOpenOptionId: "a" });
  });

  it("guesses levels from names, ignoring case and accents, never giving a level twice", () => {
    expect(guessLevel("URGENT")).toBe(1);
    expect(guessLevel("Alta")).toBe(0);
    expect(guessLevel("  Médium ")).toBe(3);
    expect(guessLevel("Lowest")).toBe(4);
    expect(guessLevels(PRIORITY)).toEqual({ u: 1, h: 2, m: 3, l: 4 });
    const twice = property("p", "P", "select", { options: [option("a", "High"), option("b", "P2")] });
    expect(guessLevels(twice)).toEqual({ a: 2 });
  });
});

describe("the form", () => {
  it("is made from a mapping and builds the same mapping back", () => {
    const mapping: NotionMapping = {
      ...MAPPING,
      done: { kind: "status", property: { id: "st", name: "Status" }, doneOptionIds: ["o3", "o4"], setDoneOptionId: "o3", setOpenOptionId: "o1" },
      priority: { property: { id: "pr", name: "Priority" }, levels: [{ optionId: "u", level: 1 }, { optionId: "l", level: 4 }] },
      project: { kind: "relation", property: { id: "rel", name: "Area" } },
      tags: { property: { id: "tg", name: "Tags" } },
    };
    const all = schema([STATUS]);
    const result = buildMapping(formOf(mapping), all);
    expect(result.problems).toEqual([]);
    expect(result.mapping).toEqual(mapping);
  });

  it("builds a minimal mapping: a date and a checkbox", () => {
    const result = buildMapping(formOf(MAPPING), schema());
    expect(result.mapping).toEqual(MAPPING);
  });

  it("takes the names from the schema as it is now", () => {
    const renamed = schema();
    renamed.properties.find((each) => each.id === "dt")!.name = "Deadline";
    expect(buildMapping(formOf(MAPPING), renamed).mapping?.date).toEqual({ id: "dt", name: "Deadline" });
  });

  it("takes the kind of project from the property's type", () => {
    const form = { ...formOf(MAPPING), projectId: "proj" };
    expect(buildMapping(form, schema()).mapping?.project).toEqual({ kind: "select", property: { id: "proj", name: "Project" } });
    expect(buildMapping({ ...form, projectId: "rel" }, schema()).mapping?.project?.kind).toBe("relation");
  });

  it("leaves options with no level out of the priority", () => {
    const form = { ...withPriorityProperty(formOf(MAPPING), schema(), "pr") };
    const levels = buildMapping(form, schema()).mapping?.priority?.levels;
    expect(levels).toEqual([
      { optionId: "u", level: 1 },
      { optionId: "h", level: 2 },
      { optionId: "m", level: 3 },
      { optionId: "l", level: 4 },
    ]);
  });
});

describe("what is wrong with a form", () => {
  const base = formOf(MAPPING);

  it("finds nothing wrong with a date and a checkbox", () => {
    expect(mappingProblems(base, schema())).toEqual([]);
  });

  it("needs a date and a done property", () => {
    expect(mappingProblems({ ...base, dateId: "", doneId: "" }, schema())).toEqual(["Choose the Date property.", "Choose the Done property."]);
  });

  it("refuses a property of a type the field does not take", () => {
    expect(mappingProblems({ ...base, dateId: "notes" }, schema())).toEqual(["“Notes” cannot be used for Date: it is a rich text property."]);
    expect(mappingProblems({ ...base, tagsId: "proj" }, schema())).toEqual(["“Project” cannot be used for Tags: it is a select property."]);
    expect(mappingProblems({ ...base, projectId: "tg" }, schema())[0]).toContain("cannot be used for Project");
  });

  it("refuses a property that is not in the database", () => {
    expect(mappingProblems({ ...base, dateId: "gone" }, schema())).toEqual(["The Date property is not in this database. Choose another."]);
  });

  it("refuses one property for two fields", () => {
    const form = { ...base, projectId: "proj", priorityId: "proj", levels: { a: 1 as const } };
    expect(mappingProblems(form, schema())).toEqual(["“Project” is used for both Priority and Project."]);
  });

  it("needs a database and a title property", () => {
    expect(mappingProblems({ ...base, dataSourceId: "" }, schema())).toEqual(["Choose a database."]);
    expect(mappingProblems({ ...base, titleId: "" }, schema())).toEqual(["This database has no title property."]);
  });

  describe("for a status", () => {
    const all = schema([STATUS]);
    const form = withDoneProperty(base, all, "st");

    it("accepts the starting choices", () => {
      expect(form.doneOptionIds).toEqual(["o3", "o4"]);
      expect(mappingProblems(form, all)).toEqual([]);
    });

    it("needs at least one done option", () => {
      expect(mappingProblems({ ...form, doneOptionIds: [] }, all)).toEqual(["Choose which options of the Done property mean done."]);
    });

    it("needs the option ticking sets to be one that means done", () => {
      expect(mappingProblems({ ...form, setDoneOptionId: "o1" }, all)).toEqual(["Choose what ticking a task sets, from the options that mean done."]);
      expect(mappingProblems({ ...form, setDoneOptionId: "" }, all)).toEqual(["Choose what ticking a task sets, from the options that mean done."]);
    });

    it("needs the option restoring sets to be one that does not mean done", () => {
      expect(mappingProblems({ ...form, setOpenOptionId: "o3" }, all)).toEqual(["Choose what restoring a task sets, from the options that do not mean done."]);
      expect(mappingProblems({ ...form, setOpenOptionId: "" }, all)).toEqual(["Choose what restoring a task sets, from the options that do not mean done."]);
    });

    it("says so when every option means done", () => {
      const everything = { ...form, doneOptionIds: ["o1", "o2", "o3", "o4"], setOpenOptionId: "o1" };
      expect(mappingProblems(everything, all)).toEqual(["Every option means done, so restoring has nothing to set. Leave at least one option out."]);
    });

    it("keeps ticking and restoring consistent as options are ticked", () => {
      // Taking Done (the option ticking sets) out moves ticking to the next done option.
      const without = withDoneOption(form, all, "o3", false);
      expect(without).toMatchObject({ doneOptionIds: ["o4"], setDoneOptionId: "o4", setOpenOptionId: "o1" });
      // Adding what restoring sets moves restoring to an option that does not mean done.
      const added = withDoneOption(form, all, "o1", true);
      expect(added.doneOptionIds).toEqual(["o1", "o3", "o4"]);
      expect(added.setOpenOptionId).toBe("o2");
      expect(mappingProblems(added, all)).toEqual([]);
      // Nothing ticked: nothing is set.
      const none = withDoneOption(withDoneOption(form, all, "o3", false), all, "o4", false);
      expect(none).toMatchObject({ doneOptionIds: [], setDoneOptionId: "" });
    });

    it("drops the choices when the done property is a checkbox again", () => {
      expect(withDoneProperty(form, all, "cb")).toMatchObject({ doneId: "cb", doneOptionIds: [], setDoneOptionId: "", setOpenOptionId: "" });
    });

    it("builds the status with the options in the property's order", () => {
      const built = buildMapping({ ...form, doneOptionIds: ["o4", "o3"] }, all).mapping;
      expect(built?.done).toEqual({ kind: "status", property: { id: "st", name: "Status" }, doneOptionIds: ["o3", "o4"], setDoneOptionId: "o3", setOpenOptionId: "o1" });
    });
  });

  describe("for a priority", () => {
    const withPriority = withPriorityProperty(base, schema(), "pr");

    it("accepts the levels the names suggest", () => {
      expect(mappingProblems(withPriority, schema())).toEqual([]);
    });

    it("needs a level for at least one option", () => {
      expect(mappingProblems({ ...withPriority, levels: {} }, schema())).toEqual(["Give at least one option of Priority a level, or set Priority to None."]);
      expect(mappingProblems({ ...withPriority, levels: { u: 0 } }, schema())).toEqual(["Give at least one option of Priority a level, or set Priority to None."]);
    });

    it("lets a level stand for only one option", () => {
      expect(mappingProblems({ ...withPriority, levels: { u: 1, h: 1, l: 4 } }, schema())).toEqual(["P1 can stand for only one option, but “Urgent” and “High” both have it."]);
    });

    it("needs no levels when there is no priority", () => {
      expect(mappingProblems({ ...base, levels: { u: 1, h: 1 } }, schema())).toEqual([]);
    });
  });

  it("builds nothing while there are problems", () => {
    const result = buildMapping({ ...base, dateId: "" }, schema());
    expect(result.mapping).toBeNull();
    expect(result.problems).toEqual(["Choose the Date property."]);
  });
});
