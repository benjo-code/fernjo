// View state for terminal sessions: one tab per session, the prompt it waits on and the bridge to
// its terminal. Everything about a connection (credentials, host keys, state changes) is decided
// in Rust; this store only mirrors the events. Typed prompt answers go straight to the api and are
// never kept here.
import { toApiError } from "./api";
import { reorder } from "./tabs";
import type {
  Api,
  Prompt,
  PromptAnswer,
  Protocol,
  QuickTarget,
  RdpInputEvent,
  RestorableTab,
  SessionEvent,
  SessionState,
  TargetView,
  TransferJob,
} from "./types";

export interface Tab {
  /** Local key, stable from the click on; the session id only exists once Rust answered. */
  id: string;
  sessionId: string | null;
  /** The connection in the tree; `null` for a quick connect tab (exactly one of the two is set). */
  nodeId: string | null;
  /** The typed target of a quick connect tab; `null` for a tree connection. */
  quick: QuickTarget | null;
  /** Which view the tab gets: a terminal or the remote desktop canvas. */
  protocol: Protocol;
  /**
   * RDP: the effective resolution is fixed, so the desktop does not follow the tab and the canvas
   * scales instead. Read from the connection when the canvas attaches and on every reconnect.
   */
  fixedSize: boolean;
  /**
   * RDP: the clipboard setting of the plan the session really uses is on, from its `rdpSettings`
   * event (never from a separate read of the connection, M11 review #61). Off until that event,
   * so a tab never touches the local clipboard on a guess.
   */
  clipboard: boolean;
  /** RDP: the session's host, from the same event as `clipboard` (for the clipboard marker). */
  host: string | null;
  title: string;
  state: SessionState;
  detail: string | null;
  prompt: { id: number; prompt: Prompt } | null;
  /**
   * Made from the saved tabs of the last run and not connected since. Its session is created with
   * `restoreSession`; the first `reconnect` clears the flag.
   */
  restored: boolean;
  /** Restored tab: connecting needs the vault (the connection has a stored credential). */
  usesVault: boolean;
}

/** What the terminal component hands over: where output goes and how big the terminal is. */
export interface TerminalBridge {
  write(bytes: Uint8Array): void;
  size(): { cols: number; rows: number };
}

/**
 * What the RDP canvas component hands over: where regions are painted, how big the canvas box is
 * (pixels) and what to do with text the remote side copied.
 */
export interface RemoteBridge {
  paint(rect: { x: number; y: number; width: number; height: number }, rgba: Uint8Array): void;
  setDesktop(width: number, height: number): void;
  clipboard(text: string): void;
  size(): { width: number; height: number };
}

/** Bytes before the pixels of a region message: `u16 x, y, width, height`, little endian. */
const REGION_HEADER = 8;

/** Who else follows the sessions (the file panel). Calls come in the order of Rust's events. */
export interface SessionListener {
  job(tabId: string, job: TransferJob): void;
  state(tabId: string, state: SessionState): void;
  /** The tab is gone; nothing about it follows. */
  closed(tabId: string): void;
}

export type Lamp = "live" | "connecting" | "dropped";

const RECONNECTED = "\r\n\x1b[2m— reconnected —\x1b[0m\r\n";

/** Per-tab plumbing that is not view state. */
interface Runtime {
  bridge: TerminalBridge | null;
  remote: RemoteBridge | null;
  /** The last desktop size Rust reported, for a canvas that is mounted again. */
  desktop: { width: number; height: number } | null;
  /** Output that arrived while no terminal was attached. */
  pending: Uint8Array[];
  started: boolean;
  closed: boolean;
  sessionId: string | null;
  /** Set for a restored tab: the session is created with `restoreSession`, not opened. */
  restore: TargetView | null;
}

/** `instanceof ArrayBuffer` would fail across realms (jsdom in tests); the tag does not. */
function isBuffer(e: SessionEvent | ArrayBuffer): e is ArrayBuffer {
  return Object.prototype.toString.call(e) === "[object ArrayBuffer]";
}

