import { flushSync, mount, tick, unmount } from "svelte";
import { afterEach, expect, test, vi } from "vitest";
import App from "./App.svelte";
import { LAYOUT_KEY } from "./lib/layout.svelte";
import { conn, mockApi, remoteEntry, remoteListing, transferJob, vaultStatus } from "./lib/testing";
import type { SessionEvent, SessionState } from "./lib/types";

const terminal = vi.hoisted(() => ({ focused: 0 }));

vi.mock("./lib/terminal/controller", () => ({
  TerminalController: class {
    cols = 80;
    rows = 24;
    mount() {}
    setVisible() {}
    fit() {}
    focus() {
      terminal.focused++;
    }
    write() {}
    setOptions() {}
    refreshTheme() {}
    dispose() {}
  },
}));

vi.stubGlobal(
  "ResizeObserver",
  class {
    observe() {}
    disconnect() {}
  },
);

let app: ReturnType<typeof mount> | null = null;

afterEach(() => {
  if (app) unmount(app);
  app = null;
  document.body.innerHTML = "";
  localStorage.clear();
  vi.restoreAllMocks();
});

const settle = async () => {
  await new Promise((r) => setTimeout(r, 0));
  flushSync();
  await tick();
};

async function start() {
  const handlers: ((e: SessionEvent | ArrayBuffer) => void)[] = [];
  const mock = mockApi([conn("web-01"), conn("db-02"), conn("DC01", "rdp")], {
    vaultStatus: async () => vaultStatus({ state: "unlocked" }),
    openSession: async (_node, onEvent) => {
      handlers.push(onEvent);
      return `sid-${handlers.length}`;
    },
    sftpOpen: async () => remoteListing([remoteEntry("index.html")]),
  });
  app = mount(App, { target: document.body, props: { api: mock.api } });
  await settle();
  const open = async (id: string) => {
    [...document.querySelectorAll<HTMLElement>('[role="treeitem"]')]
      .find((el) => el.dataset.nodeId === id)!
      .dispatchEvent(new MouseEvent("dblclick", { bubbles: true, cancelable: true }));
    await settle();
  };
  const state = async (at: number, value: SessionState) => {
    handlers[at]!({
      kind: "state",
      state: value,
      detail: null,
      exitStatus: null,
      endedCleanly: false,
    });
    await settle();
  };
  const emit = async (at: number, event: SessionEvent) => {
    handlers[at]!(event);
    await settle();
  };
  return { ...mock, open, state, emit };
}

const files = () =>
  [...document.querySelectorAll<HTMLButtonElement>("button")].find(
    (b) => b.textContent?.trim() === "Files",
  )!;
const panels = () => document.querySelectorAll("[data-files-panel]");
const splitter = () => document.querySelector<HTMLElement>('[aria-label="Resize the file panel"]');

async function chord(init: KeyboardEventInit = { key: "E", ctrlKey: true, shiftKey: true }) {
  const event = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init });
  document.body.dispatchEvent(event);
  await settle();
  return event;
}

test("the_files_button_opens_the_panel_of_a_connected_ssh_tab_beside_the_terminal", async () => {
  const s = await start();
  await s.open("web-01");
  expect(files().disabled).toBe(true);
  await s.state(0, "connected");
  expect(files().disabled).toBe(false);
  expect(panels()).toHaveLength(0);

  files().click();
  await settle();
  expect(panels()).toHaveLength(1);
  expect(files().getAttribute("aria-pressed")).toBe("true");
  expect(s.calls.sftpOpen).toEqual([["sid-1"]]);
  expect(panels()[0]!.textContent).toContain("index.html");
  // beside the terminal, in the same pane
  const pane = panels()[0]!.closest(".pane")!;
  expect(pane.querySelector(".view")).not.toBeNull();
  expect(splitter()!.getAttribute("aria-orientation")).toBe("vertical");

  files().click();
  await settle();
  expect(panels()).toHaveLength(0);
  expect(splitter()).toBeNull();
});

test("the_shortcut_toggles_the_panel_and_open_is_per_tab", async () => {
  const s = await start();
  await s.open("web-01");
  await s.state(0, "connected");
  expect((await chord()).defaultPrevented).toBe(true);
  expect(panels()).toHaveLength(1);

  await s.open("db-02");
  await s.state(1, "connected");
  // the other tab's panel is closed, and only the tab in front has one in the page
  expect(panels()).toHaveLength(0);
  expect(files().getAttribute("aria-pressed")).toBe("false");
  await s.open("web-01");
  expect(panels()).toHaveLength(1);
  await chord();
  expect(panels()).toHaveLength(0);
});

