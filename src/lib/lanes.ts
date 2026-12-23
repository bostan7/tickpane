// Several sources side by side. The backend runs one lane per shown source,
// each with its own tasks, sync status, filter answer and done list, and each
// sends its own events, naming itself. The page keeps a `Lane` per shown
// source the same way (`foldLane` takes each event, `withBundles` and
// `withDoneLists` the readings of `getLanes` and `getDoneLists`), and merges
// them into the one set of tasks, the one status and the one done list the
// widget shows. Pure functions, so the rules can be tested.
//
// The identity rule: with one lane, what is merged is that lane's own, the
// very objects, only tagged with their source. `mergeData` gives its data,
// `combinedStatus` its status, `mergeDone` its list, `mergeFilter` its filter
// answer, `doneNoteOf` its note, and `laneNotices` nothing. So one source
// shown behaves exactly as one source did before.

import type { DataBundle, DoneEntry, DoneToday, FilterResult, Phase, SourceInfo, SourceKind, SyncStatus } from "./backend";
import { dayOf, formatDay, formatTime } from "./dates";
import { doneNote } from "./done";
import { capabilitiesOf, defaultKind, shownKinds, SOURCE_NAMES, sourceInfoFor, type SourcesState } from "./source";
import { EMPTY_DATA, isNewerData, type TaskData } from "./todoist";
import type { View } from "./views";

/** One shown source's part of what the widget shows. */
export interface Lane {
  source: SourceKind;
  data: TaskData;
  /** Null until the source has said how it syncs. */
  status: SyncStatus | null;
  filter: FilterResult | null;
  /** Null until the source has sent its list of what was completed. */
  done: DoneToday | null;
  /**
   * When an event last brought each part, counted up across all lanes; absent
   * for a part no event has brought. A reading (`withBundles`,
   * `withDoneLists`) never goes over a part an event has brought, which is
   * newer; and the latest status's `pendingError` is the one shown.
   */
  heard?: { status?: number; filter?: number; done?: number };
}

/** A lane before anything is known of it. Its data is its own empty object, never the shared `EMPTY_DATA`. */
export function emptyLane(source: SourceKind): Lane {
  return { source, data: { tasks: [], projects: [], sections: [], labels: [], filters: [], closing: [] }, status: null, filter: null, done: null };
}

/** The lane of `kind`, if it is there. */
export function laneOf(lanes: readonly Lane[], kind: SourceKind | null | undefined): Lane | null {
  return lanes.find((lane) => lane.source === kind) ?? null;
}

/** How a source syncs, from its lane; null until it has said. For Settings, which shows each source's own state. */
export function laneStatus(lanes: readonly Lane[], kind: SourceKind | null | undefined): SyncStatus | null {
  return laneOf(lanes, kind)?.status ?? null;
}

/**
 * A lane gives its tasks to the widget while its source is connected and set
 * up. One that is offline still gives the tasks it has; one that is signed
 * out, refused or needs setting up gives none, and says so in its notice.
 */
export function contributes(lane: Lane): boolean {
  return lane.status?.auth === "ok" && !lane.status.setup;
}

// Tags. Every object a lane holds says which source it is of. The objects
// come fresh from the backend's JSON and belong to the page alone, so they are
// tagged in place: a list of 20,000 tasks is not copied to be tagged.

/** The data objects already tagged, with the source they were tagged for. */
const tagged = new WeakMap<object, SourceKind>();

function tagAll(list: readonly { source?: SourceKind }[] | null | undefined, source: SourceKind): void {
  if (!list) return;
  for (const each of list) each.source = source;
}

/** Tags the data and everything in it with `source`, in place; once for each object. The shared `EMPTY_DATA` is never written to. */
export function tagData(data: TaskData, source: SourceKind): TaskData {
  if (data === EMPTY_DATA || tagged.get(data) === source) return data;
  tagAll(data.tasks, source);
  tagAll(data.projects, source);
  tagAll(data.sections, source);
  tagAll(data.labels, source);
  tagAll(data.filters, source);
  tagAll(data.closing, source);
  tagAll(data.closed, source);
  tagAll(data.pending, source);
  data.source = source;
  tagged.set(data, source);
  return data;
}