export class SessionStore {
  tabs = $state<Tab[]>([]);
  activeId = $state<string | null>(null);
  /** The last failure to start a session; shown by the app, replaced by the next one. */
  error = $state<string | null>(null);
  /**
   * Counts the moments a tab was asked to come to the front (open, activate, next, previous), even
   * when it already was the active one. Closing a tab does not count. The app leaves other views
   * (the vault manager) when it changes.
   */
  revealed = $state(0);
  /** A close that waits for the user's answer (only a running session is worth a question). */
  closeRequest = $state<{ id: string; title: string } | null>(null);
  /**
   * The active remote desktop fills the window (sidebar and tab strip hidden). It ends with the
   * session, with any change of the active tab and with a toggle.
   */
  remoteFullscreen = $state(false);
  /**
   * Counts the calls of `closeAll` that closed something. The open-tabs store reads it to tell a
   * bulk close (reload, unload, a sync join) from a close by the user: only the latter is saved.
   */
  bulkClosed = $state(0);

  #api: Api;
  #nameOf: (nodeId: string) => string;
  #closeOnExit: () => boolean;
  #protocolOf: (nodeId: string) => Protocol;
  #listener: SessionListener | undefined;
  // A plain Map on purpose: plumbing, not view state; effects that call the bridge must not subscribe to it.
  // eslint-disable-next-line svelte/prefer-svelte-reactivity
  #runtime = new Map<string, Runtime>();
  #counter = 0;
  /** Runs when a tab changed state or went away; `reconnectAll` waits on it. */
  // plumbing, not view state
  // eslint-disable-next-line svelte/prefer-svelte-reactivity
  #waiters = new Set<() => void>();
  #reconnectRun = 0;

  constructor(
    api: Api,
    nameOf: (nodeId: string) => string,
    closeOnExit: () => boolean,
    protocolOf: (nodeId: string) => Protocol = () => "ssh",
    listener?: SessionListener,
  ) {
    this.#api = api;
    this.#nameOf = nameOf;
    this.#closeOnExit = closeOnExit;
    this.#protocolOf = protocolOf;
    this.#listener = listener;
  }

  open(nodeId: string, opts: { another?: boolean } = {}): void {
    if (!opts.another) {
      const existing = this.tabs.find((t) => t.nodeId === nodeId);
      if (existing) {
        this.activeId = existing.id;
        this.remoteFullscreen = false;
        this.revealed++;
        return;
      }
    }
    this.#create(nodeId, null, this.#protocolOf(nodeId), this.#nameOf(nodeId));
  }