test("closing_the_panel_with_the_focus_in_it_returns_the_focus_to_the_terminal", async () => {
  const s = await start();
  await s.open("web-01");
  await s.state(0, "connected");
  const grid = () => document.querySelector<HTMLElement>('[role="grid"]')!;
  const press = async (el: Element) => {
    el.dispatchEvent(
      new KeyboardEvent("keydown", {
        key: "E",
        ctrlKey: true,
        shiftKey: true,
        bubbles: true,
        cancelable: true,
      }),
    );
    await settle();
  };

  // from the list
  await chord();
  grid().focus();
  let before = terminal.focused;
  await press(grid());
  expect(panels()).toHaveLength(0);
  expect(terminal.focused).toBe(before + 1);

  // from the panel's context menu, which is not inside the panel's box
  await chord();
  grid().dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
  await settle();
  const item = document.querySelector<HTMLElement>('[role="menuitem"]')!;
  expect(document.activeElement).toBe(item);
  before = terminal.focused;
  await press(item);
  expect(panels()).toHaveLength(0);
  expect(terminal.focused).toBe(before + 1);

  // focus elsewhere stays where it is; opening takes nothing either
  const filter = document.querySelector<HTMLInputElement>("input")!;
  filter.focus();
  before = terminal.focused;
  await press(filter);
  expect(panels()).toHaveLength(1);
  await press(filter);
  expect(panels()).toHaveLength(0);
  expect(terminal.focused).toBe(before);
  expect(document.activeElement).toBe(filter);
});

test("an_rdp_tab_has_no_files", async () => {
  const s = await start();
  await s.open("DC01");
  await s.state(0, "connected");
  expect(files().disabled).toBe(true);
  await chord();
  expect(panels()).toHaveLength(0);
  expect(s.calls.sftpOpen).toEqual([]);
});

test("a_lost_connection_leaves_the_panel_saying_so_and_it_can_still_be_closed", async () => {
  const s = await start();
  await s.open("web-01");
  await s.state(0, "connected");
  await chord();
  await s.state(0, "disconnected");
  expect(panels()[0]!.textContent).toContain("Not connected.");
  expect(files().disabled).toBe(false);
  files().click();
  await settle();
  expect(panels()).toHaveLength(0);
  expect(files().disabled).toBe(true);
});

/** What would make the web view load the page again, and end every session with it. */
const RELOAD_KEYS: KeyboardEventInit[] = [
  { key: "F5" },
  { key: "F5", shiftKey: true },
  { key: "F5", ctrlKey: true },
  { key: "r", ctrlKey: true },
  { key: "R", ctrlKey: true, shiftKey: true },
];

async function pressed(el: Element, init: KeyboardEventInit) {
  const event = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init });
  el.dispatchEvent(event);
  await settle();
  return event.defaultPrevented;
}

async function swallowed(el: Element | null, where: string, keys = RELOAD_KEYS) {
  expect(el, where).not.toBeNull();
  for (const init of keys) {
    expect(await pressed(el!, init), `${where}: ${JSON.stringify(init)}`).toBe(true);
  }
}

test("reload_keys_are_swallowed_in_the_tree_the_rename_field_the_page_and_settings", async () => {
  await start();
  await swallowed(document.body, "body");
  const item = () => document.querySelector<HTMLElement>('[role="treeitem"]');
  await swallowed(item(), "tree");

  item()!.click();
  await settle();
  await pressed(item()!, { key: "F2" });
  const rename = document.querySelector<HTMLInputElement>('[role="treeitem"] input');
  // the editor stops every key from going further
  await swallowed(rename, "rename field");
  expect(rename!.isConnected).toBe(true);
  await pressed(rename!, { key: "Escape" });

  document.querySelector<HTMLButtonElement>('button[aria-label="Settings"]')!.click();
  await settle();
  const dialog = () => document.querySelector('[aria-modal="true"]');
  await swallowed(dialog()!.querySelector("input, select, button"), "Settings");
  expect(dialog()).not.toBeNull();
});

test("reload_keys_in_the_file_list_are_swallowed_and_refresh_it_once", async () => {
  const s = await start();
  await s.open("web-01");
  await s.state(0, "connected");
  await chord();
  const grid = document.querySelector<HTMLElement>('[role="grid"]')!;
  for (const key of [{ key: "F5" }, { key: "r", ctrlKey: true }]) {
    const before = s.calls.sftpNavigate.length;
    await swallowed(grid, "file list", [key]);
    expect(s.calls.sftpNavigate.slice(before)).toEqual([["sid-1", { to: "refresh" }]]);
  }
  await swallowed(grid, "file list");
});

/** Stand-ins for a focused terminal and a focused remote desktop. */
function terminalAndRemoteDesktop() {
  const outside = document.createElement("div");
  outside.innerHTML =
    '<div class="xterm"><textarea></textarea></div>' +
    "<div data-remote-desktop><canvas></canvas></div>";
  document.body.append(outside);
  return { shell: outside.querySelector("textarea")!, desktop: outside.querySelector("canvas")! };
}

test("a_terminal_keeps_the_reload_keys_it_turns_into_input", async () => {
  await start();
  const { shell } = terminalAndRemoteDesktop();
  const typed = RELOAD_KEYS.filter((init) => !(init.ctrlKey && init.shiftKey));
  for (const init of typed) expect(await pressed(shell, init), JSON.stringify(init)).toBe(false);
});

