import { flushSync, mount, tick, unmount } from "svelte";
import { afterEach, describe, expect, test, vi } from "vitest";
import tokens from "../../styles/tokens.css?raw";
import { FilesStore } from "../files.svelte";
import { apiError, mockApi, remoteEntry, remoteListing, transferJob } from "../testing";
import type { Api, RemoteEntry, RemoteListing } from "../types";
import { ROW_HEIGHT } from "./FileList.svelte";
import FilePanel from "./FilePanel.svelte";

/** In server order; shown as: assets, a.txt, b.txt. */
const ENTRIES: RemoteEntry[] = [
  remoteEntry("b.txt", { size: 4198, modified: 0 }),
  remoteEntry("assets", { kind: "folder", size: 4096, modified: null }),
  remoteEntry("a.txt", { size: 12, modified: 1_000_000_000 }),
];

let mounted: ReturnType<typeof mount> | null = null;

afterEach(() => {
  if (mounted) unmount(mounted);
  mounted = null;
  document.body.innerHTML = "";
});

const settle = async () => {
  await new Promise((r) => setTimeout(r, 0));
  flushSync();
  await tick();
};

/** The panel of a connected tab `t`. `entries` and `listing` shape what every read answers. */
async function setup(
  impl: Partial<Api> = {},
  options: { entries?: RemoteEntry[]; listing?: Partial<RemoteListing>; connected?: boolean } = {},
) {
  let reads = 0;
  const next = () =>
    remoteListing(options.entries ?? ENTRIES, {
      path: "/var/www",
      crumbs: ["/", "var", "www"],
      ...options.listing,
      listing: ++reads,
    });
  const mock = mockApi([], {
    sftpOpen: async () => next(),
    sftpNavigate: async () => next(),
    sftpNewFolder: async () => next(),
    sftpRename: async () => next(),
    ...impl,
  });
  const files = new FilesStore(mock.api, () => "sid");
  if (options.connected !== false) files.state("t", "connected");
  files.toggle("t");
  mounted = mount(FilePanel, { target: document.body, props: { tabId: "t", files, mac: false } });
  await settle();
  return { ...mock, files };
}

const panel = () => document.querySelector<HTMLElement>('[data-files-panel="t"]')!;
const grid = () => document.querySelector<HTMLElement>('[role="grid"]')!;
const rows = () => [...grid().querySelectorAll<HTMLElement>("[data-index]")];
const names = () => rows().map((r) => r.querySelector(".name")?.textContent);
const row = (name: string) => rows().find((r) => r.querySelector(".name")?.textContent === name)!;
const button = (label: string) =>
  [...document.querySelectorAll<HTMLButtonElement>("button")].find(
    (b) => b.textContent?.trim() === label || b.getAttribute("aria-label") === label,
  )!;
const confirm = () => document.querySelector<HTMLElement>('[role="alertdialog"]');
const dialog = () => document.querySelector<HTMLElement>('[role="dialog"]');
const field = () => dialog()!.querySelector<HTMLInputElement>("input")!;
const menu = () => document.querySelector<HTMLElement>('[role="menu"]');
const menuLabels = () =>
  [...menu()!.querySelectorAll('[role="menuitem"] .label')].map((e) => e.textContent);
const menuItem = (label: string) =>
  [...menu()!.querySelectorAll<HTMLElement>('[role="menuitem"]')].find(
    (e) => e.querySelector(".label")?.textContent === label,
  )!;

async function click(el: Element, init: MouseEventInit = {}) {
  el.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, ...init }));
  await settle();
}
async function doubleClick(el: Element) {
  await click(el);
  el.dispatchEvent(new MouseEvent("dblclick", { bubbles: true, cancelable: true }));
  await settle();
}
async function press(key: string, init: KeyboardEventInit = {}, el: Element = grid()) {
  const event = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...init });
  el.dispatchEvent(event);
  await settle();
  return event;
}
async function rightClick(el: Element) {
  el.dispatchEvent(
    new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 5, clientY: 5 }),
  );
  await settle();
}
async function type(input: HTMLInputElement, value: string) {
  input.value = value;
  input.dispatchEvent(new Event("input", { bubbles: true }));
  await settle();
}
async function submit() {
  dialog()!
    .querySelector("form")!
    .dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
  await settle();
}

