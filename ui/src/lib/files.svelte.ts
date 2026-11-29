// View state of the file panel next to an SSH tab: which folder is shown, what is selected and the
// transfer list. Rust owns the files and the jobs; this store mirrors its answers and events and
// names entries by (listing id, index).
import { SvelteMap, SvelteSet } from "svelte/reactivity";
import { toApiError } from "./api";
import type { SessionListener } from "./sessions.svelte";
import type {
  Api,
  NavTarget,
  OverwriteAnswer,
  RemoteEntry,
  RemoteListing,
  SessionState,
  TransferJob,
  UploadKind,
} from "./types";

export interface TabFiles {
  open: boolean;
  /** The session is connected; without it there is nothing to show. */
  connected: boolean;
  listing: RemoteListing | null;
  /** A listing, a new folder or a rename is on its way. */
  busy: boolean;
  error: string | null;
  /** Indices into `listing.entries`. */
  selected: SvelteSet<number>;
  /** The row the keyboard moves from: a selected one, or `null`. */
  cursor: number | null;
  sort: { key: "name" | "size" | "modified"; down: boolean };
  /** In id order. */
  jobs: TransferJob[];
}

export type SortKey = TabFiles["sort"]["key"];

/** A row as shown; `index` is the entry's place in the listing. */
export interface FileRow {
  index: number;
  entry: RemoteEntry;
}

/**
 * Entries chosen for an action: indices together with the id of the listing they were read from.
 * A listing can be replaced at any time, so the two are only ever taken and passed on together.
 */
export interface EntryChoice {
  listing: number;
  indices: number[];
}

/** An overwrite question that waits for the user, with what answering it takes. */
export interface PendingQuestion {
  tabId: string;
  job: number;
  /** What the job does ("Upload 3 items"). */
  label: string;
  question: NonNullable<TransferJob["question"]>;
}

/** The tab whose file panel is at this element (a drop position), or `null`. */
export function dropTarget(at: Element | null): string | null {
  return at?.closest("[data-files-panel]")?.getAttribute("data-files-panel") ?? null;
}

/** As many finished jobs as Rust keeps per tab; it drops the oldest without an event. */
const MAX_FINISHED = 100;

/** Codes that only say the session is over; the tab itself shows that. */
const SESSION_OVER = new Set(["session_not_connected", "sftp_session_ended"]);

/**
 * An answer or a cancel for what is gone already (a second quick click, a job that ended
 * meanwhile): the list shows how things are.
 */
const TOO_LATE = "not_found";

function unfinished(job: TransferJob): boolean {
  return job.state === "waiting" || job.state === "running";
}

/** The same folder with the same entries: every index still names the same row. */
function sameRows(a: RemoteListing, b: RemoteListing): boolean {
  return (
    a.path === b.path &&
    a.entries.length === b.entries.length &&
    a.entries.every((e, i) => e.name === b.entries[i]!.name && e.kind === b.entries[i]!.kind)
  );
}

function trim(jobs: TransferJob[]): TransferJob[] {
  let over = jobs.filter((j) => !unfinished(j)).length - MAX_FINISHED;
  if (over <= 0) return jobs;
  return jobs.filter((j) => unfinished(j) || over-- <= 0);
}

// The listing and the jobs are replaced whole, so they need no deep proxy (10 000 entries).
class View implements TabFiles {
  open = $state(false);
  connected = $state(false);
  listing = $state.raw<RemoteListing | null>(null);
  busy = $state(false);
  error = $state<string | null>(null);
  readonly selected = new SvelteSet<number>();
  cursor = $state<number | null>(null);
  sort = $state.raw<TabFiles["sort"]>({ key: "name", down: false });
  jobs = $state.raw<TransferJob[]>([]);
}

class Tab {
  readonly view = new View();
  /** Open dialogs and menus that name entries of the shown listing: no refresh meanwhile. */
  holds = 0;
  /** Number of the latest listing request; older replies are dropped. */
  latest = 0;
  /** Something may have changed that no listing applied here shows: read the folder again. */
  owed = false;
  /** That came after the latest request was sent, so its listing may not show it either. */
  newer = false;
  /** A native dialog of a download or an upload is asked for and not answered yet. */
  picking = false;
  /** When its open question arrived: the lowest number is asked first. */
  asked = 0;
  /** Where a Shift range starts. */
  anchor: number | null = null;
  /** Jobs taken off the list; ids are never used twice. */
  readonly cleared = new SvelteSet<number>();
}

