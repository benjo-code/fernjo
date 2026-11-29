import { flushSync, mount, tick, unmount } from "svelte";
import { afterEach, describe, expect, test } from "vitest";
import { FilesStore } from "../files.svelte";
import { mockApi, remoteEntry, remoteListing, transferJob } from "../testing";
import type { TransferJob } from "../types";
import FilePanel from "./FilePanel.svelte";
import TransferList from "./TransferList.svelte";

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

/** The list of a connected tab `t`, alone or inside its panel. */
async function setup(inPanel = false) {
  let gone: number[] = [];
  const mock = mockApi([], {
    sftpOpen: async () => remoteListing([remoteEntry("a.txt")]),
    sftpNavigate: async () => remoteListing([remoteEntry("a.txt")]),
    sftpClearFinished: async () => gone,
  });
  const files = new FilesStore(mock.api, () => "sid");
  files.state("t", "connected");
  files.toggle("t");
  mounted = mount(inPanel ? FilePanel : TransferList, {
    target: document.body,
    props: { tabId: "t", files },
  });
  await settle();
  const job = async (id: number, partial: Partial<TransferJob> = {}) => {
    files.job("t", transferJob(id, partial));
    await settle();
  };
  return { ...mock, files, job, willClear: (ids: number[]) => (gone = ids) };
}

const item = (id: number) => document.querySelector<HTMLElement>(`[data-job="${id}"]`)!;
const text = (id: number) => item(id).textContent!.replace(/\s+/g, " ").trim();
const progress = (id: number) => item(id).querySelector("progress");
const question = () => document.querySelector<HTMLElement>("[data-question]");
const buttons = (root: ParentNode = document) => [
  ...root.querySelectorAll<HTMLButtonElement>("button"),
];
const button = (label: string, root: ParentNode = document) =>
  buttons(root).find(
    (b) => b.textContent?.trim() === label || b.getAttribute("aria-label") === label,
  );

async function click(el: Element, init: MouseEventInit = {}) {
  el.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, ...init }));
  await settle();
}

const ask = (id: number, partial: Partial<TransferJob> = {}, linkTarget = false) =>
  ({
    state: "running",
    question: { id, name: "report.pdf", linkTarget },
    ...partial,
  }) satisfies Partial<TransferJob>;

describe("TransferList", () => {
  test("shows nothing without jobs", async () => {
    await setup();
    expect(document.body.textContent?.trim()).toBe("");
    expect(buttons()).toEqual([]);
  });

  test("shows progress and cancels", async () => {
    const s = await setup();
    await s.job(1, {
      label: "Upload 3 items",
      state: "running",
      bytesDone: 1536,
      bytesTotal: 4096,
      filesDone: 1,
      filesTotal: 3,
      current: "<b>site</b>.html",
    });
    await s.job(2, { label: "Delete 2 items", op: "delete" });
    expect(text(1)).toContain("Upload 3 items");
    expect(text(1)).toContain("1.5 KB of 4.0 KB");
    // server text is shown as it is, never as markup
    expect(text(1)).toContain("<b>site</b>.html");
    expect(item(1).querySelector("b")).toBeNull();
    expect(progress(1)!.value).toBe(1536);
    expect(progress(1)!.max).toBe(4096);
    expect(progress(1)!.getAttribute("aria-label")).toContain("Upload 3 items");
    expect(text(2)).toContain("Waiting");
    expect(progress(2)).toBeNull();
    expect(button("Clear finished")).toBeUndefined();

    await click(button("Cancel Delete 2 items")!);
    expect(s.calls.sftpCancel).toEqual([["sid", 2]]);

    // a delete counts items
    await s.job(2, { label: "Delete 2 items", op: "delete", state: "running", filesTotal: 12 });
    expect(text(2)).toContain("0 of 12 items");
    expect(progress(2)!.max).toBe(12);
    // before the walk is done there is nothing to measure against
    await s.job(1, { label: "Upload 3 items", state: "running" });
    expect(text(1)).toContain("Preparing…");
    expect(progress(1)!.hasAttribute("value")).toBe(false);

    await s.job(1, { label: "Upload 3 items", state: "done" });
    expect(text(1)).toContain("Done");
    expect(progress(1)).toBeNull();
    expect(button("Cancel Upload 3 items")).toBeUndefined();
  });

  test("asks about overwriting and sends the answer", async () => {
    const s = await setup();
    await s.job(1, ask(7));
    const box = question()!;
    expect(box.getAttribute("role")).toBe("alert");
    expect(box.querySelector("p")!.textContent?.trim()).toBe("“report.pdf” already exists.");
    expect(buttons(box).map((b) => b.textContent?.trim())).toEqual([
      "Replace",
      "Skip",
      "Replace all",
      "Skip all",
      "Cancel",
    ]);
    const answers = ["replace", "skip", "replaceAll", "skipAll", "cancel"];
    for (const [at] of answers.entries()) {
      await s.job(1, ask(10 + at));
      await click(buttons(question()!)[at]!);
    }
    expect(s.calls.sftpAnswer).toEqual(answers.map((a, at) => ["sid", 1, 10 + at, a]));

    // the second click of a double click must not answer the next question
    await click(button("Replace", question()!)!, { detail: 2 });
    expect(s.calls.sftpAnswer).toHaveLength(5);

    await s.job(1, { state: "running" });
    expect(question()).toBeNull();
  });

  test("warns when a link target is replaced", async () => {
    const s = await setup();
    await s.job(1, ask(1, {}, true));
    expect(question()!.querySelector("p")!.textContent?.trim()).toBe(
      "“report.pdf” is a link. The file it points to will be replaced.",
    );
  });

  test("lists the report and clears finished jobs", async () => {
    const s = await setup();
    await s.job(1, { state: "done", report: ["<i>a</i> was skipped", "b: denied"], moreLines: 5 });
    await s.job(2, { state: "failed", error: "The connection was lost.", report: ["c stayed"] });
    await s.job(3, { state: "cancelled" });
    await s.job(4, { state: "done", report: ["d was renamed"] });
    await s.job(5, { state: "running" });

    const details = item(1).querySelector("details")!;
    expect(details.open).toBe(false);
    expect(details.querySelector("summary")!.textContent?.trim()).toBe("Done, 7 problems");
    expect([...details.querySelectorAll("li")].map((li) => li.textContent)).toEqual([
      "<i>a</i> was skipped",
      "b: denied",
    ]);
    expect(details.textContent).toContain("and 5 more");
    expect(item(1).querySelector("i")).toBeNull();

    expect(text(2)).toContain("The connection was lost.");
    expect(item(2).querySelector("summary")!.textContent?.trim()).toBe("1 problem");
    expect(item(2).textContent).not.toContain("more");
    expect(text(3)).toContain("Cancelled");
    expect(item(3).querySelector("details")).toBeNull();
    expect(item(4).querySelector("summary")!.textContent?.trim()).toBe("Done, 1 problem");

    s.willClear([1, 2, 3, 4]);
    await click(button("Clear finished")!);
    expect(s.calls.sftpClearFinished).toEqual([["sid"]]);
    expect(
      [...document.querySelectorAll<HTMLElement>("[data-job]")].map((e) => e.dataset.job),
    ).toEqual(["5"]);
    expect(button("Clear finished")).toBeUndefined();
  });
});

