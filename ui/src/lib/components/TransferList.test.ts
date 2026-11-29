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

  test("says that a job waits for an answer; the question itself is asked elsewhere", async () => {
    const s = await setup();
    await s.job(1, {
      state: "running",
      question: { id: 7, name: "report.pdf", linkTarget: false },
    });
    expect(text(1)).toContain("Waiting for your answer");
    expect(text(1)).not.toContain("report.pdf");
    expect(buttons(item(1)).map((b) => b.getAttribute("aria-label"))).toEqual(["Cancel Upload 1"]);

    await s.job(1, { state: "running" });
    expect(text(1)).not.toContain("Waiting for your answer");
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

describe("the transfers in the panel", () => {
  test("jobs stay listed after a disconnect", async () => {
    const s = await setup(true);
    await s.job(1, { state: "failed", error: "The session has ended." });
    s.files.state("t", "disconnected");
    await settle();
    expect(document.body.textContent).toContain("Not connected.");
    expect(text(1)).toContain("The session has ended.");
  });
});