export class FilesStore implements SessionListener {
  #api: Api;
  #sessionIdOf: (tabId: string) => string | null;
  #tabs = new SvelteMap<string, Tab>();
  /** Questions seen so far, over all tabs. */
  #questions = 0;
  /** The sorted rows of a listing: with 10 000 entries, sorting per key press would drag. */
  #sorted = new WeakMap<RemoteListing, { sort: TabFiles["sort"]; rows: FileRow[] }>();

  constructor(api: Api, sessionIdOf: (tabId: string) => string | null) {
    this.#api = api;
    this.#sessionIdOf = sessionIdOf;
  }

  /** The panel of a tab. Only reads, so it is safe in a `$derived`. */
  of(tabId: string): TabFiles {
    return this.#tabs.get(tabId)?.view ?? new View();
  }

  toggle(tabId: string): void {
    const tab = this.#tab(tabId);
    tab.view.open = !tab.view.open;
    if (tab.view.open && tab.view.connected) void this.#open(tabId, tab);
  }

  async go(tabId: string, to: NavTarget): Promise<void> {
    await this.#list(tabId, (sid) => this.#api.sftpNavigate(sid, to));
  }

  /** Double click or Enter: a file is downloaded, everything else is opened (Rust decides). */
  async activate(tabId: string, listing: number, index: number): Promise<void> {
    const shown = this.of(tabId).listing;
    // the kind is only known for the listing shown; an older id goes to Rust, which refuses it
    if (shown?.listing === listing) {
      const entry = shown.entries[index];
      if (!entry) return;
      if (entry.kind === "file") return this.download(tabId, { listing, indices: [index] });
    }
    await this.go(tabId, { to: "entry", listing, index });
  }