function tagFilter(filter: FilterResult | null, source: SourceKind): FilterResult | null {
  if (!filter || tagged.get(filter) === source) return filter;
  filter.source = source;
  tagAll(filter.tasks, source);
  tagged.set(filter, source);
  return filter;
}

function tagDone(done: DoneToday, source: SourceKind): DoneToday {
  if (tagged.get(done) === source) return done;
  tagAll(done.items, source);
  tagged.set(done, source);
  return done;
}

/**
 * The lanes for `shown`, in its order: those there are kept as they are, new
 * ones start empty, and those of sources no longer shown go. The same array
 * when nothing changes. While `shown` is not known yet (empty, before the UI
 * state has come), the lanes stay as they are.
 */
export function laneSet(lanes: readonly Lane[], shown: readonly SourceKind[]): readonly Lane[] {
  if (shown.length === 0) return lanes;
  if (lanes.length === shown.length && lanes.every((lane, at) => lane.source === shown[at])) return lanes;
  return shown.map((kind) => laneOf(lanes, kind) ?? emptyLane(kind));
}

/** An event from the backend, by its name, with what it brought. */
export type LaneEvent =
  | { event: "tasks-data"; payload: TaskData }
  | { event: "sync-status"; payload: SyncStatus }
  | { event: "filter-result"; payload: FilterResult | null }
  | { event: "done-today"; payload: DoneToday };

let serial = 0;

/**
 * The lane a payload belongs to: the source it names, while that source is
 * shown (or while `shown` is not known yet). A payload that names no source
 * comes from an older backend, which shows one source: it is that source's.
 */
function laneKind(source: SourceKind | undefined, shown: readonly SourceKind[]): SourceKind | null {
  if (source) return shown.length === 0 || shown.includes(source) ? source : null;
  return shown.length === 1 ? shown[0] : null;
}

function sourceOfEvent(update: LaneEvent): SourceKind | undefined {
  switch (update.event) {
    case "tasks-data":
    case "sync-status":
      return update.payload.source;
    case "filter-result":
      return update.payload?.source;
    case "done-today":
      return update.payload.sourceKind;
  }
}

function replaced(lanes: readonly Lane[], kind: SourceKind, next: (lane: Lane) => Lane): readonly Lane[] {
  const at = lanes.findIndex((lane) => lane.source === kind);
  const result = [...lanes];
  if (at < 0) result.push(next(emptyLane(kind)));
  else result[at] = next(lanes[at]);
  return result;
}

/**
 * Folds one event into the lanes: it replaces that source's part. Tasks older
 * than the lane holds are dropped (`isNewerData`, per lane: a large payload
 * can arrive after a smaller one made later). An event of a source that is not
 * shown is ignored. A filter answer of null names no source: it clears every
 * lane's answer (only the filter source's can have one). Returns the same
 * array when nothing changes.
 */
export function foldLane(lanes: readonly Lane[], update: LaneEvent, shown: readonly SourceKind[]): readonly Lane[] {
  const current = laneSet(lanes, shown);
  if (update.event === "filter-result" && update.payload === null) {
    // Every lane sends a null when it is shown, Notion's too, so a null may
    // not be about the filter source at all. It clears the answers but is not
    // remembered as heard: the reading of `getLanes` that follows a change of
    // the shown sources brings the filter source's answer back.
    return current.map((lane) => (lane.filter === null && !lane.heard?.filter ? lane : { ...lane, filter: null, heard: { ...lane.heard, filter: undefined } }));
  }
  const kind = laneKind(sourceOfEvent(update), shown);
  if (!kind) return current;
  switch (update.event) {
    case "tasks-data": {
      const lane = laneOf(current, kind);
      if (lane && !isNewerData(lane.data, update.payload)) return current;
      const data = tagData(update.payload, kind);
      return replaced(current, kind, (each) => ({ ...each, data }));
    }
    case "sync-status": {
      const at = ++serial;
      return replaced(current, kind, (each) => ({ ...each, status: update.payload, heard: { ...each.heard, status: at } }));
    }
    case "filter-result": {
      const at = ++serial;
      const filter = tagFilter(update.payload, kind);
      return replaced(current, kind, (each) => ({ ...each, filter, heard: { ...each.heard, filter: at } }));
    }
    case "done-today": {
      const at = ++serial;
      const done = tagDone(update.payload, kind);
      return replaced(current, kind, (each) => ({ ...each, done, heard: { ...each.heard, done: at } }));
    }
  }
}

