// Typed bridge to the Rust side. Keep it in step with `app::UiState` (src-tauri/src/app.rs)
// and the payloads in src-tauri/src/sync.rs.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { Task, TaskData } from "./todoist";
import type { View } from "./views";

export type PinMode = "desktop" | "fallback" | "disabled";
export type Backdrop = "acrylic" | "blur" | "system" | "none";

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

export const getUiState = () => invoke<UiState>("get_ui_state");
export const setLocked = (locked: boolean) => invoke<void>("set_locked", { locked });
/** Tells the backend the first frame is ready, so it can show the window. */
export const widgetReady = () => invoke<void>("widget_ready");

export const getData = () => invoke<DataBundle>("get_data");
/** Rejects with a message for the user if Todoist does not accept the token. */
export const connectTodoist = (token: string) => invoke<void>("connect_todoist", { token });
export const refresh = () => invoke<void>("refresh");
export const setView = (view: View) => invoke<void>("set_view", { view });
export const setGroupCollapsed = (group: string, collapsed: boolean) =>
  invoke<void>("set_group_collapsed", { group, collapsed });

const on =
  <T>(event: string) =>
  (handler: (payload: T) => void): Promise<UnlistenFn> =>
    listen<T>(event, (message) => handler(message.payload));

export const onUiState = on<UiState>("ui-state");
export const onSyncStatus = on<SyncStatus>("sync-status");
export const onTaskData = on<TaskData>("tasks-data");
export const onFilterResult = on<FilterResult | null>("filter-result");