  /**
   * Keeps the store's own refreshes back until the returned function is called: a dialog or menu
   * names entries of the shown listing, and a refresh would replace it. What the user asks for is
   * still read. A refresh that came due meanwhile runs on the last release.
   */
  hold(tabId: string): () => void {
    const tab = this.#tabs.get(tabId);
    if (!tab) return () => {};
    tab.holds++;
    let held = true;
    return () => {
      if (!held) return;
      held = false;
      tab.holds--;
      if (tab.owed && this.#tabs.get(tabId) === tab) this.#readOwed(tabId, tab);
    };
  }

  /**
   * The entries as shown: folders first, then by the sort key. The array is shared between calls;
   * callers must not change it.
   */
  rows(tabId: string): FileRow[] {
    const { listing, sort } = this.of(tabId);
    if (!listing) return [];
    const known = this.#sorted.get(listing);
    if (known?.sort === sort) return known.rows;
    const { key, down } = sort;
    const direction = down ? -1 : 1;
    const rows = listing.entries
      .map((entry, index) => ({ index, entry }))
      .sort((a, b) => {
        const folders = Number(b.entry.kind === "folder") - Number(a.entry.kind === "folder");
        if (folders !== 0) return folders;
        // an unknown size or time counts as the smallest; ties go by name
        const by = key === "name" ? 0 : (a.entry[key] ?? -1) - (b.entry[key] ?? -1);
        return direction * (by || a.entry.name.localeCompare(b.entry.name));
      });
    this.#sorted.set(listing, { sort, rows });
    return rows;
  }

  /** The same column again turns the order around. */
  sortBy(tabId: string, key: SortKey): void {
    const view = this.#tabs.get(tabId)?.view;
    if (view) view.sort = { key, down: view.sort.key === key && !view.sort.down };
  }

  /** The selected entries in the order of the rows, with their listing; `null` for none. */
  selection(tabId: string): EntryChoice | null {
    const { listing, selected } = this.of(tabId);
    const indices = this.rows(tabId)
      .map((r) => r.index)
      .filter((i) => selected.has(i));
    return listing && indices.length > 0 ? { listing: listing.listing, indices } : null;
  }

  /** Like the tree: a click selects one, Ctrl or Cmd toggles, Shift selects a range of rows. */
  select(tabId: string, index: number, mods: { toggle: boolean; range: boolean }): void {
    const tab = this.#tabs.get(tabId);
    if (!tab?.view.listing?.entries[index]) return;
    const { selected } = tab.view;
    if (mods.toggle) {
      if (selected.delete(index)) {
        if (tab.view.cursor === index) tab.view.cursor = [...selected].pop() ?? null;
        if (tab.anchor === index) tab.anchor = tab.view.cursor;
        return;
      }
      selected.add(index);
      tab.anchor = tab.view.cursor = index;
    } else if (mods.range) {
      this.#range(tabId, tab, index);
    } else {
      this.#only(tab, index);
    }
  }

  selectAll(tabId: string): void {
    const tab = this.#tabs.get(tabId);
    if (!tab) return;
    const rows = this.rows(tabId);
    for (const row of rows) tab.view.selected.add(row.index);
    tab.view.cursor ??= rows[0]?.index ?? null;
    tab.anchor ??= tab.view.cursor;
  }

  /**
   * Arrow keys: moves from the last chosen row and stops at the ends; with `range` (Shift) the
   * selection stretches from the anchor. Returns the index now reached (to scroll to), or `null`.
   */
  step(tabId: string, delta: 1 | -1, range: boolean): number | null {
    const tab = this.#tabs.get(tabId);
    const rows = this.rows(tabId);
    if (!tab || rows.length === 0) return null;
    const at = rows.findIndex((r) => r.index === tab.view.cursor);
    const start = delta > 0 ? 0 : rows.length - 1;
    const to = at < 0 ? start : Math.min(Math.max(at + delta, 0), rows.length - 1);
    const { index } = rows[to]!;
    if (range) this.#range(tabId, tab, index);
    else this.#only(tab, index);
    return index;
  }

  async newFolder(tabId: string, name: string): Promise<void> {
    const listing = this.of(tabId).listing?.listing;
    if (listing === undefined) return;
    await this.#list(tabId, (sid) => this.#api.sftpNewFolder(sid, listing, name), true);
  }

  /** `listing` is the id `index` was read from. */
  async rename(tabId: string, listing: number, index: number, name: string): Promise<void> {
    const shown = this.of(tabId).listing;
    if (shown?.listing === listing) {
      const entry = shown.entries[index];
      // an unchanged name could be answered with `name_exists`
      if (!entry || entry.name === name) return;
    }
    await this.#list(tabId, (sid) => this.#api.sftpRename(sid, listing, index, name), true);
  }

  /** Deletes entries of `listing`; the caller has asked the user about exactly these. */
  async remove(tabId: string, listing: number, indices: number[]): Promise<void> {
    await this.#onEntries(tabId, { listing, indices }, (sid, chosen) =>
      this.#api.sftpDelete(sid, chosen.listing, chosen.indices),
    );
  }

