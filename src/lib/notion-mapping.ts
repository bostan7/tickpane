// The Notion mapping form: which properties of the chosen database stand for a
// task's date, done state, priority, project and tags. The settings page holds
// a `MappingForm` (plain ids and choices, easy to bind to controls); these
// functions turn a saved mapping or Notion's suggestion into a form, say what
// is wrong with a form, and build the `NotionMapping` the backend takes. The
// backend checks the mapping again against Notion. Pure functions, so the
// rules can be tested.

import type { NotionMapping, NotionOption, NotionProperty, NotionSchema, PropertyRef } from "./backend";

export type Level = 1 | 2 | 3 | 4;
/** A priority level for an option, or 0 for none. */
export type FormLevel = 0 | Level;

/** The fields that take a property, and the types of property each accepts. */
export const PROPERTY_TYPES = {
  date: ["date"],
  done: ["checkbox", "status"],
  priority: ["select"],
  project: ["select", "relation"],
  tags: ["multi_select"],
} as const;
export type MappedField = keyof typeof PROPERTY_TYPES;

const FIELD_NAMES: Record<MappedField, string> = { date: "Date", done: "Done", priority: "Priority", project: "Project", tags: "Tags" };

/** What the settings page edits. A property is chosen by its Notion id; empty means none. */
export interface MappingForm {
  dataSourceId: string;
  databaseId: string;
  databaseName: string;
  titleId: string;
  dateId: string;
  doneId: string;
  /** For a status: the options that mean done. */
  doneOptionIds: string[];
  /** For a status: what ticking a task sets. */
  setDoneOptionId: string;
  /** For a status: what restoring a task sets. */
  setOpenOptionId: string;
  priorityId: string;
  /** The level of each option of the priority property, by option id; options not listed have none. */
  levels: Record<string, FormLevel>;
  projectId: string;
  tagsId: string;
}

export const LEVELS: readonly Level[] = [1, 2, 3, 4];

export const propertyById = (schema: NotionSchema, id: string): NotionProperty | undefined =>
  id === "" ? undefined : schema.properties.find((property) => property.id === id);

/** The properties a field can use, in the database's order. */
export function choicesFor(schema: NotionSchema, field: MappedField): NotionProperty[] {
  const types: readonly string[] = PROPERTY_TYPES[field];
  return schema.properties.filter((property) => types.includes(property.type));
}

/** The form for a mapping, as saved or as Notion suggests it. */
export function formOf(mapping: NotionMapping): MappingForm {
  const status = mapping.done.kind === "status" ? mapping.done : null;
  const levels: Record<string, FormLevel> = {};
  for (const each of mapping.priority?.levels ?? []) levels[each.optionId] = each.level;
  return {
    dataSourceId: mapping.dataSourceId,
    databaseId: mapping.databaseId,
    databaseName: mapping.databaseName,
    titleId: mapping.title.id,
    dateId: mapping.date.id,
    doneId: mapping.done.property.id,
    doneOptionIds: status ? [...status.doneOptionIds] : [],
    setDoneOptionId: status?.setDoneOptionId ?? "",
    setOpenOptionId: status?.setOpenOptionId ?? "",
    priorityId: mapping.priority?.property.id ?? "",
    levels,
    projectId: mapping.project?.property.id ?? "",
    tagsId: mapping.tags?.property.id ?? "",
  };
}

const plain = (text: string) =>
  text
    .normalize("NFD")
    .replace(/[̀-ͯ]/g, "")
    .toLowerCase()
    .trim();

/** The level an option's name suggests, as Notion's suggestion reads names; 0 when it suggests none. */
export function guessLevel(name: string): FormLevel {
  const key = plain(name);
  if (["urgent", "p1", "highest", "critical"].includes(key)) return 1;
  if (["high", "p2"].includes(key)) return 2;
  if (["medium", "normal", "p3", "mid"].includes(key)) return 3;
  if (["low", "p4", "lowest"].includes(key)) return 4;
  return 0;
}

/** The levels to start with when a priority property is chosen: each option by what its name suggests, none twice. */
export function guessLevels(property: NotionProperty | undefined): Record<string, FormLevel> {
  const levels: Record<string, FormLevel> = {};
  const used = new Set<FormLevel>();
  for (const option of property?.options ?? []) {
    const level = guessLevel(option.name);
    if (level !== 0 && !used.has(level)) {
      levels[option.id] = level;
      used.add(level);
    }
  }
  return levels;
}