/**
 * Folds in what `getLanes` read, at the start and whenever the shown sources
 * have changed. What an event has brought meanwhile is newer and stays: a
 * lane's status or filter answer once an event has brought one, and its tasks
 * when the reading is older (`isNewerData`).
 */
export function withBundles(lanes: readonly Lane[], bundles: readonly DataBundle[], shown: readonly SourceKind[]): readonly Lane[] {
  let current = laneSet(lanes, shown);
  for (const bundle of bundles) {
    const kind = laneKind(bundle.source ?? bundle.data.source ?? bundle.status.source, shown);
    if (!kind) continue;
    const lane = laneOf(current, kind) ?? emptyLane(kind);
    const data = isNewerData(lane.data, bundle.data) ? tagData(bundle.data, kind) : lane.data;
    const status = lane.heard?.status ? lane.status : bundle.status;
    const filter = lane.heard?.filter ? lane.filter : tagFilter(bundle.filter, kind);
    if (laneOf(current, kind) && data === lane.data && status === lane.status && filter === lane.filter) continue;
    current = replaced(current, kind, (each) => ({ ...each, data, status, filter }));
  }
  return current;
}

/** Folds in what `getDoneLists` read; a list an event has brought meanwhile is newer and stays. */
export function withDoneLists(lanes: readonly Lane[], lists: readonly DoneToday[], shown: readonly SourceKind[]): readonly Lane[] {
  let current = laneSet(lanes, shown);
  for (const list of lists) {
    const kind = laneKind(list.sourceKind, shown);
    if (!kind) continue;
    const lane = laneOf(current, kind);
    if (lane?.heard?.done) continue;
    const done = tagDone(list, kind);
    current = replaced(current, kind, (each) => ({ ...each, done }));
  }
  return current;
}

// Merging.

/** The parts last merged, and what they made: a status that changes alone gives back the same data, so nothing is laid out again. */
let lastParts: readonly TaskData[] = [];
let lastMerged: TaskData | null = null;

function concat<T>(lists: readonly (readonly T[])[]): T[] {
  return ([] as T[]).concat(...lists);
}

/**
 * The tasks the widget shows, from every lane that gives its tasks
 * (`contributes`), in the lanes' order, each object tagged with its source.
 * With one lane, that lane's data itself (tagged), whatever its status, as
 * with one source before. With several, and only one giving its tasks, that
 * one's data itself; with none, empty data. `shown` (optional) keeps to those
 * sources, in its order.
 */
export function mergeData(lanes: readonly Lane[], shown?: readonly SourceKind[]): TaskData {
  const list = shown ? laneSet(lanes, shown) : lanes;
  if (list.length === 0) return EMPTY_DATA;
  if (list.length === 1) return tagData(list[0].data, list[0].source);
  const parts = list.filter(contributes).map((lane) => tagData(lane.data, lane.source));
  if (parts.length === 0) return EMPTY_DATA;
  if (parts.length === 1) return parts[0];
  if (lastMerged && lastParts.length === parts.length && lastParts.every((part, at) => part === parts[at])) return lastMerged;
  const merged: TaskData = {
    tasks: concat(parts.map((part) => part.tasks)),
    projects: concat(parts.map((part) => part.projects)),
    sections: concat(parts.map((part) => part.sections)),
    labels: concat(parts.map((part) => part.labels)),
    filters: concat(parts.map((part) => part.filters)),
    closing: concat(parts.map((part) => part.closing)),
    closed: concat(parts.map((part) => part.closed ?? [])),
    pending: concat(parts.map((part) => part.pending ?? [])),
  };
  lastParts = parts;
  lastMerged = merged;
  return merged;
}

/** The filter answer on hand: the lane's with one lane; with several, the one lane that has one (the filter source's). */
export function mergeFilter(lanes: readonly Lane[]): FilterResult | null {
  if (lanes.length === 1) return tagFilter(lanes[0].filter, lanes[0].source);
  const lane = lanes.find((each) => each.filter !== null);
  return lane ? tagFilter(lane.filter, lane.source) : null;
}

