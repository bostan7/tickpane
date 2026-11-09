// Typed bridge to the Rust side. Keep it in step with `app::UiState` in src-tauri/src/app.rs.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type PinMode = "desktop" | "fallback" | "disabled";
export type Backdrop = "acrylic" | "blur" | "system" | "none";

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
  version: string;
}

export const getUiState = () => invoke<UiState>("get_ui_state");

export const setLocked = (locked: boolean) => invoke<void>("set_locked", { locked });

/** Tells the backend the first frame is ready, so it can show the window. */
export const widgetReady = () => invoke<void>("widget_ready");

export const onUiState = (handler: (state: UiState) => void): Promise<UnlistenFn> =>
  listen<UiState>("ui-state", (event) => handler(event.payload));