  /**
   * Opens a tab for a typed target (`[ssh://|rdp://][user@]host[:port]`). Rust parses it; a
   * rejected input comes back to the caller as an `ApiError` and no tab is made. The tab belongs
   * to no tree node, so it never lights a lamp.
   */
  async openQuick(input: string): Promise<void> {
    let target: QuickTarget;
    try {
      target = await this.#api.quickParse(input);
    } catch (e) {
      throw toApiError(e);
    }
    this.#create(
      null,
      target,
      target.protocol,
      target.user ? `${target.user}@${target.host}` : target.host,
    );
  }

  #create(
    nodeId: string | null,
    quick: QuickTarget | null,
    protocol: Protocol,
    name: string,
    restore: { target: TargetView; usesVault: boolean } | null = null,
  ): void {
    const taken = this.tabs.filter((t) => t.nodeId === nodeId).map((t) => t.title);
    let title = name;
    for (let n = 2; taken.includes(title); n++) title = `${name} (${n})`;
    const id = `tab-${++this.#counter}`;
    this.#runtime.set(id, {
      bridge: null,
      remote: null,
      desktop: null,
      pending: [],
      started: false,
      closed: false,
      sessionId: null,
      restore: restore?.target ?? null,
    });
    this.tabs.push({
      id,
      sessionId: null,
      nodeId,
      quick,
      protocol,
      fixedSize: false,
      clipboard: false,
      host: null,
      title,
      // a restored tab waits for the user; Rust sends the reason when its view attaches
      state: restore ? "disconnected" : "connecting",
      detail: null,
      prompt: null,
      restored: restore !== null,
      usesVault: restore?.usesVault ?? false,
    });
    this.activeId = id;
    this.remoteFullscreen = false;
    this.revealed++;
  }

  /**
   * Makes a tab for each saved target of the last run (titles, protocols and credential use come
   * from Rust). Nothing connects: each tab asks Rust to `restoreSession` when its view attaches,
   * and `active` (an index into `tabs`) comes to the front.
   */
  restore(tabs: RestorableTab[], active: number | null): void {
    const ids: string[] = [];
    for (const t of tabs) {
      this.#create(t.target.node ?? null, t.target.quick ?? null, t.protocol, t.title, {
        target: t.target,
        usesVault: t.usesVault,
      });
      ids.push(this.activeId!);
    }
    const front = active === null ? undefined : ids[active];
    this.activeId = front ?? ids[0] ?? this.activeId;
  }

  /**
   * Connects the restored tabs that are still disconnected, in tab order, at most three connecting
   * at a time (a tab that waits for an answer does not count). When one of them uses the vault,
   * `ensureVault` is asked once; if it resolves false nothing connects.
   */
  async reconnectAll(ensureVault: () => Promise<boolean>): Promise<void> {
    const run = ++this.#reconnectRun;
    const pending = this.tabs.filter((t) => t.restored && t.state === "disconnected");
    if (pending.length === 0) return;
    if (pending.some((t) => t.usesVault) && !(await ensureVault())) return;
    const started: Tab[] = [];
    for (const tab of pending) {
      while (started.filter((t) => t.state === "connecting" && t.prompt === null).length >= 3) {
        await new Promise<void>((resolve) => this.#waiters.add(resolve));
        if (run !== this.#reconnectRun) return;
      }
      if (run !== this.#reconnectRun) return;
      if (!this.tabs.includes(tab) || !tab.restored || tab.state !== "disconnected") continue;
      this.reconnect(tab.id);
      started.push(tab);
    }
  }

  /** Restored tabs that are disconnected (the "Reconnect all" button shows while it is above 0). */
  get restoredDisconnected(): number {
    return this.tabs.filter((t) => t.restored && t.state === "disconnected").length;
  }

  #wake(): void {
    const waiters = [...this.#waiters];
    this.#waiters.clear();
    for (const w of waiters) w();
  }

  activate(id: string): void {
    if (!this.tabs.some((t) => t.id === id)) return;
    this.activeId = id;
    this.remoteFullscreen = false;
    this.revealed++;
  }

  /**
   * Enters or leaves full screen for the active remote desktop. Only a connected RDP tab can
   * enter it; leaving always works.
   */
  toggleFullscreen(): void {
    if (this.remoteFullscreen) {
      this.remoteFullscreen = false;
      return;
    }
    const tab = this.tabs.find((t) => t.id === this.activeId);
    if (tab?.protocol === "rdp" && tab.state === "connected") this.remoteFullscreen = true;
  }

  next(): void {
    this.#step(1);
  }

  previous(): void {
    this.#step(-1);
  }

  #step(delta: number): void {
    if (this.tabs.length === 0) return;
    const at = this.tabs.findIndex((t) => t.id === this.activeId);
    const to = (at + delta + this.tabs.length) % this.tabs.length;
    this.activeId = this.tabs[to]!.id;
    this.remoteFullscreen = false;
    this.revealed++;
  }

  /** The one closing rule (× button and shortcut): a connected tab asks first, others close. */
  requestClose(id: string): void {
    const tab = this.tabs.find((t) => t.id === id);
    if (!tab) return;
    if (tab.state === "connected") this.closeRequest = { id: tab.id, title: tab.title };
    else this.close(id);
  }

  confirmClose(): void {
    const request = this.closeRequest;
    this.closeRequest = null;
    if (request) this.close(request.id);
  }

  cancelClose(): void {
    this.closeRequest = null;
  }

  close(id: string): void {
    if (this.closeRequest?.id === id) this.closeRequest = null;
    const at = this.tabs.findIndex((t) => t.id === id);
    if (at < 0) return;
    const rt = this.#runtime.get(id);
    if (rt) {
      rt.closed = true;
      // Without an id the session may still be starting: the open call ends it on arrival.
      if (rt.sessionId) this.#fire(this.#api.closeSession(rt.sessionId));
    }
    this.#runtime.delete(id);
    this.tabs.splice(at, 1);
    this.#listener?.closed(id);
    this.#wake();
    if (this.activeId === id) {
      this.activeId = (this.tabs[at] ?? this.tabs[at - 1])?.id ?? null;
      this.remoteFullscreen = false;
    }
  }

  /** Ends every session (the window is going away or reloading). */
  closeAll(): void {
    if (this.tabs.length > 0) this.bulkClosed++;
    this.#reconnectRun++;
    this.#wake();
    for (const t of [...this.tabs]) this.close(t.id);
  }

  /**
   * Rust ended every session without an event while the app stays up (an update that was about to
   * install and then failed): each tab comes back the way a restored one does, disconnected and
   * with Reconnect. Like `closeAll`, it is not the user's change to the tab list.
   */
  endedByRust(): void {
    const front = this.tabs.findIndex((t) => t.id === this.activeId);
    const tabs: RestorableTab[] = this.tabs.map((t) => ({
      target: t.quick ? { quick: { ...t.quick } } : { node: t.nodeId! },
      protocol: t.protocol,
      title: t.title,
      usesVault: t.usesVault,
    }));
    this.closeAll();
    this.restore(tabs, front < 0 ? null : front);
  }

  reconnect(id: string): void {
    const tab = this.tabs.find((t) => t.id === id);
    const rt = this.#runtime.get(id);
    if (!tab || !rt?.sessionId || tab.state !== "disconnected") return;
    // an RDP session counts pixels where a terminal counts cells
    const { cols, rows } =
      tab.protocol === "rdp"
        ? { cols: rt.remote?.size().width ?? 1280, rows: rt.remote?.size().height ?? 800 }
        : (rt.bridge?.size() ?? { cols: 80, rows: 24 });
    const previous = { state: tab.state, detail: tab.detail, restored: tab.restored };
    tab.restored = false;
    if (tab.protocol === "rdp") this.#loadMode(tab);
    tab.state = "connecting";
    tab.detail = null;
    tab.prompt = null;
    this.#guard(
      tab,
      // The separator is written only once Rust accepted the reconnect.
      this.#api.reconnectSession(rt.sessionId, cols, rows).then(() => {
        if (tab.protocol !== "rdp") this.#emit(rt, new TextEncoder().encode(RECONNECTED));
      }),
      () => {
        // The click raced the state: undo the optimistic change, the next event decides.
        tab.state = previous.state;
        tab.detail = previous.detail;
        tab.restored = previous.restored;
      },
    );
  }

  reorder(fromId: string, beforeId: string | null): void {
    const next = reorder(this.tabs, fromId, beforeId);
    if (next !== this.tabs) this.tabs = next;
  }

  answer(id: string, answer: PromptAnswer): void {
    const tab = this.tabs.find((t) => t.id === id);
    const rt = this.#runtime.get(id);
    if (!tab || !rt?.sessionId || !tab.prompt) return;
    const promptId = tab.prompt.id;
    tab.prompt = null;
    // `answer` is not stored anywhere: it goes to the api and this frame ends.
    this.#guard(tab, this.#api.answerPrompt(rt.sessionId, promptId, answer));
  }

  resume(id: string, skipCredential: boolean): void {
    const tab = this.tabs.find((t) => t.id === id);
    const rt = this.#runtime.get(id);
    if (!tab || !rt?.sessionId || tab.state !== "needsVault") return;
    this.#guard(tab, this.#api.resumeSession(rt.sessionId, skipCredential));
  }

  lampFor(nodeId: string): Lamp | null {
    let lamp: Lamp | null = null;
    for (const t of this.tabs) {
      if (t.nodeId !== nodeId) continue;
      // "needsVault" counts as connecting here (the tab shows a lock icon, the tree a pulsing ring).
      if (t.state === "connected") return "live";
      // a restored tab never connected in this run: no lamp, it is not a lost connection
      if (t.state === "disconnected") {
        if (!t.restored) lamp ??= "dropped";
      } else lamp = "connecting";
    }
    return lamp;
  }

  // --- terminal bridge ---------------------------------------------------------------------

  /** Connects the terminal; the first attach starts the session at the fitted size. */
  attachTerminal(id: string, bridge: TerminalBridge): void {
    const tab = this.tabs.find((t) => t.id === id);
    const rt = this.#runtime.get(id);
    if (!tab || !rt) return;
    rt.bridge = bridge;
    const pending = rt.pending;
    rt.pending = [];
    for (const chunk of pending) bridge.write(chunk);
    if (rt.started) return;
    rt.started = true;
    const { cols, rows } = bridge.size();
    this.#open(tab, rt, id, cols, rows);
  }

  /** Asks Rust for the session; `cols` and `rows` are pixels for an RDP tab. */
  #open(tab: Tab, rt: Runtime, id: string, cols: number, rows: number): void {
    const onEvent = (e: SessionEvent | ArrayBuffer) => this.#onMessage(id, e);
    const opened = rt.restore
      ? this.#api.restoreSession(rt.restore, onEvent, cols, rows)
      : tab.quick
        ? this.#api.openQuickSession(tab.quick, onEvent, cols, rows)
        : this.#api.openSession(tab.nodeId!, onEvent, cols, rows);
    opened.then(
      (sessionId) => {
        if (rt.closed) {
          this.#fire(this.#api.closeSession(sessionId));
          return;
        }
        rt.sessionId = sessionId;
        tab.sessionId = sessionId;
      },
      (e: unknown) => {
        if (rt.closed) return;
        this.error = toApiError(e).message;
        this.close(id);
      },
    );
  }

  /** Connects the RDP canvas; the first attach starts the session at the size of the canvas box. */
  attachRemote(id: string, bridge: RemoteBridge): void {
    const tab = this.tabs.find((t) => t.id === id);
    const rt = this.#runtime.get(id);
    if (!tab || !rt) return;
    rt.remote = bridge;
    if (rt.desktop) bridge.setDesktop(rt.desktop.width, rt.desktop.height);
    if (rt.started) return;
    rt.started = true;
    this.#loadMode(tab);
    const { width, height } = bridge.size();
    this.#open(tab, rt, id, width, height);
  }

  /**
   * Reads whether the connection's effective resolution is fixed (on any failure the tab fits).
   * The clipboard setting is not read here: it comes with the session's `rdpSettings` event.
   */
  #loadMode(tab: Tab): void {
    // a quick connect tab has no connection to read: it fits
    if (tab.nodeId === null) return;
    this.#api
      .getNode(tab.nodeId)
      .then((node) => {
        tab.fixedSize = node.rdpResolution?.effective?.mode === "fixed";
      })
      // a failed read or an unexpected answer leaves the safe defaults
      .catch(() => {});
  }

  /** The canvas component is gone; regions that arrive meanwhile are acknowledged and dropped. */
  detachRemote(id: string): void {
    const rt = this.#runtime.get(id);
    if (rt) rt.remote = null;
  }

  /** The terminal component is gone (for example a remount); output waits for the next one. */
  detachTerminal(id: string): void {
    const rt = this.#runtime.get(id);
    if (rt) rt.bridge = null;
  }

  input(id: string, bytes: Uint8Array): void {
    // Keystrokes belong to a running shell only: while a prompt or the vault is pending (or the
    // tab dropped) Rust has no shell and rejects them anyway, so they are not even sent.
    if (this.tabs.find((t) => t.id === id)?.state !== "connected") return;
    const sessionId = this.#runtime.get(id)?.sessionId;
    if (sessionId) this.#fire(this.#api.sessionInput(sessionId, bytes));
  }

  /** RDP keyboard and mouse input; like terminal input it only goes to a connected session. */
  rdpInput(id: string, events: RdpInputEvent[]): void {
    if (events.length === 0) return;
    if (this.tabs.find((t) => t.id === id)?.state !== "connected") return;
    const sessionId = this.#runtime.get(id)?.sessionId;
    if (sessionId) this.#fire(this.#api.rdpInput(sessionId, events));
  }

  /** Text copied locally, offered to the remote clipboard of a connected RDP session. */
  rdpClipboard(id: string, text: string): void {
    if (this.tabs.find((t) => t.id === id)?.state !== "connected") return;
    const sessionId = this.#runtime.get(id)?.sessionId;
    if (sessionId) this.#fire(this.#api.rdpClipboard(sessionId, text));
  }

  /** Terminal: columns and rows. RDP: the pixel size of the canvas box. */
  resize(id: string, cols: number, rows: number): void {
    if (cols < 1 || rows < 1) return;
    const sessionId = this.#runtime.get(id)?.sessionId;
    if (sessionId) this.#fire(this.#api.sessionResize(sessionId, cols, rows));
  }

  ack(id: string, bytes: number): void {
    const sessionId = this.#runtime.get(id)?.sessionId;
    if (sessionId) this.#fire(this.#api.sessionAck(sessionId, bytes));
  }

  // --- internals ---------------------------------------------------------------------------

  #onMessage(id: string, e: SessionEvent | ArrayBuffer): void {
    const rt = this.#runtime.get(id);
    const tab = this.tabs.find((t) => t.id === id);
    if (!rt || !tab) return;
    if (isBuffer(e)) {
      if (tab.protocol === "rdp") this.#region(rt, id, e);
      else this.#emit(rt, new Uint8Array(e));
    } else if (e.kind === "desktop") {
      rt.desktop = { width: e.width, height: e.height };
      rt.remote?.setDesktop(e.width, e.height);
    } else if (e.kind === "clipboard") {
      rt.remote?.clipboard(e.text);
    } else if (e.kind === "rdpSettings") {
      tab.clipboard = e.clipboard;
      tab.host = e.host;
    } else if (e.kind === "job") {
      this.#listener?.job(id, e.job);
    } else if (e.kind === "state") {
      tab.state = e.state;
      tab.detail = e.detail;
      if (e.state !== "connected" && this.activeId === id) this.remoteFullscreen = false;
      this.#listener?.state(id, e.state);
      if (e.state === "disconnected") {
        tab.prompt = null;
        // Rust decides what a clean end is; the setting only decides whether the tab stays.
        if (e.endedCleanly && this.#closeOnExit()) this.close(id);
      }
    } else {
      tab.prompt = { id: e.id, prompt: e.prompt };
    }
    if (!isBuffer(e)) this.#wake();
  }

  /**
   * One region of the remote desktop: paints it and acknowledges its bytes. A message that does not
   * fit its header, or one that arrives while no canvas is attached, is not painted but still
   * acknowledged, so Rust never waits for credit that will not come back.
   */
  #region(rt: Runtime, id: string, buffer: ArrayBuffer): void {
    if (rt.remote && buffer.byteLength >= REGION_HEADER) {
      const view = new DataView(buffer);
      const rect = {
        x: view.getUint16(0, true),
        y: view.getUint16(2, true),
        width: view.getUint16(4, true),
        height: view.getUint16(6, true),
      };
      if (buffer.byteLength - REGION_HEADER === rect.width * rect.height * 4) {
        rt.remote.paint(rect, new Uint8Array(buffer, REGION_HEADER));
      }
    }
    this.ack(id, buffer.byteLength);
  }

  #emit(rt: Runtime, bytes: Uint8Array): void {
    if (rt.bridge) rt.bridge.write(bytes);
    else rt.pending.push(bytes);
  }

  /**
   * A rejected call on a live session ends the tab as disconnected with the message. Exception:
   * `session_active` only means the call raced the state; Rust's state is authoritative and the
   * next event updates the tab (`onActive` can undo an optimistic change).
   */
  #guard(tab: Tab, p: Promise<unknown>, onActive?: () => void): void {
    p.catch((e: unknown) => {
      if (!this.tabs.some((t) => t.id === tab.id)) return;
      const err = toApiError(e);
      if (err.code === "session_active") {
        onActive?.();
        return;
      }
      tab.state = "disconnected";
      tab.detail = err.message;
      tab.prompt = null;
    });
  }

  /** Fire and forget: the session may already be gone, which is not worth a message. */
  #fire(p: Promise<unknown>): void {
    p.catch(() => {});
  }
}
