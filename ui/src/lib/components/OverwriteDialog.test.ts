import { flushSync, mount, tick, unmount } from "svelte";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { FilesStore } from "../files.svelte";
import { mockApi, remoteEntry, remoteListing, transferJob } from "../testing";
import type { TransferJob } from "../types";
import FilePanel from "./FilePanel.svelte";
import OverwriteDialog from "./OverwriteDialog.svelte";

let mounted: ReturnType<typeof mount>[] = [];
/** The time the dialog sees, in milliseconds. */
let now = 0;

beforeEach(() => {
  now = 0;
  vi.spyOn(performance, "now").mockImplementation(() => now);
});

afterEach(() => {
  vi.restoreAllMocks();
  for (const component of mounted) unmount(component);
  mounted = [];
  document.body.innerHTML = "";
});

const settle = async () => {
  await new Promise((r) => setTimeout(r, 0));
  flushSync();
  await tick();
};

/** The dialog beside the file panel of the connected tab `t`; a tab `u` has no panel. */
async function setup() {
  const mock = mockApi([], {
    sftpOpen: async () => remoteListing([remoteEntry("a.txt")]),
    sftpNavigate: async () => remoteListing([remoteEntry("a.txt")]),
  });
  const files = new FilesStore(mock.api, (tabId) => `sid-${tabId}`);
  files.state("t", "connected");
  files.state("u", "connected");
  files.toggle("t");
  mounted.push(mount(FilePanel, { target: document.body, props: { tabId: "t", files } }));
  mounted.push(
    mount(OverwriteDialog, {
      target: document.body,
      props: { files, titleOf: (tabId: string) => `server-${tabId}` },
    }),
  );
  await settle();
  /** A job event the user has not had time to react to. */
  const sudden = async (id: number, partial: Partial<TransferJob> = {}, tabId = "t") => {
    files.job(tabId, transferJob(id, partial));
    await settle();
  };
  /** A job event, and then the second the user takes to look. */
  const job: typeof sudden = async (...event) => {
    await sudden(...event);
    now += 1000;
  };
  return { ...mock, files, job, sudden };
}

const ask = (id: number, name = "report.pdf", linkTarget = false) =>
  ({
    label: "Upload 3 items",
    state: "running",
    question: { id, name, linkTarget },
  }) satisfies Partial<TransferJob>;

const dialog = () => document.querySelector<HTMLElement>('[role="alertdialog"]');
const text = () => dialog()!.textContent!.replace(/\s+/g, " ").trim();
const heading = () => dialog()!.querySelector("h2")!.textContent?.trim();
const buttons = () => [...dialog()!.querySelectorAll<HTMLButtonElement>("button")];
const button = (label: string) => buttons().find((b) => b.textContent?.trim() === label)!;
const grid = () => document.querySelector<HTMLElement>('[role="grid"]')!;
/** Stands for the terminal: it is outside the file panel. */
function terminal() {
  const element = document.body.appendChild(document.createElement("textarea"));
  element.focus();
  return element;
}

async function click(el: Element, init: MouseEventInit = {}) {
  el.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, ...init }));
  await settle();
}

function press(init: KeyboardEventInit, target: Element = document.activeElement!) {
  const event = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init });
  target.dispatchEvent(event);
  flushSync();
  return event;
}