/**
 * The lane whose word counts for the widget as a whole: the default source's
 * while it gives its tasks, else the first that does; with none giving tasks,
 * the default's if it is connected (it needs setting up), else the first
 * connected one; with none connected, the default's. Its source is the one
 * the connect, setup and "can't load" screens are about.
 */
function leadLane(lanes: readonly Lane[], defaultSource: SourceKind | null | undefined): Lane {
  const preferred = laneOf(lanes, defaultSource) ?? lanes[0];
  const pick = (test: (lane: Lane) => boolean) => (test(preferred) ? preferred : lanes.find(test));
  return pick(contributes) ?? pick((lane) => lane.status?.auth === "ok") ?? preferred;
}

/** The source the widget as a whole speaks for (see `leadLane`); null without lanes. */
export function leadSource(lanes: readonly Lane[], defaultSource?: SourceKind | null): SourceKind | null {
  return lanes.length > 0 ? leadLane(lanes, defaultSource).source : null;
}

/**
 * The oldest sync time of the lanes: null when any of them has not synced, as
 * the tasks of that one could be from before the PC slept; null for none.
 */
function oldestSync(lanes: readonly Lane[]): number | null {
  if (lanes.length === 0) return null;
  let oldest = Number.POSITIVE_INFINITY;
  for (const lane of lanes) {
    const at = lane.status?.syncedAt ?? null;
    if (at === null) return null;
    oldest = Math.min(oldest, at);
  }
  return oldest;
}

/**
 * One status for the widget's body, footer and connect screen, which read it
 * exactly as they read one source's. One lane: its status itself. Several: the
 * body shows tasks while any lane gives them (`auth` "ok"); with none, the
 * lead lane's status itself (`leadLane`: the default's connect screen, or the
 * setup screen when every connected source needs setting up). While some give
 * their tasks: `hasSnapshot` if any of them has tasks to show; `phase`
 * "syncing" if any of them syncs, else "offline" or "error" when every one of
 * them is (offline when any is), else "idle", with that lane's `error`;
 * `syncedAt` the oldest of those with tasks; `pending` the sum over all lanes;
 * `pendingError` the latest; `source` the lead lane's. Each lane's own
 * trouble is said by `laneNotices`.
 */
export function combinedStatus(lanes: readonly Lane[], defaultSource?: SourceKind | null): SyncStatus | null {
  if (lanes.length === 0) return null;
  if (lanes.length === 1) return lanes[0].status;
  const lead = leadLane(lanes, defaultSource);
  const giving = lanes.filter(contributes);
  if (giving.length === 0) return lead.status;

  const phases = giving.map((lane) => lane.status!.phase);
  let phase: Phase = "idle";
  if (phases.includes("syncing")) phase = "syncing";
  else if (phases.every((each) => each === "offline" || each === "error")) phase = phases.includes("offline") ? "offline" : "error";
  const troubled = phase === "offline" || phase === "error" ? giving.find((lane) => lane.status!.phase === phase) : undefined;
  const withTasks = giving.filter((lane) => lane.status!.hasSnapshot);

  let pending: number | undefined;
  let pendingError: string | null = null;
  let latest = -1;
  for (const lane of lanes) {
    const status = lane.status;
    if (!status) continue;
    if (status.pending !== undefined) pending = (pending ?? 0) + status.pending;
    const at = lane.heard?.status ?? 0;
    if (status.pendingError && at >= latest) {
      pendingError = status.pendingError;
      latest = at;
    }
  }

  return {
    auth: "ok",
    phase,
    error: troubled?.status!.error ?? null,
    syncedAt: oldestSync(withTasks.length > 0 ? withTasks : giving),
    hasSnapshot: withTasks.length > 0,
    setup: null,
    pending,
    pendingError,
    source: lead.source,
  };
}

/** When the tasks the reminders and the morning summary are read from were synced: the oldest of the lanes they were taken from. One lane: its own sync time. */
export function scheduleSyncedAt(lanes: readonly Lane[]): number | null {
  if (lanes.length === 1) return lanes[0].status?.syncedAt ?? null;
  return oldestSync(lanes.filter((lane) => contributes(lane) && lane.status!.hasSnapshot));
}