/** The options of a status property under the headings of its groups; options in no group come last. */
export function optionsByGroup(property: NotionProperty | undefined): { id: string; name: string; options: NotionOption[] }[] {
  if (!property) return [];
  const byId = new Map(property.options.map((option) => [option.id, option]));
  const listed = new Set<string>();
  const sections = property.groups.map((group) => {
    const options = group.optionIds.flatMap((id) => {
      const option = byId.get(id);
      if (!option) return [];
      listed.add(id);
      return [option];
    });
    return { id: group.id, name: group.name, options };
  });
  const other = property.options.filter((option) => !listed.has(option.id));
  return other.length > 0 ? [...sections, { id: "other", name: "Other", options: other }] : sections;
}

/**
 * What a status property's options mean, to start with: the options of the
 * group named Complete, Completed or Done (else the last group) mean done,
 * ticking sets the first of them, restoring sets the first option of the group
 * named To-do, To do or Not started (else the first group).
 */
export function statusDefaults(property: NotionProperty | undefined): Pick<MappingForm, "doneOptionIds" | "setDoneOptionId" | "setOpenOptionId"> {
  const groups = optionsByGroup(property).filter((group) => group.options.length > 0);
  if (groups.length === 0) return { doneOptionIds: [], setDoneOptionId: "", setOpenOptionId: "" };
  const named = (names: string[]) => groups.find((group) => names.includes(plain(group.name)));
  const doneGroup = named(["complete", "completed", "done"]) ?? groups[groups.length - 1];
  const openGroup = named(["to-do", "to do", "todo", "not started"]) ?? groups.find((group) => group !== doneGroup) ?? groups[0];
  const doneOptionIds = doneGroup.options.map((option) => option.id);
  const open = openGroup.options.find((option) => !doneOptionIds.includes(option.id)) ?? property!.options.find((option) => !doneOptionIds.includes(option.id));
  return { doneOptionIds, setDoneOptionId: doneOptionIds[0], setOpenOptionId: open?.id ?? "" };
}

/** The form after the user picks another done property: a status gets its starting choices, a checkbox needs none. */
export function withDoneProperty(form: MappingForm, schema: NotionSchema, id: string): MappingForm {
  const property = propertyById(schema, id);
  const defaults = property?.type === "status" ? statusDefaults(property) : { doneOptionIds: [], setDoneOptionId: "", setOpenOptionId: "" };
  return { ...form, doneId: id, ...defaults };
}

/** The form after the user picks another priority property: each option starts at the level its name suggests. */
export function withPriorityProperty(form: MappingForm, schema: NotionSchema, id: string): MappingForm {
  return { ...form, priorityId: id, levels: guessLevels(propertyById(schema, id)) };
}

/** The form after the user ticks or unticks an option as meaning done; what ticking and restoring set stay consistent with that. */
export function withDoneOption(form: MappingForm, schema: NotionSchema, optionId: string, done: boolean): MappingForm {
  const ids = new Set(form.doneOptionIds);
  if (done) ids.add(optionId);
  else ids.delete(optionId);
  const property = propertyById(schema, form.doneId);
  // Keep the order of the property's options.
  const doneOptionIds = (property?.options ?? []).map((option) => option.id).filter((id) => ids.has(id));
  let setDoneOptionId = form.setDoneOptionId;
  if (!doneOptionIds.includes(setDoneOptionId)) setDoneOptionId = doneOptionIds[0] ?? "";
  let setOpenOptionId = form.setOpenOptionId;
  if (doneOptionIds.includes(setOpenOptionId)) setOpenOptionId = property?.options.find((option) => !doneOptionIds.includes(option.id))?.id ?? "";
  return { ...form, doneOptionIds, setDoneOptionId, setOpenOptionId };
}

const ref = (property: NotionProperty): PropertyRef => ({ id: property.id, name: property.name });