describe("OverwriteDialog", () => {
  test("is not there without a question", async () => {
    const s = await setup();
    await s.job(1, { state: "running" });
    expect(dialog()).toBeNull();
  });

  test("names the file, the server and the transfer in a modal dialog", async () => {
    const s = await setup();
    await s.job(1, ask(7, "<b>report</b>.pdf"));
    expect(dialog()!.getAttribute("aria-modal")).toBe("true");
    expect(heading()).toBe("“<b>report</b>.pdf” already exists.");
    // server text is shown as it is, never as markup
    expect(dialog()!.querySelector("b")).toBeNull();
    expect(text()).toContain("server-t · Upload 3 items");
    expect(buttons().map((b) => b.textContent?.trim())).toEqual([
      "Replace",
      "Skip",
      "Replace all",
      "Skip all",
      "Cancel transfer",
    ]);
    // it is not part of the panel
    expect(dialog()!.closest("[data-files-panel]")).toBeNull();
  });

  test("warns when a link target is replaced", async () => {
    const s = await setup();
    await s.job(1, ask(1, "report.pdf", true));
    expect(heading()).toBe("“report.pdf” is a link. The file it points to will be replaced.");
  });

  test("sends each answer and goes when the question is gone", async () => {
    const s = await setup();
    const answers = ["replace", "skip", "replaceAll", "skipAll", "cancel"];
    for (const [at] of answers.entries()) {
      await s.job(1, ask(10 + at));
      await click(buttons()[at]!);
    }
    expect(s.calls.sftpAnswer).toEqual(answers.map((a, at) => ["sid-t", 1, 10 + at, a]));

    // the second click of a double click must not answer the next question
    await click(button("Replace"), { detail: 2 });
    expect(s.calls.sftpAnswer).toHaveLength(5);

    await s.job(1, { state: "running" });
    expect(dialog()).toBeNull();
  });

  test("asks one question at a time, the one that has waited longest", async () => {
    const s = await setup();
    await s.job(1, ask(1, "first.txt"), "u");
    await s.job(1, ask(1, "second.txt"), "t");
    expect(document.querySelectorAll('[role="alertdialog"]')).toHaveLength(1);
    expect(heading()).toBe("“first.txt” already exists.");
    expect(text()).toContain("server-u");

    await click(button("Skip"));
    await s.job(1, { state: "running" }, "u");
    expect(heading()).toBe("“second.txt” already exists.");
    await click(button("Replace"));
    expect(s.calls.sftpAnswer).toEqual([
      ["sid-u", 1, 1, "skip"],
      ["sid-t", 1, 1, "replace"],
    ]);
  });

  test("goes with a connection that ends or a tab that closes", async () => {
    const s = await setup();
    await s.job(1, ask(1));
    s.files.state("t", "disconnected");
    await settle();
    expect(dialog()).toBeNull();

    await s.job(1, ask(1), "u");
    s.files.closed("u");
    await settle();
    expect(dialog()).toBeNull();
  });
});