test("ctrl_shift_r_in_a_terminal_is_swallowed_because_xterm_would_let_the_page_reload", async () => {
  await start();
  const { shell } = terminalAndRemoteDesktop();
  await swallowed(shell, "terminal", [{ key: "R", ctrlKey: true, shiftKey: true }]);
});

test("a_remote_desktop_keeps_every_reload_key", async () => {
  await start();
  const { desktop } = terminalAndRemoteDesktop();
  for (const init of RELOAD_KEYS) {
    expect(await pressed(desktop, init), JSON.stringify(init)).toBe(false);
  }
});

test("the_browsers_refresh_key_is_swallowed_everywhere", async () => {
  await start();
  const { shell, desktop } = terminalAndRemoteDesktop();
  const keys = [{ key: "BrowserRefresh" }, { key: "BrowserRefresh", shiftKey: true }];
  // neither the shell nor the remote machine has a use for it, so nothing else would stop it
  for (const el of [document.body, shell, desktop]) await swallowed(el, el.nodeName, keys);
});

/** The web view's own menu offers "Reload", which would end every session. */
test("the_web_views_own_menu_opens_only_over_a_text_field", async () => {
  await start();
  const menuHeldBack = async (el: Element) => {
    const event = new MouseEvent("contextmenu", { bubbles: true, cancelable: true });
    el.dispatchEvent(event);
    await settle();
    return event.defaultPrevented;
  };
  const buttonByLabel = document.querySelector('button[aria-label="Settings"]')!;
  for (const el of [document.body, document.querySelector("main")!, buttonByLabel]) {
    expect(await menuHeldBack(el), el.nodeName).toBe(true);
  }
  const field = document.querySelector<HTMLInputElement>('input[type="text"], input:not([type])')!;
  expect(await menuHeldBack(field)).toBe(false);
});

const COMMAND_R: KeyboardEventInit[] = [
  { key: "r", metaKey: true },
  { key: "R", metaKey: true, shiftKey: true },
];

test("cmd_r_is_swallowed_on_macos_only", async () => {
  await start();
  const { shell, desktop } = terminalAndRemoteDesktop();
  for (const el of [document.body, shell]) {
    for (const init of COMMAND_R) expect(await pressed(el, init)).toBe(false);
  }
  vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
  await swallowed(document.body, "macOS", COMMAND_R);
  await swallowed(shell, "macOS terminal", COMMAND_R);
  for (const init of COMMAND_R) expect(await pressed(desktop, init)).toBe(false);
  // Ctrl+R stays the shell's history search there too
  expect(await pressed(shell, { key: "r", ctrlKey: true })).toBe(false);
});

test("the_vault_view_takes_the_files_with_it", async () => {
  const s = await start();
  await s.open("web-01");
  await s.state(0, "connected");
  await chord();
  document.querySelector<HTMLButtonElement>("button[aria-label^='Vault']")!.click();
  await settle();
  expect(panels()).toHaveLength(0);
  expect(files().disabled).toBe(true);
});

test("the_splitter_resizes_the_panel_and_the_width_is_kept", async () => {
  const s = await start();
  await s.open("web-01");
  await s.state(0, "connected");
  await chord();
  const side = () => panels()[0]!.parentElement!;
  const width = () => parseInt(side().style.width, 10);
  expect(width()).toBe(Math.min(420, window.innerWidth - 300 - 320));
  const before = width();
  // the panel is right of the bar: the arrow to the right makes it narrower
  splitter()!.dispatchEvent(
    new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true, cancelable: true }),
  );
  await settle();
  expect(width()).toBe(before - 16);
  expect(JSON.parse(localStorage.getItem(LAYOUT_KEY)!).filesWidth).toBe(before - 16);
  splitter()!.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
  await settle();
  expect(width()).toBe(before);
});

test("an_overwrite_question_pops_up_also_with_the_panel_closed_and_owns_the_keyboard", async () => {
  const s = await start();
  await s.open("web-01");
  await s.state(0, "connected");
  const question = { id: 1, name: "report.pdf", linkTarget: false };
  await s.emit(0, { kind: "job", job: transferJob(1, { state: "running", question }) });
  expect(panels()).toHaveLength(0);
  const dialog = document.querySelector<HTMLElement>('[role="alertdialog"]')!;
  expect(dialog.textContent).toContain("report.pdf");
  expect(dialog.textContent).toContain("web-01");
  // an app shortcut waits until the question is answered
  await chord();
  expect(panels()).toHaveLength(0);

  // the user takes a moment: an answer given the instant the question appears does not count
  vi.spyOn(performance, "now").mockReturnValue(performance.now() + 1000);
  [...dialog.querySelectorAll("button")].find((b) => b.textContent?.trim() === "Skip")!.click();
  await settle();
  expect(s.calls.sftpAnswer).toEqual([["sid-1", 1, 1, "skip"]]);
  await s.emit(0, { kind: "job", job: transferJob(1, { state: "done" }) });
  expect(document.querySelector('[role="alertdialog"]')).toBeNull();
});