/** Why the form cannot be saved as it stands, as sentences; empty when it can. */
export function mappingProblems(form: MappingForm, schema: NotionSchema): string[] {
  const problems: string[] = [];
  const need = (field: MappedField, id: string, required: boolean): NotionProperty | undefined => {
    if (id === "") {
      if (required) problems.push(`Choose the ${FIELD_NAMES[field]} property.`);
      return undefined;
    }
    const property = propertyById(schema, id);
    if (!property) {
      problems.push(`The ${FIELD_NAMES[field]} property is not in this database. Choose another.`);
      return undefined;
    }
    if (!(PROPERTY_TYPES[field] as readonly string[]).includes(property.type)) {
      problems.push(`“${property.name}” cannot be used for ${FIELD_NAMES[field]}: it is a ${property.type.replace(/_/g, " ")} property.`);
      return undefined;
    }
    return property;
  };

  if (!form.dataSourceId) problems.push("Choose a database.");
  if (!propertyById(schema, form.titleId) || propertyById(schema, form.titleId)?.type !== "title") problems.push("This database has no title property.");

  const date = need("date", form.dateId, true);
  const done = need("done", form.doneId, true);
  const priority = need("priority", form.priorityId, false);
  const project = need("project", form.projectId, false);
  const tags = need("tags", form.tagsId, false);

  if (done?.type === "status") {
    const known = new Set(done.options.map((option) => option.id));
    const doneIds = form.doneOptionIds.filter((id) => known.has(id));
    if (doneIds.length === 0) {
      problems.push("Choose which options of the Done property mean done.");
    } else {
      if (!doneIds.includes(form.setDoneOptionId)) problems.push("Choose what ticking a task sets, from the options that mean done.");
      if (!known.has(form.setOpenOptionId) || doneIds.includes(form.setOpenOptionId)) {
        problems.push(doneIds.length === known.size ? "Every option means done, so restoring has nothing to set. Leave at least one option out." : "Choose what restoring a task sets, from the options that do not mean done.");
      }
    }
  }

  if (priority) {
    const known = new Set(priority.options.map((option) => option.id));
    const chosen = Object.entries(form.levels).filter(([id, level]) => known.has(id) && level !== 0);
    if (chosen.length === 0) problems.push("Give at least one option of Priority a level, or set Priority to None.");
    for (const level of LEVELS) {
      const names = chosen.filter(([, each]) => each === level).map(([id]) => `“${priority.options.find((option) => option.id === id)?.name}”`);
      if (names.length > 1) problems.push(`P${level} can stand for only one option, but ${names.join(" and ")} both have it.`);
    }
  }

  const used = new Map<string, MappedField>();
  for (const [field, property] of [["date", date], ["done", done], ["priority", priority], ["project", project], ["tags", tags]] as [MappedField, NotionProperty | undefined][]) {
    if (!property) continue;
    const other = used.get(property.id);
    if (other) problems.push(`“${property.name}” is used for both ${FIELD_NAMES[other]} and ${FIELD_NAMES[field]}.`);
    else used.set(property.id, field);
  }
  return problems;
}

/** The mapping for the backend, or the problems that stop it. */
export function buildMapping(form: MappingForm, schema: NotionSchema): { mapping: NotionMapping; problems: [] } | { mapping: null; problems: string[] } {
  const problems = mappingProblems(form, schema);
  const title = propertyById(schema, form.titleId);
  const date = propertyById(schema, form.dateId);
  const doneProperty = propertyById(schema, form.doneId);
  if (problems.length > 0 || !title || !date || !doneProperty) return { mapping: null, problems: problems.length > 0 ? problems : ["The mapping is not complete."] };

  const known = new Set(doneProperty.options.map((option) => option.id));
  const done: NotionMapping["done"] =
    doneProperty.type === "status"
      ? {
          kind: "status",
          property: ref(doneProperty),
          doneOptionIds: doneProperty.options.map((option) => option.id).filter((id) => form.doneOptionIds.includes(id) && known.has(id)),
          setDoneOptionId: form.setDoneOptionId,
          setOpenOptionId: form.setOpenOptionId,
        }
      : { kind: "checkbox", property: ref(doneProperty) };

  const priorityProperty = propertyById(schema, form.priorityId);
  const priority: NotionMapping["priority"] = priorityProperty
    ? {
        property: ref(priorityProperty),
        levels: priorityProperty.options.flatMap((option) => {
          const level = form.levels[option.id] ?? 0;
          return level === 0 ? [] : [{ optionId: option.id, level }];
        }),
      }
    : null;

  const projectProperty = propertyById(schema, form.projectId);
  const project: NotionMapping["project"] = projectProperty ? { kind: projectProperty.type === "relation" ? "relation" : "select", property: ref(projectProperty) } : null;
  const tagsProperty = propertyById(schema, form.tagsId);

  return {
    mapping: {
      dataSourceId: schema.dataSourceId,
      databaseId: schema.databaseId,
      databaseName: schema.name,
      title: ref(title),
      date: ref(date),
      done,
      priority,
      project,
      tags: tagsProperty ? { property: ref(tagsProperty) } : null,
    },
    problems: [],
  };
}
