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
  listing: RemoteListing | null;
  /** A listing, a new folder or a rename is on its way. */
  busy: boolean;
  error: string | null;
  /** Indices into `listing.entries`. */
  selected: SvelteSet<number>;
  sort: { key: "name" | "size" | "modified"; down: boolean };
  /** In id order. */
  jobs: TransferJob[];
}

export type SortKey = TabFiles["sort"]["key"];

/** As many finished jobs as Rust keeps per tab; it drops the oldest without an event. */
const MAX_FINISHED = 100;

/** Codes that only say the session is over; the tab itself shows that. */
const SESSION_OVER = new Set(["session_not_connected", "sftp_session_ended"]);

function unfinished(job: TransferJob): boolean {
  return job.state === "waiting" || job.state === "running";
}

function trim(jobs: TransferJob[]): TransferJob[] {
  let over = jobs.filter((j) => !unfinished(j)).length - MAX_FINISHED;
  if (over <= 0) return jobs;
  return jobs.filter((j) => unfinished(j) || over-- <= 0);
}

// The listing and the jobs are replaced whole, so they need no deep proxy (10 000 entries).
class View implements TabFiles {
  open = $state(false);
  listing = $state.raw<RemoteListing | null>(null);
  busy = $state(false);
  error = $state<string | null>(null);
  readonly selected = new SvelteSet<number>();
  sort = $state.raw<TabFiles["sort"]>({ key: "name", down: false });
  jobs = $state.raw<TransferJob[]>([]);
}

class Tab {
  readonly view = new View();
  connected = false;
  /** Number of the latest listing request; older replies are dropped. */
  latest = 0;
  /** A refresh waits for the running request to end. */
  stale = false;
  /** Where a Shift range starts, and the row the keyboard moves from. */
  anchor: number | null = null;
  cursor: number | null = null;
  /** Jobs taken off the list; ids are never used twice. */
  readonly cleared = new SvelteSet<number>();
}

