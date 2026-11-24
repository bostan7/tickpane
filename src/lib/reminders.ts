// What the reminders are told: the tasks with a time of day and when each is
// due, read by the same rules as the lists. The backend keeps the time and
// shows the notifications (src-tauri/src/reminders.rs), because a page that
// is hidden or covered gets its timers slowed down.

import type { SourceKind } from "./backend";
import { formatTime } from "./dates";
import { plainText, type TaskData } from "./todoist";
import { timedTasks, type ViewOptions } from "./views";

/** One task with a time of day. Mirrors `Entry` in src-tauri/src/reminders.rs. */
export interface ReminderEntry {
  id: string;
  /** The source the task belongs to, which a click on its reminder opens it in; only for a task that says. */
  source?: SourceKind;
  /** The due date as Todoist gives it, which tells one occurrence of a repeating task from the next. */
  due: string;
  /** When it is due, in milliseconds since the epoch. */
  at: number;
  /** The task's name as plain text: the notification's title. */
  title: string;
  /** The time of day, as the lists write it. */
  time: string;
  project: string | null;
}

/**
 * How far back the list reaches. What came due while the PC slept is named
 * afterwards in one notification if it is recent; three hours, in the backend.
 */
export const LOOK_BACK_MS = 6 * 60 * 60 * 1000;
/** And how far ahead. A new list goes over whenever the tasks change, and every ten minutes. */
export const LOOK_AHEAD_MS = 8 * 24 * 60 * 60 * 1000;
export const MAX_ENTRIES = 500;

export function reminderSchedule(data: TaskData, now: Date, options: ViewOptions = {}): ReminderEntry[] {
  const from = now.getTime() - LOOK_BACK_MS;
  const to = now.getTime() + LOOK_AHEAD_MS;
  return timedTasks(data, now, options)
    .filter(({ at }) => at >= from && at <= to)
    .slice(0, MAX_ENTRIES)
    .map(({ task, at, project }) => {
      const entry: ReminderEntry = {
        id: task.id,
        due: task.due?.datetime || task.due?.date || "",
        at,
        title: plainText(task.content) || "A task",
        time: formatTime(at),
        project: project?.name ?? null,
      };
      if (task.source) entry.source = task.source;
      return entry;
    });
}