  /** Downloads the chosen entries, or else the selection. */
  async download(tabId: string, chosen?: EntryChoice): Promise<void> {
    const choice = chosen ?? this.selection(tabId);
    await this.#oneDialog(tabId, () =>
      this.#onEntries(tabId, choice, (sid, { listing, indices }) =>
        this.#api.sftpDownload(sid, listing, indices),
      ),
    );
  }

  async upload(tabId: string, kind: UploadKind): Promise<void> {
    const listing = this.of(tabId).listing?.listing;
    if (listing === undefined) return;
    await this.#oneDialog(tabId, () =>
      this.#act(tabId, (sid) => this.#api.sftpUpload(sid, listing, kind)),
    );
  }

  async uploadDropped(tabId: string, dropId: number): Promise<void> {
    const listing = this.of(tabId).listing?.listing;
    if (listing === undefined) return;
    await this.#act(tabId, (sid) => this.#api.sftpUploadDropped(sid, listing, dropId));
  }

  async cancel(tabId: string, job: number): Promise<void> {
    await this.#act(tabId, (sid) => this.#api.sftpCancel(sid, job), TOO_LATE);
  }

  async answer(
    tabId: string,
    job: number,
    question: number,
    answer: OverwriteAnswer,
  ): Promise<void> {
    await this.#act(tabId, (sid) => this.#api.sftpAnswer(sid, job, question, answer), TOO_LATE);
  }

  async clearFinished(tabId: string): Promise<void> {
    await this.#act(tabId, async (sid) => {
      const gone = await this.#api.sftpClearFinished(sid);
      const tab = this.#tabs.get(tabId);
      if (!tab) return;
      for (const id of gone) tab.cleared.add(id);
      tab.view.jobs = tab.view.jobs.filter((j) => !tab.cleared.has(j.id));
    });
  }

  /** Whether a transfer or delete of the tab waits or runs. */
  unfinished(tabId: string): boolean {
    return this.of(tabId).jobs.some(unfinished);
  }

  /**
   * What the tab strip marks, so that it is seen also while the panel is not: a question that waits
   * for the user (the queue stands still until then), else a job that waits or runs.
   */
  attention(tabId: string): "question" | "busy" | null {
    if (this.of(tabId).jobs.some((job) => job.question !== null)) return "question";
    return this.unfinished(tabId) ? "busy" : null;
  }

  /**
   * The question to put to the user now: the one that has waited longest, so that a later one does
   * not take its place under the pointer. Only connected tabs: another's cannot be answered.
   */
  nextQuestion(): PendingQuestion | null {
    let next: PendingQuestion | null = null;
    let asked = Infinity;
    for (const [tabId, tab] of this.#tabs) {
      if (!tab.view.connected) continue;
      // one job of a tab runs at a time, so there is at most one
      const job = tab.view.jobs.find((j) => j.question !== null);
      if (!job?.question || tab.asked >= asked) continue;
      asked = tab.asked;
      next = { tabId, job: job.id, label: job.label, question: job.question };
    }
    return next;
  }

  // --- session events --------------------------------------------------------------------------

  job(tabId: string, job: TransferJob): void {
    const tab = this.#tab(tabId);
    // its end can arrive after the answer that took it off the list
    if (tab.cleared.has(job.id)) {
      this.#refresh(tabId, tab);
      return;
    }
    const jobs = [...tab.view.jobs];
    const at = jobs.findIndex((j) => j.id === job.id);
    const before = jobs[at];
    if (job.question && job.question.id !== before?.question?.id) tab.asked = ++this.#questions;
    if (before) jobs[at] = job;
    else {
      jobs.push(job);
      jobs.sort((a, b) => a.id - b.id);
    }
    tab.view.jobs = trim(jobs);
    // it may have changed the folder, also when it failed or was cancelled
    if (!unfinished(job) && (!before || unfinished(before))) this.#refresh(tabId, tab);
  }

  state(tabId: string, state: SessionState): void {
    const tab = this.#tab(tabId);
    const connected = state === "connected";
    if (connected === tab.view.connected) return;
    tab.view.connected = connected;
    if (connected) {
      if (tab.view.open) void this.#open(tabId, tab);
    } else {
      // Rust dropped the listing; its jobs and the folder stay for the next connection
      tab.latest++;
      tab.owed = tab.newer = false;
      tab.view.busy = false;
      this.#clearSelection(tab);
    }
  }

  closed(tabId: string): void {
    this.#tabs.delete(tabId);
  }

  // --- internals -------------------------------------------------------------------------------

  #tab(tabId: string): Tab {
    let tab = this.#tabs.get(tabId);
    if (!tab) {
      tab = new Tab();
      this.#tabs.set(tabId, tab);
    }
    return tab;
  }

  async #open(tabId: string, tab: Tab): Promise<void> {
    const sid = this.#sessionIdOf(tabId);
    if (sid) await this.#request(tabId, tab, () => this.#api.sftpOpen(sid), "open");
  }

  /** A listing request the user made. */
  async #list(
    tabId: string,
    call: (sid: string) => Promise<RemoteListing>,
    changes = false,
  ): Promise<void> {
    const tab = this.#tabs.get(tabId);
    const sid = this.#sessionIdOf(tabId);
    if (!tab || !sid) return;
    await this.#request(tabId, tab, () => call(sid), changes ? "change" : "open");
  }

  /** The shown folder may have changed: it is read again. */
  #refresh(tabId: string, tab: Tab): void {
    tab.owed = tab.newer = true;
    this.#readOwed(tabId, tab);
  }

  /**
   * Reads the shown folder again, keeping any message. While a request runs it waits for that one:
   * a refresh would overtake it, and Rust would drop the navigation the user asked for.
   */
  #readOwed(tabId: string, tab: Tab): void {
    const sid = this.#sessionIdOf(tabId);
    const { open, connected, busy } = tab.view;
    if (!sid || !open || !connected || busy || tab.holds > 0) return;
    void this.#request(tabId, tab, () => this.#api.sftpNavigate(sid, { to: "refresh" }), "refresh");
  }

  /** One listing request: only the reply of the latest one counts. */
  async #request(
    tabId: string,
    tab: Tab,
    call: () => Promise<RemoteListing>,
    kind: "open" | "change" | "refresh",
  ): Promise<void> {
    const request = ++tab.latest;
    const quiet = kind === "refresh";
    // what is owed already will be in this listing; it stays owed until one is applied
    tab.newer = false;
    tab.view.busy = true;
    if (!quiet) tab.view.error = null;
    try {
      const listing = await call();
      if (this.#tabs.get(tabId) !== tab || request !== tab.latest) return;
      this.#show(tab, listing);
      tab.owed = tab.newer;
    } catch (e) {
      if (this.#tabs.get(tabId) !== tab || request !== tab.latest) return;
      const { code, message } = toApiError(e);
      const staleId = code === "listing_stale" && !quiet;
      if (!staleId && code !== "cancelled" && !(quiet && SESSION_OVER.has(code))) {
        // a refresh never replaces the message of what led to it
        tab.view.error = quiet ? (tab.view.error ?? message) : message;
      }
      // a refresh that failed is not repeated for what it was sent for
      if (quiet) tab.owed = tab.newer;
      // the change may have been made although reading the folder failed
      else if (staleId || (kind === "change" && code !== "cancelled")) tab.owed = true;
    }
    tab.view.busy = false;
    if (tab.owed) this.#readOwed(tabId, tab);
  }

  #show(tab: Tab, listing: RemoteListing): void {
    const before = tab.view.listing;
    tab.view.listing = listing;
    if (!before || !sameRows(before, listing)) this.#clearSelection(tab);
  }

  /**
   * Runs `ask`, which opens a native dialog, unless one of the tab is still pending: another click
   * or key press must not stack a second one on it.
   */
  async #oneDialog(tabId: string, ask: () => Promise<void>): Promise<void> {
    const tab = this.#tabs.get(tabId);
    if (!tab || tab.picking) return;
    tab.picking = true;
    try {
      await ask();
    } finally {
      tab.picking = false;
    }
  }

  /** A command about jobs: it answers no listing. `ignored` is a code that is no error here. */
  async #act(
    tabId: string,
    call: (sid: string) => Promise<unknown>,
    ignored?: string,
  ): Promise<void> {
    const tab = this.#tabs.get(tabId);
    const sid = this.#sessionIdOf(tabId);
    if (!tab || !sid) return;
    tab.view.error = null;
    try {
      await call(sid);
    } catch (e) {
      if (this.#tabs.get(tabId) !== tab) return;
      const { code, message } = toApiError(e);
      if (code === "listing_stale") this.#refresh(tabId, tab);
      else if (code !== "cancelled" && code !== ignored) tab.view.error = message;
    }
  }

  /** Runs a job command on chosen entries; nothing is sent for none. */
  async #onEntries(
    tabId: string,
    chosen: EntryChoice | null,
    call: (sid: string, chosen: EntryChoice) => Promise<unknown>,
  ): Promise<void> {
    if (!chosen || chosen.indices.length === 0) return;
    await this.#act(tabId, (sid) => call(sid, chosen));
  }

  #only(tab: Tab, index: number): void {
    this.#clearSelection(tab);
    tab.view.selected.add(index);
    tab.anchor = tab.view.cursor = index;
  }

  #range(tabId: string, tab: Tab, index: number): void {
    const rows = this.rows(tabId);
    const from = rows.findIndex((r) => r.index === tab.anchor);
    const to = rows.findIndex((r) => r.index === index);
    if (from < 0 || to < 0) {
      this.#only(tab, index);
      return;
    }
    tab.view.selected.clear();
    for (let i = Math.min(from, to); i <= Math.max(from, to); i++) {
      tab.view.selected.add(rows[i]!.index);
    }
    tab.view.cursor = index;
  }

  #clearSelection(tab: Tab): void {
    tab.view.selected.clear();
    tab.anchor = tab.view.cursor = null;
  }
}
