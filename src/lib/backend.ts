// Typed bridge to the Rust side. Keep it in step with `app::UiState` (src-tauri/src/app.rs)
// and the payloads in src-tauri/src/sync.rs.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { DueInput, Task, TaskData } from "./todoist";
import type { View } from "./views";

export type PinMode = "desktop" | "fallback" | "disabled";
export type Backdrop = "acrylic" | "blur" | "system" | "none";
/**
 * Whether the hotkey for quick add works: registered, switched off (an empty
 * setting), held by another program, not a usable combination, or refused by
 * Windows for another reason.
 */
export type HotkeyState = "active" | "off" | "taken" | "invalid" | "failed";

/** Mirrors `HotkeyStatus` in src-tauri/src/hotkey.rs. */
export interface HotkeyStatus {
  /** The combination, such as "Ctrl+Alt+T"; empty when there is none. */
  combination: string;
  state: HotkeyState;
  /** Why the hotkey does not work, as a sentence for the user. */
  problem: string | null;
}

/** Window and preference state. */
export interface UiState {
  /** Position and size are frozen. */
  locked: boolean;
  /** The user has not hidden the widget from the tray. */
  visible: boolean;
  pin: {
    mode: PinMode;
    /** "Show desktop" (Win+D) is currently active. */
    showDesktop: boolean;
  };
  /** Monitor the widget is on, or null if it could not be read. */
  monitor: { name: string; scale: number } | null;
  backdrop: Backdrop;
  view: View;
  /** Ids of the groups the user folded away. */
  collapsedGroups: string[];
  /** The day weeks start on in Windows' regional settings, 0 (Sunday) to 6. */
  firstWeekday: number;
  /** The hotkey that opens quick add from anywhere, and whether it works. */
  hotkey: HotkeyStatus;
  version: string;
}

export type Auth = "missing" | "ok" | "invalid";
export type Phase = "idle" | "syncing" | "offline" | "error";

export interface SyncStatus {
  auth: Auth;
  phase: Phase;
  error: string | null;
  /** When the last successful sync finished, in Unix milliseconds. */
  syncedAt: number | null;
  /** False until the first successful sync, when there is nothing real to show. */
  hasSnapshot: boolean;
}

/** What Todoist said about one filter query. */
export interface FilterResult {
  query: string;
  /** Null when the filter could not be run; see `error`. */
  tasks: Task[] | null;
  error: string | null;
}

export interface DataBundle {
  status: SyncStatus;
  data: TaskData;
  filter: FilterResult | null;
}

/** A change to one task. Fields that are left out stay as they are. */
export interface TaskEdit {
  id: string;
  content?: string;
  /** As Todoist stores it: 1 (normal) to 4 (urgent, "P1" in the apps). */
  priority?: number;
  /** `null` removes the date. */
  due?: DueInput | null;
  /** Moves the task to the top level of this project. */
  projectId?: string;
}

/** Tasks that had been hidden as done are back, because completing them failed. */
export interface Notice {
  /** Their names, as Todoist holds them (Markdown and all). */
  tasks: string[];
  reason: string;
}

export const getUiState = () => invoke<UiState>("get_ui_state");
export const setLocked = (locked: boolean) => invoke<void>("set_locked", { locked });
/** Tells the backend the first frame is ready, so it can show the window. */
export const widgetReady = () => invoke<void>("widget_ready");

export const getData = () => invoke<DataBundle>("get_data");
/** Rejects with a message for the user if Todoist does not accept the token. */
export const connectTodoist = (token: string) => invoke<void>("connect_todoist", { token });
export const refresh = () => invoke<void>("refresh");

/** Hides the task as done. Todoist is told a few seconds later, unless `undoComplete` comes first. */
export const completeTask = (id: string) => invoke<void>("complete_task", { id });
/** Brings back the ticked tasks Todoist has not been told about yet. */
export const undoComplete = () => invoke<void>("undo_complete");
/** Rejects with a message for the user if the change does not go through. */
export const updateTask = (edit: TaskEdit) => invoke<void>("update_task", { edit });
/**
 * Adds a task from one line of text, read by Todoist's Quick Add. Resolves to
 * the task it made, or null if Todoist did not describe it. Rejects with a
 * message for the user.
 */
export const addTask = (text: string) => invoke<Task | null>("add_task", { text });

export const setView = (view: View) => invoke<void>("set_view", { view });
export const setGroupCollapsed = (group: string, collapsed: boolean) =>
  invoke<void>("set_group_collapsed", { group, collapsed });

/**
 * Changes the hotkey that opens quick add, written like "Ctrl+Alt+T"; an empty
 * text switches it off. Rejects with a message for the user if the combination
 * cannot be used or another program holds it, and then the hotkey in use stays.
 */
export const setHotkey = (combination: string) => invoke<void>("set_hotkey", { combination });

// The quick-add popup, for its own page.
/** Hides the popup and gives the keyboard back to the window that had it. */
export const closeQuickAdd = () => invoke<void>("quick_add_close");
/** Brings the popup back, without the keyboard, to say that a task was not added. */
export const revealQuickAdd = () => invoke<void>("quick_add_reveal");
/** Tells the window how tall the page's content is, in CSS pixels. */
export const resizeQuickAdd = (height: number) => invoke<void>("quick_add_resize", { height });

const on =
  <T>(event: string) =>
  (handler: (payload: T) => void): Promise<UnlistenFn> =>
    listen<T>(event, (message) => handler(message.payload));

export const onUiState = on<UiState>("ui-state");
export const onSyncStatus = on<SyncStatus>("sync-status");
export const onTaskData = on<TaskData>("tasks-data");
export const onFilterResult = on<FilterResult | null>("filter-result");
export const onNotice = on<Notice>("task-notice");
/**
 * The quick-add popup is on screen. `focused` is false when it does not have
 * the keyboard: Windows would not hand it over, or the popup came back by
 * itself to report a failure.
 */
export const onQuickAddShown = on<{ focused: boolean }>("quick-add-shown");
export const onQuickAddHidden = on<null>("quick-add-hidden");
