import { describe, expect, it } from "vitest";
import { formatTime, parseDue } from "./dates";
import { LOOK_AHEAD_MS, LOOK_BACK_MS, reminderSchedule } from "./reminders";
import type { Project, Task, TaskData } from "./todoist";
import { timedTasks } from "./views";

// Monday 9 November 2026, noon, in whatever zone the tests run in.
const NOW = new Date(2026, 10, 9, 12, 0, 0);

let nextId = 1;

function task(fields: Partial<Task> & { on?: string } = {}): Task {
  const { on, ...rest } = fields;
  return {
    id: `t${nextId++}`,
    content: "Task",
    description: "",
    project_id: "home",
    section_id: null,
    parent_id: null,
    child_order: 0,
    day_order: 0,
    priority: 1,
    due: on ? { date: on, string: "", is_recurring: false } : null,
    labels: [],
    ...rest,
  };
}

const home: Project = { id: "home", name: "Home", color: "green", parent_id: null, child_order: 0, inbox_project: false };

function dataset(tasks: Task[], closing: string[] = []): TaskData {
  return { tasks, projects: [home], sections: [], labels: [], filters: [], closing: closing.map((id) => ({ id, undoable: true })) };
}

describe("the reminders' schedule", () => {
  it("has the tasks with a time of day, read as the lists read them, and no others", () => {
    const floating = task({ content: "Call **dentist**", on: "2026-11-09T17:30:00" });
    const fixed = task({ content: "Report", due: { date: "2026-11-10T08:00:00Z", timezone: "Europe/Madrid", string: "tomorrow 9am", is_recurring: false } });
    const dateOnly = task({ content: "Water the plants", on: "2026-11-09" });
    const undated = task({ content: "Someday" });
    const entries = reminderSchedule(dataset([fixed, floating, dateOnly, undated]), NOW);

    expect(entries.map((entry) => entry.id)).toEqual([floating.id, fixed.id]);
    const [first, second] = entries;
    // A floating time is wall-clock time where the PC is; a fixed one is an instant.
    expect(first.at).toBe(new Date(2026, 10, 9, 17, 30).getTime());
    expect(second.at).toBe(Date.UTC(2026, 10, 10, 8, 0));
    expect(first.at).toBe(parseDue(floating.due)!.at);
    // The name as plain text, the time as the lists write it, and the project.
    expect(first).toEqual({ id: floating.id, due: "2026-11-09T17:30:00", at: first.at, title: "Call dentist", time: formatTime(first.at), project: "Home" });
    // The due date as Todoist gives it, which tells one occurrence from the next.
    expect(second.due).toBe("2026-11-10T08:00:00Z");
  });

  it("follows daylight saving the way the lists do", () => {
    // 29 March 2026: the clocks go forward in Europe. 9:30 stays 9:30 on the wall.
    const spring = task({ on: "2026-03-29T09:30:00" });
    const [entry] = reminderSchedule(dataset([spring]), new Date(2026, 2, 29, 6, 0));
    expect(entry.at).toBe(new Date(2026, 2, 29, 9, 30).getTime());
    expect(entry.at).toBe(parseDue(spring.due)!.at);
  });

  it("leaves out what the lists leave out", () => {
    const ticked = task({ on: "2026-11-09T15:00:00" });
    const archived = task({ project_id: "gone", on: "2026-11-09T15:00:00" });
    const heading = task({ content: "* Afternoon", on: "2026-11-09T15:00:00" });
    const kept = task({ on: "2026-11-09T15:00:00" });
    const entries = reminderSchedule(dataset([ticked, archived, heading, kept], [ticked.id]), NOW);
    expect(entries.map((entry) => entry.id)).toEqual([kept.id]);
  });

  it("reaches a few hours back and a week ahead", () => {
    const longAgo = task({ on: "2026-11-09T05:00:00" });
    const thisMorning = task({ on: "2026-11-09T07:00:00" });
    const nextWeek = task({ on: "2026-11-16T09:00:00" });
    const later = task({ on: "2026-11-30T09:00:00" });
    const ids = reminderSchedule(dataset([longAgo, thisMorning, nextWeek, later]), NOW).map((entry) => entry.id);
    expect(ids).toEqual([thisMorning.id, nextWeek.id]);
    expect(LOOK_BACK_MS).toBe(6 * 3_600_000);
    expect(LOOK_AHEAD_MS).toBeGreaterThanOrEqual(7 * 86_400_000);
  });

  it("names a task without a name as a task", () => {
    const [entry] = reminderSchedule(dataset([task({ content: "   ", on: "2026-11-09T18:00:00" })]), NOW);
    expect(entry.title).toBe("A task");
  });

  it("gives the times earliest first, subtasks included", () => {
    const parent = task({ on: "2026-11-09T19:00:00" });
    const child = task({ parent_id: parent.id, on: "2026-11-09T18:00:00" });
    expect(timedTasks(dataset([parent, child]), NOW).map((each) => each.task.id)).toEqual([child.id, parent.id]);
  });
});