// Notices.

/** One troubled source, said in one line under the header in multi mode. */
export interface LaneNotice {
  source: SourceKind;
  /** The line, naming the source. */
  text: string;
  /** The fix is in Settings: the line offers a "Settings" button. */
  settings: boolean;
  /** The service's or the backend's own words, for a tooltip; null when none. */
  detail: string | null;
}

/** What a source is called: as `sources` names it, else its usual name. */
function nameIn(sources: readonly Pick<SourceInfo, "kind" | "name">[], kind: SourceKind): string {
  return sources.find((each) => each.kind === kind)?.name ?? SOURCE_NAMES[kind];
}

/** "10:42" today, "yesterday 10:42", "Mon 10:42" or "9 Nov 10:42" on an earlier day. */
function whenSynced(at: number, now: Date, time: (at: number) => string): string {
  const day = dayOf(new Date(at));
  const today = dayOf(now);
  if (day === today) return time(at);
  const said = formatDay(day, today);
  return `${said === "Yesterday" ? "yesterday" : said} ${time(at)}`;
}

function noticeFor(kind: SourceKind, name: string, status: SyncStatus, now: Date, time: (at: number) => string): LaneNotice | null {
  const line = (text: string, settings: boolean, detail: string | null): LaneNotice => ({ source: kind, text, settings, detail });
  if (status.auth === "invalid") {
    switch (kind) {
      case "googletasks":
        return line("Google signed Tickpane out of Google Tasks. Sign in again in Settings.", true, status.error);
      case "microsofttodo":
        return line("Microsoft signed Tickpane out of Microsoft To Do. Sign in again in Settings.", true, status.error);
      case "markdown":
        return line(`Tickpane cannot read the folder of ${name}. Choose it again in Settings.`, true, status.error);
      default:
        return line(`${name} turned down the saved token. Reconnect it in Settings.`, true, status.error);
    }
  }
  if (status.auth === "missing") return line(`${name} is not connected. Connect it in Settings.`, true, null);
  if (status.setup) return line(`${name} needs setting up in Settings.`, true, status.setup);
  if (status.phase === "offline") {
    const text = status.hasSnapshot && status.syncedAt !== null ? `${name} is offline · last updated ${whenSynced(status.syncedAt, now, time)}` : `${name} could not be reached yet`;
    return line(text, false, status.error);
  }
  if (status.phase === "error") {
    const error = status.error?.trim() ?? "";
    // Its own sentence, which names the source as a rule; one that does not gets the name in front.
    const text = error === "" ? `${name} has a sync problem` : error.includes(name) ? error : `${name}: ${error}`;
    return line(text, false, status.error);
  }
  return null;
}

/**
 * One short line for each shown source in trouble, in the lanes' order: only
 * in multi mode (nothing for one lane, whose trouble the widget says as
 * before). Offline ("Notion is offline · last updated 10:42", or "Notion could
 * not be reached yet"), a sync problem (its own sentence), needing setup, or
 * signed out or refused, the last three offering Settings. While no source
 * gives its tasks, the lead source's screen (connect or setup) says its
 * trouble, so its line is left out. `sources` is `UiState.sources`, for the
 * names and the default source.
 */
export function laneNotices(lanes: readonly Lane[], sources: readonly SourceInfo[], now: Date = new Date(), time: (at: number) => string = formatTime): LaneNotice[] {
  if (lanes.length < 2) return [];
  const lead = leadLane(lanes, sources.find((each) => each.isDefault)?.kind);
  const anyGiving = lanes.some(contributes);
  const notices: LaneNotice[] = [];
  for (const lane of lanes) {
    if (!lane.status || (!anyGiving && lane === lead)) continue;
    const notice = noticeFor(lane.source, nameIn(sources, lane.source), lane.status, now, time);
    if (notice) notices.push(notice);
  }
  return notices;
}

// Done today.

