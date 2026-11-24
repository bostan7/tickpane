// The rules of the settings' Source section for showing several sources at
// once: which sources have a "Show its tasks" switch, which switch cannot be
// turned off, what turning one on or off asks of the backend, and what each
// card says of its own source. Pure functions, so that the rules can be tested;
// the component only shows what these return.
import type { SourceInfo, SourceKind, SyncStatus } from "./backend";

/** Why the last shown source's switch cannot be turned off. */
export const LAST_SHOWN_TEXT = "At least one source has to be shown.";

/** What a source's "Show its tasks" switch looks like. */
export interface ShowSwitch {
  /**
   * A source that is not connected has no switch (it shows its connect form),
   * unless it is one of several shown: then it has one, to turn it off.
   */
  visible: boolean;
  on: boolean;
  /** The last shown source cannot be switched off. */
  disabled: boolean;
  /** The short line that says why it is disabled; null otherwise. */
  why: string | null;
  /** "New tasks go here" is offered: one of several shown, and connected. */
  offersDefault: boolean;
}

/**
 * The switch of `source`, given the kinds shown now and how many sources are
 * connected. With one source connected and one shown there is nothing to show
 * beside it, so no card has a switch and the section reads as it did with one
 * source. A source shown with others whose secret is gone (it could not be
 * read at start) keeps a switch, so that it can be turned off.
 */
export function showSwitch(source: Pick<SourceInfo, "kind" | "connected">, shown: readonly SourceKind[], connected = 2): ShowSwitch {
  const on = shown.includes(source.kind);
  const last = on && shown.length <= 1;
  const several = shown.length >= 2;
  const visible = source.connected ? connected >= 2 || several : on && several;
  return { visible, on, disabled: last, why: last ? LAST_SHOWN_TEXT : null, offersDefault: several && on && source.connected };
}

/** What `setShownSources` is asked for. */
export interface ShownChoice {
  kinds: SourceKind[];
  defaultSource: SourceKind;
}

/** `kinds` in the order of `sources` (Todoist first), without repeats. */
function inOrder(sources: readonly Pick<SourceInfo, "kind">[], kinds: Iterable<SourceKind>): SourceKind[] {
  const wanted = new Set(kinds);
  return sources.map((each) => each.kind).filter((kind) => wanted.has(kind));
}

/**
 * What to ask for when the switch of `kind` is turned `on` or off. The default
 * stays unless it is the source turned off, and then it is the first source
 * left. Null when nothing would change, or when it would leave nothing shown.
 */
export function shownAfterSwitch(
  sources: readonly Pick<SourceInfo, "kind">[],
  shown: readonly SourceKind[],
  defaultSource: SourceKind,
  kind: SourceKind,
  on: boolean,
): ShownChoice | null {
  if (shown.includes(kind) === on) return null;
  const kinds = inOrder(sources, on ? [...shown, kind] : shown.filter((each) => each !== kind));
  if (kinds.length === 0) return null;
  return { kinds, defaultSource: kinds.includes(defaultSource) ? defaultSource : kinds[0] };
}

/** What to ask for when `kind` is chosen as where new tasks go; null when it is already, or is not shown. */
export function shownAfterDefault(shown: readonly SourceKind[], defaultSource: SourceKind, kind: SourceKind): ShownChoice | null {
  if (kind === defaultSource || !shown.includes(kind)) return null;
  return { kinds: [...shown], defaultSource: kind };
}

/** "New tasks go here" is offered only when there is a choice: two or more sources are shown. */
export const choosesDefault = (shown: readonly SourceKind[]): boolean => shown.length >= 2;

/**
 * The old "Show tasks from" choice, which switches to one source alone, is
 * offered while one source is shown, as before; with several shown the
 * switches say it.
 */
export const offersSingleChoice = (shown: readonly SourceKind[]): boolean => shown.length <= 1;

/**
 * The card as it shows: for a shown source, what must be done in Settings
 * comes from that source's own sync status, which a sync updates the moment it
 * finds a problem; the copy in the UI state only changes with the next one.
 */
export function cardOf(source: SourceInfo, status: SyncStatus | null): SourceInfo {
  return source.active && status ? { ...source, setup: status.setup } : source;
}

/** A shown source's own token or sign-in was turned down. */
export const isRejected = (source: Pick<SourceInfo, "active" | "connected">, status: SyncStatus | null): boolean =>
  source.active && source.connected && status?.auth === "invalid";