export class FilesStore implements SessionListener {
  #api: Api;
  #sessionIdOf: (tabId: string) => string | null;
  #tabs = new SvelteMap<string, Tab>();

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
    if (tab.view.open && tab.connected) void this.#open(tabId, tab);
  }

  async go(tabId: string, to: NavTarget): Promise<void> {
    await this.#list(tabId, (sid) => this.#api.sftpNavigate(sid, to));
  }

  /** Double click or Enter: a file is downloaded, everything else is opened (Rust decides). */
  async activate(tabId: string, index: number): Promise<void> {
    const listing = this.of(tabId).listing;
    const entry = listing?.entries[index];
    if (!listing || !entry) return;
    if (entry.kind === "file") await this.download(tabId, [index]);
    else await this.go(tabId, { to: "entry", listing: listing.listing, index });
  }

  /** The entries as shown: folders first, then by the sort key; `index` is the listing's. */
  rows(tabId: string): { index: number; entry: RemoteEntry }[] {
    const { listing, sort } = this.of(tabId);
    if (!listing) return [];
    const { key, down } = sort;
    const direction = down ? -1 : 1;
    return listing.entries
      .map((entry, index) => ({ index, entry }))
      .sort((a, b) => {
        const folders = Number(b.entry.kind === "folder") - Number(a.entry.kind === "folder");
        if (folders !== 0) return folders;
        // an unknown size or time counts as the smallest; ties go by name
        const by = key === "name" ? 0 : (a.entry[key] ?? -1) - (b.entry[key] ?? -1);
        return direction * (by || a.entry.name.localeCompare(b.entry.name));
      });
  }

  /** The same column again turns the order around. */
  sortBy(tabId: string, key: SortKey): void {
    const view = this.#tabs.get(tabId)?.view;
    if (view) view.sort = { key, down: view.sort.key === key && !view.sort.down };
  }

  /** Like the tree: a click selects one, Ctrl or Cmd toggles, Shift selects a range of rows. */
  select(tabId: string, index: number, mods: { toggle: boolean; range: boolean }): void {
    const tab = this.#tabs.get(tabId);
    if (!tab?.view.listing?.entries[index]) return;
    const { selected } = tab.view;
    if (mods.toggle) {
      if (selected.delete(index)) {
        if (tab.cursor === index) tab.cursor = [...selected].pop() ?? null;
        if (tab.anchor === index) tab.anchor = tab.cursor;
        return;
      }
      selected.add(index);
      tab.anchor = tab.cursor = index;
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
    tab.cursor ??= rows[0]?.index ?? null;
    tab.anchor ??= tab.cursor;
  }

  /**
   * Arrow keys: moves from the last chosen row and stops at the ends; with `range` (Shift) the
   * selection stretches from the anchor. Returns the index now reached (to scroll to), or `null`.
   */
  step(tabId: string, delta: 1 | -1, range: boolean): number | null {
    const tab = this.#tabs.get(tabId);
    const rows = this.rows(tabId);
    if (!tab || rows.length === 0) return null;
    const at = rows.findIndex((r) => r.index === tab.cursor);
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

  /** `index` belongs to the listing shown now: close an editor when the listing changes. */
  async rename(tabId: string, index: number, name: string): Promise<void> {
    const listing = this.of(tabId).listing;
    const entry = listing?.entries[index];
    // an unchanged name could be answered with `name_exists`
    if (!listing || !entry || entry.name === name) return;
    await this.#list(tabId, (sid) => this.#api.sftpRename(sid, listing.listing, index, name), true);
  }

  /** Deletes the selection; the caller has asked the user. */
  async remove(tabId: string): Promise<void> {
    await this.#onEntries(tabId, undefined, (sid, listing, indices) =>
      this.#api.sftpDelete(sid, listing, indices),
    );
  }

  /** Downloads these entries, or the selection. */
  async download(tabId: string, indices?: number[]): Promise<void> {
    await this.#onEntries(tabId, indices, (sid, listing, chosen) =>
      this.#api.sftpDownload(sid, listing, chosen),
    );
  }

  async upload(tabId: string, kind: UploadKind): Promise<void> {
    const listing = this.of(tabId).listing?.listing;
    if (listing === undefined) return;
    await this.#act(tabId, (sid) => this.#api.sftpUpload(sid, listing, kind));
  }

  async uploadDropped(tabId: string, dropId: number): Promise<void> {
    const listing = this.of(tabId).listing?.listing;
    if (listing === undefined) return;
    await this.#act(tabId, (sid) => this.#api.sftpUploadDropped(sid, listing, dropId));
  }

  async cancel(tabId: string, job: number): Promise<void> {
    await this.#act(tabId, (sid) => this.#api.sftpCancel(sid, job));
  }

  async answer(
    tabId: string,
    job: number,
    question: number,
    answer: OverwriteAnswer,
  ): Promise<void> {
    await this.#act(tabId, (sid) => this.#api.sftpAnswer(sid, job, question, answer));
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
    if (connected === tab.connected) return;
    tab.connected = connected;
    if (connected) {
      if (tab.view.open) void this.#open(tabId, tab);
    } else {
      // Rust dropped the listing; its jobs and the folder stay for the next connection
      tab.latest++;
      tab.stale = false;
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

  /**
   * Reads the shown folder again, keeping any message. While a request runs it waits for that one:
   * a refresh would overtake it, and Rust would drop the navigation the user asked for.
   */
  #refresh(tabId: string, tab: Tab): void {
    const sid = this.#sessionIdOf(tabId);
    if (!sid || !tab.view.open || !tab.connected) return;
    if (tab.view.busy) tab.stale = true;
    else
      void this.#request(
        tabId,
        tab,
        () => this.#api.sftpNavigate(sid, { to: "refresh" }),
        "refresh",
      );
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
    // whatever this one reads is newer than what a waiting refresh was for
    tab.stale = false;
    tab.view.busy = true;
    if (!quiet) tab.view.error = null;
    let again = false;
    try {
      const listing = await call();
      if (this.#tabs.get(tabId) !== tab || request !== tab.latest) return;
      tab.view.listing = listing;
      this.#clearSelection(tab);
    } catch (e) {
      if (this.#tabs.get(tabId) !== tab || request !== tab.latest) return;
      const { code, message } = toApiError(e);
      if (code === "listing_stale" && !quiet) again = true;
      else if (code !== "cancelled" && !(quiet && SESSION_OVER.has(code))) {
        // a refresh never replaces the message of what led to it
        tab.view.error = quiet ? (tab.view.error ?? message) : message;
        // the change may have been made although reading the folder failed
        again = kind === "change";
      }
    }
    tab.view.busy = false;
    if (again || tab.stale) {
      tab.stale = false;
      this.#refresh(tabId, tab);
    }
  }

  /** A command about jobs: it answers no listing. */
  async #act(tabId: string, call: (sid: string) => Promise<unknown>): Promise<void> {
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
      else if (code !== "cancelled") tab.view.error = message;
    }
  }

  /** Runs a job command on `indices`, or on the selection in the order of the rows. */
  async #onEntries(
    tabId: string,
    indices: number[] | undefined,
    call: (sid: string, listing: number, indices: number[]) => Promise<unknown>,
  ): Promise<void> {
    const { listing, selected } = this.of(tabId);
    const chosen =
      indices ??
      this.rows(tabId)
        .map((r) => r.index)
        .filter((i) => selected.has(i));
    if (!listing || chosen.length === 0) return;
    await this.#act(tabId, (sid) => call(sid, listing.listing, chosen));
  }

  #only(tab: Tab, index: number): void {
    this.#clearSelection(tab);
    tab.view.selected.add(index);
    tab.anchor = tab.cursor = index;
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
    tab.cursor = index;
  }

  #clearSelection(tab: Tab): void {
    tab.view.selected.clear();
    tab.anchor = tab.cursor = null;
  }
}