/** The lanes whose done lists count: those giving their tasks, of a source that has such a list. */
function doneLanes(lanes: readonly Lane[], sources: readonly SourceInfo[]): Lane[] {
  return lanes.filter((lane) => {
    const info = sources.find((each) => each.kind === lane.source);
    return contributes(lane) && (info === undefined || capabilitiesOf(info).completedToday);
  });
}

/**
 * What was completed lately, as one list. One lane: its list itself (its
 * entries tagged with the source). Several: the entries of the lanes that
 * count (giving their tasks, with a done list), tagged, newest first; `ready`
 * once every one of them has its list ready; `source` "source" only when every
 * list is the service's own; `problem` their problems, each after its
 * source's name; `staleSince` the oldest. Null while no lane that counts has
 * sent a list. `sources` is `UiState.sources`, for names and capabilities.
 */
export function mergeDone(lanes: readonly Lane[], sources: readonly SourceInfo[] = []): DoneToday | null {
  if (lanes.length === 0) return null;
  if (lanes.length === 1) return lanes[0].done && tagDone(lanes[0].done, lanes[0].source);
  const counted = doneLanes(lanes, sources);
  const lists = counted.flatMap((lane) => (lane.done ? [{ kind: lane.source, done: tagDone(lane.done, lane.source) }] : []));
  if (lists.length === 0) return null;
  const items = concat<DoneEntry>(lists.map((each) => each.done.items)).sort((a, b) => b.completedAt - a.completedAt);
  const problems = lists.flatMap((each) => (each.done.problem ? [`${nameIn(sources, each.kind)}: ${each.done.problem}`] : []));
  const stale = lists.flatMap((each) => (each.done.staleSince !== null ? [each.done.staleSince] : []));
  return {
    items,
    source: lists.every((each) => each.done.source === "source") ? "source" : "widget",
    problem: problems.length > 0 ? problems.join(" ") : null,
    staleSince: stale.length > 0 ? Math.min(...stale) : null,
    ready: counted.every((lane) => lane.done?.ready === true),
  };
}

/**
 * What to say under Done today about where the list comes from: one lane, as
 * `doneNote` says it; several, each source's own note after its name
 * ("Notion: Only the tasks completed in this widget are listed."), joined; null
 * when every list is its service's own, up to date.
 */
export function doneNoteOf(lanes: readonly Lane[], sources: readonly SourceInfo[] = [], time: (at: number) => string = formatTime): string | null {
  if (lanes.length <= 1) return doneNote(lanes[0]?.done ?? null, time);
  const notes = doneLanes(lanes, sources).flatMap((lane) => {
    const note = doneNote(lane.done, time);
    return note ? [`${nameIn(sources, lane.source)}: ${note}`] : [];
  });
  return notes.length > 0 ? notes.join(" ") : null;
}

// Where a new task goes.

/** The sources a new task can go to: the shown ones that give their tasks (connected and set up), in the order of `ui.sources`. */
export function addTargets(ui: SourcesState | null | undefined, lanes: readonly Lane[]): SourceInfo[] {
  return shownKinds(ui).flatMap((kind) => {
    const lane = laneOf(lanes, kind);
    const info = sourceInfoFor(ui, kind);
    return lane && info && contributes(lane) ? [info] : [];
  });
}

/**
 * Where the add box (or quick add) starts: the viewed project's source in a
 * project view, else the default source, else the first source a task can go
 * to; null when there is none.
 */
export function startTarget(ui: SourcesState | null | undefined, lanes: readonly Lane[], view: View): SourceKind | null {
  const targets = addTargets(ui, lanes).map((each) => each.kind);
  if (view.kind === "project") {
    const owner = lanes.find((lane) => targets.includes(lane.source) && lane.data.projects.some((project) => project.id === view.projectId));
    if (owner) return owner.source;
  }
  const preferred = defaultKind(ui);
  return targets.includes(preferred) ? preferred : (targets[0] ?? null);
}

/** Where a new task goes: the source picked in the box while a task can still go there, else where the box starts. */
export function addTarget(ui: SourcesState | null | undefined, lanes: readonly Lane[], view: View, picked: SourceKind | null): SourceKind | null {
  if (picked !== null && addTargets(ui, lanes).some((each) => each.kind === picked)) return picked;
  return startTarget(ui, lanes, view);
}