describe("the question in the panel", () => {
  const grid = () => document.querySelector<HTMLElement>('[role="grid"]')!;
  const skip = () => button("Skip", question()!)!;

  test("takes the focus on Skip when the focus is in the panel, also for the next one", async () => {
    const s = await setup(true);
    grid().focus();
    await s.job(1, ask(1));
    expect(document.activeElement).toBe(skip());

    // answered from the keyboard: the focus stays in the panel for the next question
    const replace = button("Replace", question()!)!;
    replace.focus();
    await click(replace);
    expect(document.activeElement).toBe(item(1));
    await s.job(1, { state: "running" });
    await s.job(1, ask(2));
    expect(document.activeElement).toBe(skip());

    // a held Enter does not answer the one that follows
    const held = new KeyboardEvent("keydown", {
      key: "Enter",
      repeat: true,
      bubbles: true,
      cancelable: true,
    });
    skip().dispatchEvent(held);
    expect(held.defaultPrevented).toBe(true);

    // one question right after the other, without a state without one in between
    await click(skip());
    await s.job(1, ask(3));
    expect(document.activeElement).toBe(skip());
  });

  test("leaves the focus outside the panel where it is", async () => {
    const s = await setup(true);
    // stands for the terminal: an Enter meant for the shell must not answer the question
    const outside = document.body.appendChild(document.createElement("textarea"));
    outside.focus();
    await s.job(1, ask(1));
    expect(question()).not.toBeNull();
    expect(document.activeElement).toBe(outside);

    // a click that moves no focus (WebKit does not focus buttons) takes none either
    await click(button("Skip", question()!)!);
    expect(document.activeElement).toBe(outside);
  });

  test("does not take the focus from a field being typed in", async () => {
    const s = await setup(true);
    await click(button("Type a path")!);
    const field = document.querySelector<HTMLInputElement>('[aria-label="Folder path"]')!;
    expect(document.activeElement).toBe(field);
    await s.job(1, ask(1));
    expect(document.activeElement).toBe(field);
  });

  test("jobs stay listed after a disconnect", async () => {
    const s = await setup(true);
    await s.job(1, { state: "failed", error: "The session has ended." });
    s.files.state("t", "disconnected");
    await settle();
    expect(document.body.textContent).toContain("Not connected.");
    expect(text(1)).toContain("The session has ended.");
  });
});