describe("OverwriteDialog and the keyboard", () => {
  test("takes the focus from the terminal without putting it on an answer", async () => {
    const s = await setup();
    const shell = terminal();
    await s.job(1, ask(1));
    // an Enter or a space meant for the shell lands on nothing that answers
    expect(document.activeElement).toBe(dialog());

    // a Tab typed for completion reaches the harmless answer first
    expect(press({ key: "Tab" }).defaultPrevented).toBe(true);
    expect(document.activeElement).toBe(button("Skip"));

    await s.job(1, { state: "running" });
    expect(document.activeElement).toBe(shell);
  });

  test("puts the focus on Skip when it comes from the file panel, and gives it back", async () => {
    const s = await setup();
    grid().focus();
    await s.job(1, ask(1));
    expect(document.activeElement).toBe(button("Skip"));
    await s.job(1, { state: "running" });
    expect(document.activeElement).toBe(grid());
    await s.job(1, ask(2));
    expect(document.activeElement).toBe(button("Skip"));
  });

  test("starts on no answer for a question of another tab or while a field is typed in", async () => {
    const s = await setup();
    grid().focus();
    await s.job(1, ask(1), "u");
    expect(document.activeElement).toBe(dialog());
    await s.job(1, { state: "running" }, "u");

    document.querySelector<HTMLButtonElement>('[aria-label="Type a path"]')!.click();
    await settle();
    expect(document.activeElement?.getAttribute("aria-label")).toBe("Folder path");
    await s.job(1, ask(2));
    expect(document.activeElement).toBe(dialog());
  });

  test("moves the focus to Skip for the question that follows at once", async () => {
    const s = await setup();
    terminal();
    await s.job(1, ask(1));
    button("Replace").focus();
    await s.job(1, ask(2));
    expect(document.activeElement).toBe(button("Skip"));
  });

  test("keeps Tab inside the dialog", async () => {
    const s = await setup();
    terminal();
    await s.job(1, ask(1));
    press({ key: "Tab", shiftKey: true });
    expect(document.activeElement).toBe(button("Cancel transfer"));
    press({ key: "Tab" });
    expect(document.activeElement).toBe(button("Replace"));
    press({ key: "Tab", shiftKey: true });
    expect(document.activeElement).toBe(button("Cancel transfer"));
  });

  test("keys typed for the shell as the question appears answer nothing", async () => {
    const s = await setup();
    terminal();
    await s.sudden(1, ask(1));
    // "complete, complete, ls, run": two Tabs would reach "Replace all"
    for (const key of ["Tab", "Tab", "l", "s", " ", "Tab", "Tab", "Enter"]) {
      now += 300;
      expect(press({ key }).defaultPrevented, key).toBe(true);
    }
    expect(document.activeElement).toBe(dialog());
    // a button that has the focus all the same is not pressed either (Space, Enter)
    await click(button("Replace all"));
    expect(s.calls.sftpAnswer).toEqual([]);

    // after a pause the keys count again
    now += 700;
    press({ key: "Tab" });
    expect(document.activeElement).toBe(button("Skip"));
    expect(press({ key: "Enter" }).defaultPrevented).toBe(false);
    await click(button("Skip"));
    expect(s.calls.sftpAnswer).toEqual([["sid-t", 1, 1, "skip"]]);
  });

  test("a click that was already on its way answers nothing", async () => {
    const s = await setup();
    grid().focus();
    await s.sudden(1, ask(1));
    now += 400;
    await click(button("Replace"), { detail: 1 });
    expect(s.calls.sftpAnswer).toEqual([]);
    now += 400;
    await click(button("Replace"), { detail: 1 });
    expect(s.calls.sftpAnswer).toEqual([["sid-t", 1, 1, "replace"]]);
  });

  test("answers from the file panel by keyboard at once", async () => {
    const s = await setup();
    grid().focus();
    await s.sudden(1, ask(1));
    // the focus is on Skip: Enter presses it (a click without a pointer)
    expect(press({ key: "Enter" }).defaultPrevented).toBe(false);
    await click(button("Skip"));
    expect(s.calls.sftpAnswer).toEqual([["sid-t", 1, 1, "skip"]]);
  });

  /** A press of the pointer; false when the dialog stopped it (it then moves no focus). */
  const pressDown = (el: Element) =>
    el.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true }));

  test("a click that is too early does not leave the focus on its answer", async () => {
    const s = await setup();
    terminal();
    await s.sudden(1, ask(1));
    // a browser moves the focus with the press; a later Enter would press what has it
    expect(pressDown(button("Replace all"))).toBe(false);
    now += 1000;
    // pressed too early, released late: still not an answer
    await click(button("Replace all"), { detail: 1 });
    expect(s.calls.sftpAnswer).toEqual([]);
    expect(pressDown(button("Replace all"))).toBe(true);
    await click(button("Replace all"), { detail: 1 });
    expect(s.calls.sftpAnswer).toEqual([["sid-t", 1, 1, "replaceAll"]]);
  });

  test("from the file panel only Skip can be taken at once", async () => {
    const s = await setup();
    grid().focus();
    await s.sudden(1, ask(1));
    // a Tab that was meant for the panel does not move on to "Replace all"
    expect(press({ key: "Tab" }).defaultPrevented).toBe(true);
    expect(press({ key: "Tab", shiftKey: true }).defaultPrevented).toBe(true);
    expect(document.activeElement).toBe(button("Skip"));
    await click(button("Replace all"));
    await click(button("Replace"));
    expect(s.calls.sftpAnswer).toEqual([]);
  });

  test("a question that takes the place of another waits again", async () => {
    const s = await setup();
    grid().focus();
    await s.job(1, ask(1, "theirs.txt"), "u");
    await s.job(1, ask(1, "mine.txt"), "t");
    button("Replace all").focus();
    // the first one's connection ends, and the second moves up under the pointer
    s.files.state("u", "disconnected");
    await settle();
    expect(heading()).toBe("“mine.txt” already exists.");
    expect(pressDown(button("Replace all"))).toBe(false);
    await click(button("Replace all"), { detail: 1 });
    await click(button("Replace"), { detail: 1 });
    expect(s.calls.sftpAnswer).toEqual([]);
    now += 1000;
    pressDown(button("Replace"));
    await click(button("Replace"), { detail: 1 });
    expect(s.calls.sftpAnswer).toEqual([["sid-t", 1, 1, "replace"]]);
  });

  test("a key held across the question starts the pause again with every repeat", async () => {
    const s = await setup();
    terminal();
    await s.sudden(1, ask(1));
    for (let held = 0; held < 12; held++) {
      now += 100;
      expect(press({ key: "Enter", repeat: true }).defaultPrevented).toBe(true);
    }
    now += 100;
    expect(press({ key: "Tab" }).defaultPrevented).toBe(true);
    expect(document.activeElement).toBe(dialog());
  });

  test("Skip by key at once is only for the panel that was asked at first", async () => {
    const s = await setup();
    grid().focus();
    await s.job(1, ask(1, "mine.txt"), "t");
    await s.job(1, ask(1, "theirs.txt"), "u");
    expect(document.activeElement).toBe(button("Skip"));
    // the first one's connection ends: another tab's question moves up
    s.files.state("t", "disconnected");
    await settle();
    expect(heading()).toBe("“theirs.txt” already exists.");
    expect(press({ key: "Enter" }).defaultPrevented).toBe(true);
    await click(button("Skip"));
    expect(s.calls.sftpAnswer).toEqual([]);
  });

  test("a press that began on another question is not an answer", async () => {
    const s = await setup();
    grid().focus();
    await s.job(1, ask(1, "theirs.txt"), "u");
    await s.job(1, ask(1, "mine.txt"), "t");
    pressDown(button("Replace all"));
    s.files.state("u", "disconnected");
    await settle();
    now += 1000;
    // the button was held all along, and is let go over the new question
    await click(button("Replace all"), { detail: 1 });
    expect(s.calls.sftpAnswer).toEqual([]);
    pressDown(button("Replace all"));
    await click(button("Replace all"), { detail: 1 });
    expect(s.calls.sftpAnswer).toEqual([["sid-t", 1, 1, "replaceAll"]]);
  });

  test("a held space answers nothing", async () => {
    const s = await setup();
    grid().focus();
    await s.job(1, ask(1));
    expect(press({ key: " ", repeat: true }).defaultPrevented).toBe(true);
    expect(press({ key: " " }).defaultPrevented).toBe(false);
  });

  test("ignores Escape and a held Enter", async () => {
    const s = await setup();
    grid().focus();
    await s.job(1, ask(1));
    expect(press({ key: "Escape" }).defaultPrevented).toBe(true);
    await settle();
    expect(s.calls.sftpAnswer).toEqual([]);
    expect(dialog()).not.toBeNull();
    expect(press({ key: "Enter", repeat: true }).defaultPrevented).toBe(true);
    expect(press({ key: "Enter" }).defaultPrevented).toBe(false);
  });

  test("shows the preselected answer, also after a click led here", async () => {
    // :focus-visible alone stays invisible when the focus is moved after a mouse click
    const src = (await import("./OverwriteDialog.svelte?raw")).default;
    const css = src.slice(src.indexOf("<style>"));
    const at = css.indexOf(".answers .btn:focus {");
    expect(at).toBeGreaterThan(-1);
    const rule = css.slice(at, css.indexOf("}", at));
    expect(rule).toMatch(/outline:\s*1px solid var\(--color-focus\)/);
    expect(rule).toMatch(/outline-offset:\s*-1px/);
  });

  test("a click beside it moves the focus nowhere", async () => {
    const s = await setup();
    await s.job(1, ask(1));
    const down = new MouseEvent("mousedown", { bubbles: true, cancelable: true });
    dialog()!.parentElement!.dispatchEvent(down);
    expect(down.defaultPrevented).toBe(true);
  });
});