/**
 * jsdom lays nothing out: every element is made 900 px wide, remembers how far it was scrolled,
 * and reports its size changes only when the test says so.
 */
function layout() {
  const scrolled = new WeakMap<Element, number>();
  const resized: (() => void)[] = [];
  Object.defineProperty(HTMLElement.prototype, "scrollWidth", {
    configurable: true,
    get: () => 900,
  });
  Object.defineProperty(HTMLElement.prototype, "scrollLeft", {
    configurable: true,
    get(this: Element) {
      return scrolled.get(this) ?? 0;
    },
    set(this: Element, left: number) {
      scrolled.set(this, left);
    },
  });
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(on: () => void) {
        resized.push(on);
      }
      observe() {}
      disconnect() {}
    },
  );
  return {
    resize: () => resized.forEach((on) => on()),
    restore: () => {
      delete (HTMLElement.prototype as { scrollWidth?: number }).scrollWidth;
      delete (HTMLElement.prototype as { scrollLeft?: number }).scrollLeft;
      vi.unstubAllGlobals();
    },
  };
}

describe("FilePanel", () => {
  test("a long path is scrolled to the folder that is shown, also after a resize", async () => {
    const page = layout();
    try {
      await setup();
      const nav = () => panel().querySelector<HTMLElement>("nav")!;
      expect(nav().scrollLeft).toBe(900);
      // another folder
      nav().scrollLeft = 0;
      button("Refresh").click();
      await settle();
      expect(nav().scrollLeft).toBe(900);
      // the panel got narrower
      nav().scrollLeft = 0;
      page.resize();
      expect(nav().scrollLeft).toBe(900);
    } finally {
      page.restore();
    }
  });

  test("shows the path and entries", async () => {
    await setup();
    expect(panel()).not.toBeNull();
    const crumbs = [...panel().querySelectorAll("nav [data-crumb]")].map((c) => c.textContent);
    expect(crumbs.map((c) => c?.trim())).toEqual(["/", "var", "www"]);
    // folders first, then by name
    expect(names()).toEqual(["assets", "a.txt", "b.txt"]);
    expect(row("b.txt").textContent).toContain("4.1 KB");
    expect(row("a.txt").textContent).toContain("12 B");
    expect(row("a.txt").textContent).toContain("2001-09-09");
    // a folder shows no size
    expect(row("assets").textContent).not.toContain("KB");
    expect(row("assets").querySelector('[aria-label="Folder"]')).not.toBeNull();
    expect(panel().textContent).toContain("Drop files here to upload");
    expect(panel().textContent).not.toContain("Not connected.");
    expect(button("Download").disabled).toBe(true);
  });

  test("the headers sort", async () => {
    await setup();
    const header = (label: string) =>
      [...grid().querySelectorAll<HTMLElement>('[role="columnheader"]')].find((h) =>
        h.textContent?.includes(label),
      )!;
    expect(header("Name").getAttribute("aria-sort")).toBe("ascending");
    await click(header("Size").querySelector("button")!);
    expect(names()).toEqual(["assets", "a.txt", "b.txt"]);
    await click(header("Size").querySelector("button")!);
    expect(names()).toEqual(["assets", "b.txt", "a.txt"]);
    expect(header("Size").getAttribute("aria-sort")).toBe("descending");
    expect(header("Name").getAttribute("aria-sort")).toBeNull();
  });

  test("double click opens a folder and downloads a file", async () => {
    const s = await setup();
    await doubleClick(row("assets"));
    expect(s.calls.sftpNavigate).toEqual([["sid", { to: "entry", listing: 1, index: 1 }]]);
    expect(s.calls.sftpDownload).toEqual([]);
    await doubleClick(row("a.txt"));
    expect(s.calls.sftpDownload).toEqual([["sid", 2, [2]]]);
    expect(s.calls.sftpNavigate).toHaveLength(1);
  });

  test("click, ctrl and shift select; Download takes the selection", async () => {
    const s = await setup();
    await click(row("assets"));
    await click(row("b.txt"), { shiftKey: true });
    expect(rows().map((r) => r.getAttribute("aria-selected"))).toEqual(["true", "true", "true"]);
    await click(row("a.txt"), { ctrlKey: true });
    expect(rows().map((r) => r.getAttribute("aria-selected"))).toEqual(["true", "false", "true"]);
    expect(button("Download").disabled).toBe(false);
    await click(button("Download"));
    expect(s.calls.sftpDownload).toEqual([["sid", 1, [1, 0]]]);
  });

  test("keys navigate, rename and delete after confirmation", async () => {
    const s = await setup();
    await press("ArrowDown");
    expect(row("assets").getAttribute("aria-selected")).toBe("true");
    expect(grid().getAttribute("aria-activedescendant")).toBe(row("assets").id);
    await press("ArrowDown", { shiftKey: true });
    expect(rows().filter((r) => r.getAttribute("aria-selected") === "true")).toHaveLength(2);
    await press("ArrowUp");
    await press("Enter");
    expect(s.calls.sftpNavigate.at(-1)).toEqual(["sid", { to: "entry", listing: 1, index: 1 }]);
    await press("Backspace");
    expect(s.calls.sftpNavigate.at(-1)).toEqual(["sid", { to: "up" }]);
    expect((await press("F5")).defaultPrevented).toBe(true);
    expect(s.calls.sftpNavigate.at(-1)).toEqual(["sid", { to: "refresh" }]);

    await press("a", { ctrlKey: true });
    expect(rows().filter((r) => r.getAttribute("aria-selected") === "true")).toHaveLength(3);
    // F2 renames one entry only
    await press("F2");
    expect(dialog()).toBeNull();

    await click(row("a.txt"));
    await press("F2");
    expect(dialog()!.getAttribute("aria-modal")).toBe("true");
    expect(field().value).toBe("a.txt");
    expect(field().getAttribute("autocomplete")).toBe("off");
    expect(document.activeElement).toBe(field());
    await type(field(), "c.txt");
    await submit();
    expect(s.calls.sftpRename).toEqual([["sid", 4, 2, "c.txt"]]);
    expect(dialog()).toBeNull();

    await click(row("b.txt"));
    await press("Delete");
    expect(s.calls.sftpDelete).toEqual([]);
    await click(button("Delete"));
    expect(s.calls.sftpDelete).toEqual([["sid", 5, [0]]]);
    expect(confirm()).toBeNull();
  });

  test("plain app chords are left to the window", async () => {
    await setup();
    for (const init of [
      { key: "E", ctrlKey: true, shiftKey: true },
      { key: "Tab", ctrlKey: true },
      { key: "k", metaKey: true },
    ]) {
      expect((await press(init.key, init)).defaultPrevented).toBe(false);
    }
  });

  test("an unchanged name is not sent, Escape cancels", async () => {
    const s = await setup();
    await click(row("a.txt"));
    await press("F2");
    await submit();
    expect(dialog()).toBeNull();
    expect(s.calls.sftpRename).toEqual([]);
    await press("F2");
    await type(field(), "other");
    await press("Escape", {}, field());
    expect(dialog()).toBeNull();
    expect(s.calls.sftpRename).toEqual([]);
  });

  test("delete asks and names what goes", async () => {
    const s = await setup();
    await click(row("assets"));
    await press("Delete");
    expect(confirm()!.textContent).toContain("Delete “assets”?");
    expect(confirm()!.textContent).toContain(
      "Folders are deleted with everything inside. This cannot be undone.",
    );
    await click(button("Cancel"));
    expect(confirm()).toBeNull();
    await press("a", { ctrlKey: true });
    await press("Delete");
    expect(confirm()!.textContent).toContain("Delete 3 items?");
    await press("Escape", {}, button("Cancel"));
    expect(confirm()).toBeNull();
    expect(s.calls.sftpDelete).toEqual([]);
  });

  test("new folder sends the typed name", async () => {
    const s = await setup();
    await click(button("New folder"));
    expect(dialog()!.textContent).toContain("New folder");
    // nothing typed: nothing to create
    await submit();
    expect(dialog()).not.toBeNull();
    expect(s.calls.sftpNewFolder).toEqual([]);
    await type(field(), " logs ");
    await submit();
    expect(s.calls.sftpNewFolder).toEqual([["sid", 1, " logs "]]);
    expect(dialog()).toBeNull();
  });

  test("says when only part of a folder is shown", async () => {
    await setup({}, { listing: { truncated: true, leftOut: 2 } });
    expect(panel().textContent).toContain("Only the first 10 000 entries are shown.");
    expect(panel().textContent).toContain(
      "2 entries with names that cannot be used are not shown.",
    );
  });

  test("says not connected", async () => {
    const s = await setup({}, { connected: false });
    expect(panel().textContent).toContain("Not connected.");
    expect(grid()).toBeNull();
    expect(panel().textContent).not.toContain("Drop files here to upload");
    for (const label of ["Up", "Refresh", "Upload…", "Download", "New folder"]) {
      expect(button(label).disabled, label).toBe(true);
    }
    expect(s.calls.sftpOpen).toEqual([]);
  });

  test("a lost connection replaces the list it had", async () => {
    const s = await setup();
    s.files.state("t", "disconnected");
    await settle();
    expect(panel().textContent).toContain("Not connected.");
    expect(grid()).toBeNull();
  });

  test("an empty folder says so and still takes keys", async () => {
    const s = await setup({}, { entries: [] });
    expect(grid().textContent).toContain("This folder is empty.");
    await press("Backspace");
    expect(s.calls.sftpNavigate).toEqual([["sid", { to: "up" }]]);
  });

  test("a failed action shows its sentence and the list keeps its rows", async () => {
    await setup({
      sftpNavigate: async () => {
        throw apiError("sftp_failed", "Permission denied. Open another folder.");
      },
    });
    await doubleClick(row("assets"));
    expect(panel().querySelector('[role="alert"]')!.textContent).toContain(
      "Permission denied. Open another folder.",
    );
    expect(names()).toEqual(["assets", "a.txt", "b.txt"]);
  });

  test("Up, Refresh and the breadcrumb navigate", async () => {
    const s = await setup();
    await click(button("Up"));
    await click(button("Refresh"));
    await click(button("var"));
    expect(s.calls.sftpNavigate.map((c) => c[1])).toEqual([
      { to: "up" },
      { to: "refresh" },
      { to: "crumb", listing: 3, index: 1 },
    ]);
  });

  test("a typed path goes on Enter and is left with Escape", async () => {
    const s = await setup();
    const input = () => panel().querySelector<HTMLInputElement>('input[aria-label="Folder path"]');
    expect(input()).toBeNull();
    await click(button("Type a path"));
    expect(input()!.value).toBe("/var/www");
    expect(input()!.getAttribute("autocomplete")).toBe("off");
    expect(document.activeElement).toBe(input());
    await type(input()!, "/etc");
    await press("Escape", {}, input()!);
    expect(input()).toBeNull();
    expect(s.calls.sftpNavigate).toEqual([]);
    // the keyboard goes on in the list
    expect(document.activeElement).toBe(grid());

    // the folder shown (the last step) is the other way in
    await click(button("www"));
    await type(input()!, "/etc");
    await press("Enter", {}, input()!);
    expect(input()).toBeNull();
    expect(s.calls.sftpNavigate).toEqual([["sid", { to: "path", text: "/etc" }]]);
    expect(document.activeElement).toBe(grid());
  });

  test("a path being typed is dropped when the connection goes", async () => {
    const s = await setup();
    await click(button("Type a path"));
    s.files.state("t", "disconnected");
    await settle();
    s.files.state("t", "connected");
    await settle();
    expect(panel().querySelector('input[aria-label="Folder path"]')).toBeNull();
    expect(grid()).not.toBeNull();
  });

  test("Upload offers files and folder", async () => {
    const s = await setup();
    await click(button("Upload…"));
    expect(menuLabels()).toEqual(["Upload files…", "Upload folder…"]);
    await click(menuItem("Upload folder…"));
    expect(menu()).toBeNull();
    await click(button("Upload…"));
    await click(menuItem("Upload files…"));
    expect(s.calls.sftpUpload).toEqual([
      ["sid", 1, "folder"],
      ["sid", 1, "files"],
    ]);
  });

  test("the context menu acts on the row it was opened on", async () => {
    const s = await setup();
    await click(row("assets"));
    await rightClick(row("a.txt"));
    // a right click outside the selection selects that row
    expect(row("a.txt").getAttribute("aria-selected")).toBe("true");
    expect(row("assets").getAttribute("aria-selected")).toBe("false");
    expect(menuLabels()).toEqual(["Open", "Download", "Rename", "Delete", "New folder", "Refresh"]);
    await click(menuItem("Open"));
    expect(s.calls.sftpDownload).toEqual([["sid", 1, [2]]]);

    await rightClick(row("a.txt"));
    await click(menuItem("Rename"));
    expect(field().value).toBe("a.txt");
    await press("Escape", {}, field());

    // a right click inside a selection keeps it
    await press("a", { ctrlKey: true });
    await rightClick(row("b.txt"));
    expect(menuLabels()).toEqual(["Download", "Delete", "New folder", "Refresh"]);
    await click(menuItem("Delete"));
    expect(confirm()!.textContent).toContain("Delete 3 items?");
    await click(button("Cancel"));

    // below the rows
    await rightClick(grid());
    expect(menuLabels()).toEqual(["New folder", "Refresh"]);
  });

  test("the menu key opens the menu for the keyboard's row", async () => {
    await setup();
    await press("ArrowDown");
    await press("F10", { shiftKey: true });
    expect(menuLabels()).toContain("Rename");
  });

  test("a finished job during an open rename dialog does not invalidate it", async () => {
    const s = await setup();
    await click(row("a.txt"));
    await press("F2");
    await type(field(), "c.txt");
    s.files.job("t", transferJob(1, { state: "done" }));
    await settle();
    expect(s.calls.sftpNavigate).toEqual([]);
    expect(dialog()).not.toBeNull();
    await submit();
    // the captured listing is still the shown one; the rename's answer covers the owed refresh
    expect(s.calls.sftpRename).toEqual([["sid", 1, 2, "c.txt"]]);
    expect(s.calls.sftpNavigate).toEqual([]);
  });

  test("every way out of a dialog or menu lets the owed refresh run", async () => {
    const s = await setup();
    const ways: [string, () => Promise<unknown>, () => Promise<unknown>][] = [
      [
        "rename, Escape",
        async () => (await click(row("a.txt")), press("F2")),
        () => press("Escape", {}, field()),
      ],
      ["new folder, Cancel", () => click(button("New folder")), () => click(button("Cancel"))],
      [
        "delete, Cancel",
        async () => (await click(row("a.txt")), press("Delete")),
        () => click(button("Cancel")),
      ],
      [
        "delete, confirm",
        async () => (await click(row("a.txt")), press("Delete")),
        () => click(button("Delete")),
      ],
      ["context menu, Escape", () => rightClick(row("a.txt")), () => press("Escape", {}, menu()!)],
      ["upload menu, Escape", () => click(button("Upload…")), () => press("Escape", {}, menu()!)],
    ];
    let job = 0;
    for (const [name, enter, leave] of ways) {
      await enter();
      const before = s.calls.sftpNavigate.length;
      s.files.job("t", transferJob(++job, { state: "done" }));
      await settle();
      expect(s.calls.sftpNavigate.length, name).toBe(before);
      await leave();
      await settle();
      expect(s.calls.sftpNavigate.length, name).toBe(before + 1);
    }
  });

  test("a panel that goes away releases its hold", async () => {
    const s = await setup();
    await click(button("New folder"));
    s.files.job("t", transferJob(1, { state: "done" }));
    await settle();
    expect(s.calls.sftpNavigate).toEqual([]);
    // what a tab switch does
    unmount(mounted!);
    mounted = null;
    await settle();
    expect(s.calls.sftpNavigate).toEqual([["sid", { to: "refresh" }]]);
  });

  test("a new listing or a lost connection closes the dialog and the menu", async () => {
    const s = await setup();
    const cases: [string, () => Promise<unknown>, () => unknown][] = [
      ["rename", async () => (await click(row("a.txt")), press("F2")), dialog],
      ["new folder", () => click(button("New folder")), dialog],
      ["delete", async () => (await click(row("a.txt")), press("Delete")), confirm],
      ["context menu", () => rightClick(row("a.txt")), menu],
      ["upload menu", () => click(button("Upload…")), menu],
    ];
    for (const [name, enter, shown] of cases) {
      await enter();
      expect(shown(), name).not.toBeNull();
      // a navigation that was on its way arrives
      await s.files.go("t", { to: "up" });
      await settle();
      expect(shown(), name).toBeNull();
    }
    for (const [name, enter, shown] of cases) {
      s.files.state("t", "connected");
      await settle();
      await enter();
      s.files.state("t", "disconnected");
      await settle();
      expect(shown(), name).toBeNull();
    }
    expect(s.calls.sftpRename).toEqual([]);
    expect(s.calls.sftpDelete).toEqual([]);
  });

  test("a huge folder renders only the rows in view and the keyboard moves through it", async () => {
    const many = Array.from({ length: 10_000 }, (_, i) =>
      remoteEntry(`file-${String(i).padStart(5, "0")}`),
    );
    const s = await setup({}, { entries: many });
    expect(grid().getAttribute("aria-rowcount")).toBe("10001");
    expect(rows().length).toBeLessThan(120);
    expect(names()[0]).toBe("file-00000");
    for (let i = 0; i < 100; i++) {
      grid().dispatchEvent(
        new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true, cancelable: true }),
      );
    }
    await settle();
    const active = document.getElementById(grid().getAttribute("aria-activedescendant")!);
    expect(active?.querySelector(".name")?.textContent).toBe("file-00099");
    expect(active?.getAttribute("aria-rowindex")).toBe("101");
    expect(rows().length).toBeLessThan(120);
    await press("a", { ctrlKey: true });
    expect(s.files.of("t").selected.size).toBe(10_000);
  });

  test("F5 in the panel refreshes instead of reloading the app", async () => {
    const s = await setup();
    const refreshes = () => s.calls.sftpNavigate.length;
    for (const el of [grid(), button("New folder"), button("var")]) {
      const before = refreshes();
      expect((await press("F5", {}, el)).defaultPrevented).toBe(true);
      expect(refreshes()).toBe(before + 1);
    }
    expect(s.calls.sftpNavigate.every((c) => (c[1] as { to: string }).to === "refresh")).toBe(true);
    // with a modifier it would reload too (Ctrl+F5): swallowed, nothing more
    for (const init of [{ ctrlKey: true }, { metaKey: true }, { shiftKey: true, ctrlKey: true }]) {
      expect((await press("F5", init)).defaultPrevented).toBe(true);
    }
    expect(refreshes()).toBe(3);
  });

  test("F5 on the panel's menus refreshes and closes them", async () => {
    const s = await setup();
    for (const enter of [() => rightClick(row("a.txt")), () => click(button("Upload…"))]) {
      await enter();
      const before = s.calls.sftpNavigate.length;
      const item = menu()!.querySelector('[role="menuitem"]')!;
      expect((await press("F5", {}, item)).defaultPrevented).toBe(true);
      expect(s.calls.sftpNavigate.length).toBe(before + 1);
      expect(s.calls.sftpNavigate.at(-1)![1]).toEqual({ to: "refresh" });
      expect(menu()).toBeNull();
    }
  });

  test("F5 is swallowed while a dialog is open", async () => {
    const s = await setup();
    const cases: [string, () => Promise<unknown>, () => Element, () => unknown][] = [
      ["rename", async () => (await click(row("a.txt")), press("F2")), field, dialog],
      ["new folder", () => click(button("New folder")), field, dialog],
      [
        "delete",
        async () => (await click(row("a.txt")), press("Delete")),
        () => button("Cancel"),
        confirm,
      ],
    ];
    for (const [name, enter, target, shown] of cases) {
      await enter();
      for (const el of [target(), document.body, grid()]) {
        expect((await press("F5", {}, el)).defaultPrevented, name).toBe(true);
      }
      expect(shown(), name).not.toBeNull();
      await press("Escape", {}, target());
    }
    expect(s.calls.sftpNavigate).toEqual([]);
  });

  test("F5 elsewhere is swallowed; the terminal and a remote desktop keep it", async () => {
    const s = await setup();
    const outside = document.createElement("div");
    outside.innerHTML =
      '<input id="filter" /><div class="xterm"><textarea></textarea></div>' +
      "<div data-remote-desktop><canvas></canvas></div>";
    document.body.append(outside);
    for (const el of [document.body, outside.querySelector("#filter")!]) {
      expect((await press("F5", {}, el)).defaultPrevented).toBe(true);
    }
    for (const el of [outside.querySelector("textarea")!, outside.querySelector("canvas")!]) {
      expect((await press("F5", {}, el)).defaultPrevented).toBe(false);
    }
    expect(s.calls.sftpNavigate).toEqual([]);
  });

  test("F5 on a panel that is not connected is swallowed", async () => {
    const s = await setup({}, { connected: false });
    expect((await press("F5", {}, panel())).defaultPrevented).toBe(true);
    expect((await press("F5", {}, document.body)).defaultPrevented).toBe(true);
    expect(s.calls.sftpNavigate).toEqual([]);
  });

  test("Ctrl+R and Cmd+R in the list refresh it", async () => {
    const s = await setup();
    const event = await press("r", { ctrlKey: true });
    expect(event.defaultPrevented).toBe(true);
    expect(s.calls.sftpNavigate).toEqual([["sid", { to: "refresh" }]]);
    // other chords with R are not the list's
    for (const init of [
      { ctrlKey: true, shiftKey: true },
      { ctrlKey: true, altKey: true },
      { metaKey: true },
      {},
    ]) {
      await press("r", init);
    }
    expect(s.calls.sftpNavigate).toHaveLength(1);

    unmount(mounted!);
    mounted = mount(FilePanel, {
      target: document.body,
      props: { tabId: "t", files: s.files, mac: true },
    });
    await settle();
    expect((await press("r", { metaKey: true })).defaultPrevented).toBe(true);
    expect(s.calls.sftpNavigate).toHaveLength(2);
    await press("r", { ctrlKey: true });
    expect(s.calls.sftpNavigate).toHaveLength(2);
  });

  test("a held Enter asks for one dialog only", async () => {
    const s = await setup();
    await click(row("a.txt"));
    const held = await press("Enter", { repeat: true });
    expect(held.defaultPrevented).toBe(true);
    expect(s.calls.sftpDownload).toEqual([]);
    await press("Enter");
    await press("Enter", { repeat: true });
    expect(s.calls.sftpDownload).toEqual([["sid", 1, [2]]]);
    // nor does it walk into one folder after the other
    await click(row("assets"));
    await press("Enter", { repeat: true });
    expect(s.calls.sftpNavigate).toEqual([]);
  });

  test("without a panel F5 is left alone", async () => {
    await setup();
    unmount(mounted!);
    mounted = null;
    expect((await press("F5", {}, document.body)).defaultPrevented).toBe(false);
  });

  test("a click beside a dialog leaves the focus in it", async () => {
    await setup();
    const down = (el: Element) => {
      const e = new MouseEvent("mousedown", { bubbles: true, cancelable: true });
      el.dispatchEvent(e);
      return e.defaultPrevented;
    };
    await click(button("New folder"));
    expect(down(dialog()!.parentElement!)).toBe(true);
    // inside, the mouse works as usual (placing the caret, selecting text)
    expect(down(field())).toBe(false);
    await press("Escape", {}, field());
    await click(row("a.txt"));
    await press("Delete");
    expect(down(confirm()!.parentElement!)).toBe(true);
    expect(down(button("Cancel"))).toBe(false);
  });

  test("a refresh between the clicks of a double click does not retarget it", async () => {
    const s = await setup();
    for (const name of ["assets", "a.txt"]) {
      await click(row(name), { detail: 1 });
      await s.files.go("t", { to: "refresh" });
      await settle();
      await click(row(name), { detail: 2 });
      row(name).dispatchEvent(new MouseEvent("dblclick", { bubbles: true, cancelable: true }));
      await settle();
    }
    expect(s.calls.sftpNavigate.map((c) => (c[1] as { to: string }).to)).toEqual([
      "refresh",
      "refresh",
    ]);
    expect(s.calls.sftpDownload).toEqual([]);
    // the next double click, on one listing, works
    await click(row("a.txt"), { detail: 1 });
    await click(row("a.txt"), { detail: 2 });
    row("a.txt").dispatchEvent(new MouseEvent("dblclick", { bubbles: true, cancelable: true }));
    await settle();
    expect(s.calls.sftpDownload).toEqual([["sid", 3, [2]]]);
  });

  test("a double click that ends on another row does nothing", async () => {
    const s = await setup();
    await click(row("assets"), { detail: 1 });
    await click(row("a.txt"), { detail: 2 });
    row("a.txt").dispatchEvent(new MouseEvent("dblclick", { bubbles: true, cancelable: true }));
    await settle();
    expect(s.calls.sftpDownload).toEqual([]);
    expect(s.calls.sftpNavigate).toEqual([]);
  });

  test("the row height is the one of the tree rows", () => {
    expect(tokens).toContain(`--row-height-tree: ${ROW_HEIGHT}px;`);
  });
});
