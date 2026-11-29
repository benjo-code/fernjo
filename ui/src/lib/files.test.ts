import { describe, expect, test } from "vitest";
import { FilesStore } from "./files.svelte";
import { apiError, deferred, mockApi, remoteEntry, remoteListing, transferJob } from "./testing";
import type { Api, RemoteEntry, RemoteListing } from "./types";

const tick = () => new Promise<void>((r) => setTimeout(r, 0));
const none = { toggle: false, range: false };

/** In server order: a file, a folder, a file, a folder, a link. */
const ENTRIES: RemoteEntry[] = [
  remoteEntry("zeta.txt", { size: 5, modified: 30 }),
  remoteEntry("beta", { kind: "folder", size: 4096, modified: 20 }),
  remoteEntry("alpha.txt", { size: 50, modified: 10 }),
  remoteEntry("Delta", { kind: "folder", size: 4096, modified: 40 }),
  remoteEntry("link", { kind: "link", size: null, modified: null }),
];

function setup(impl: Partial<Api> = {}) {
  let listings = 0;
  const next = () => remoteListing(ENTRIES, { listing: ++listings });
  const m = mockApi([], {
    sftpOpen: async () => next(),
    sftpNavigate: async () => next(),
    sftpNewFolder: async () => next(),
    sftpRename: async () => next(),
    ...impl,
  });
  const files = new FilesStore(m.api, (tabId) => (tabId === "starting" ? null : `s-${tabId}`));
  return { ...m, files };
}

/** A connected tab `t` whose panel is open and has listed. */
async function opened(impl: Partial<Api> = {}) {
  const s = setup(impl);
  s.files.state("t", "connected");
  s.files.toggle("t");
  await tick();
  return s;
}

const order = (files: FilesStore) => files.rows("t").map((r) => r.entry.name);
const picked = (files: FilesStore) => [...files.of("t").selected].sort();

describe("FilesStore", () => {
  test("opening the panel lists once", async () => {
    const s = setup();
    s.files.state("t", "connected");
    expect(s.files.of("t")).toMatchObject({ open: false, listing: null, busy: false, jobs: [] });
    expect(s.calls.sftpOpen).toEqual([]);

    s.files.toggle("t");
    expect(s.files.of("t")).toMatchObject({ open: true, busy: true });
    // the same state again is not a new connection
    s.files.state("t", "connected");
    await tick();
    expect(s.calls.sftpOpen).toEqual([["s-t"]]);
    expect(s.files.of("t")).toMatchObject({ busy: false, error: null });
    expect(s.files.of("t").listing?.listing).toBe(1);

    s.files.toggle("t");
    await tick();
    expect(s.files.of("t").open).toBe(false);
    expect(s.calls.sftpOpen).toHaveLength(1);
  });

  test("a panel opened before the connection lists when it connects", async () => {
    const s = setup();
    s.files.toggle("t");
    await tick();
    expect(s.calls.sftpOpen).toEqual([]);
    s.files.state("t", "connected");
    await tick();
    expect(s.calls.sftpOpen).toEqual([["s-t"]]);
  });

  test("a tab without a session sends nothing", async () => {
    const s = setup();
    s.files.state("starting", "connected");
    s.files.toggle("starting");
    await s.files.go("starting", { to: "up" });
    await s.files.clearFinished("starting");
    expect(s.calls.sftpOpen).toEqual([]);
    expect(s.calls.sftpNavigate).toEqual([]);
    expect(s.calls.sftpClearFinished).toEqual([]);
    expect(s.files.of("starting").busy).toBe(false);
  });

  test("reading an unknown tab creates nothing", () => {
    const s = setup();
    expect(s.files.of("x")).toMatchObject({
      open: false,
      listing: null,
      busy: false,
      error: null,
      sort: { key: "name", down: false },
      jobs: [],
    });
    expect(s.files.rows("x")).toEqual([]);
    expect(s.files.unfinished("x")).toBe(false);
  });

  test("folders sort first in both directions", async () => {
    const s = await opened();
    expect(order(s.files)).toEqual(["beta", "Delta", "alpha.txt", "link", "zeta.txt"]);
    // every row keeps the index of the listing
    expect(s.files.rows("t").map((r) => r.index)).toEqual([1, 3, 2, 4, 0]);

    s.files.sortBy("t", "name");
    expect(s.files.of("t").sort).toEqual({ key: "name", down: true });
    expect(order(s.files)).toEqual(["Delta", "beta", "zeta.txt", "link", "alpha.txt"]);

    s.files.sortBy("t", "size");
    expect(s.files.of("t").sort).toEqual({ key: "size", down: false });
    // equal sizes fall back to the name; no size counts as the smallest
    expect(order(s.files)).toEqual(["beta", "Delta", "link", "zeta.txt", "alpha.txt"]);
    s.files.sortBy("t", "size");
    // turned around, ties included
    expect(order(s.files)).toEqual(["Delta", "beta", "alpha.txt", "zeta.txt", "link"]);

    s.files.sortBy("t", "modified");
    expect(order(s.files)).toEqual(["beta", "Delta", "link", "alpha.txt", "zeta.txt"]);
    s.files.sortBy("t", "modified");
    expect(order(s.files)).toEqual(["Delta", "beta", "zeta.txt", "alpha.txt", "link"]);
  });

  test("click, ctrl and shift select like the tree", async () => {
    // rows: beta(1) Delta(3) alpha(2) link(4) zeta(0)
    const s = await opened();
    s.files.select("t", 3, none);
    expect(picked(s.files)).toEqual([3]);
    s.files.select("t", 4, none);
    expect(picked(s.files)).toEqual([4]);

    s.files.select("t", 1, { toggle: true, range: false });
    expect(picked(s.files)).toEqual([1, 4]);
    s.files.select("t", 1, { toggle: true, range: false });
    expect(picked(s.files)).toEqual([4]);

    // the range runs over the rows as shown and keeps its anchor
    s.files.select("t", 3, none);
    s.files.select("t", 4, { toggle: false, range: true });
    expect(picked(s.files)).toEqual([2, 3, 4]);
    s.files.select("t", 1, { toggle: false, range: true });
    expect(picked(s.files)).toEqual([1, 3]);

    // an index outside the listing changes nothing
    s.files.select("t", 9, none);
    expect(picked(s.files)).toEqual([1, 3]);

    s.files.selectAll("t");
    expect(picked(s.files)).toEqual([0, 1, 2, 3, 4]);
  });

  test("a range without an anchor selects the one row", async () => {
    const s = await opened();
    s.files.select("t", 2, { toggle: false, range: true });
    expect(picked(s.files)).toEqual([2]);
  });

  test("arrows step through the rows and shift extends", async () => {
    const s = await opened();
    expect(s.files.step("t", 1, false)).toBe(1);
    expect(s.files.step("t", -1, false)).toBe(1);
    expect(s.files.step("t", 1, false)).toBe(3);
    expect(s.files.step("t", 1, true)).toBe(2);
    expect(s.files.step("t", 1, true)).toBe(4);
    expect(picked(s.files)).toEqual([2, 3, 4]);
    expect(s.files.step("t", -1, true)).toBe(2);
    expect(picked(s.files)).toEqual([2, 3]);
    expect(s.files.step("t", 1, false)).toBe(4);
    expect(picked(s.files)).toEqual([4]);

    const up = await opened();
    expect(up.files.step("t", -1, false)).toBe(0);
    expect(setup().files.step("t", 1, false)).toBeNull();
  });

  test("another folder clears the selection and the keyboard position", async () => {
    const s = await opened({
      sftpNavigate: async () => remoteListing(ENTRIES, { listing: 2, path: "/home" }),
    });
    s.files.selectAll("t");
    await s.files.go("t", { to: "up" });
    expect(picked(s.files)).toEqual([]);
    s.files.select("t", 2, { toggle: false, range: true });
    expect(picked(s.files)).toEqual([2]);
  });

  test("the same folder read again keeps selection, anchor and cursor", async () => {
    // sizes and times may move; the entries are the same
    const moved = ENTRIES.map((e) => ({ ...e, size: 1, modified: 1 }));
    const s = await opened({
      sftpNavigate: async () => remoteListing(moved, { listing: 2 }),
    });
    // rows: beta(1) Delta(3) alpha(2) link(4) zeta(0)
    s.files.select("t", 3, none);
    s.files.select("t", 2, { toggle: false, range: true });
    s.files.job("t", transferJob(1, { state: "done" }));
    await tick();
    expect(s.files.of("t").listing?.listing).toBe(2);
    expect(picked(s.files)).toEqual([2, 3]);
    expect(s.files.selection("t")).toEqual({ listing: 2, indices: [3, 2] });
    // the cursor is still on alpha, the anchor still on Delta
    expect(s.files.step("t", 1, true)).toBe(4);
    expect(picked(s.files)).toEqual([2, 3, 4]);
  });

  test.each([
    ["a name", [{ ...ENTRIES[0]!, name: "other" }, ...ENTRIES.slice(1)]],
    ["a kind", [{ ...ENTRIES[0]!, kind: "link" as const }, ...ENTRIES.slice(1)]],
    ["the order", [ENTRIES[1]!, ENTRIES[0]!, ...ENTRIES.slice(2)]],
    ["the number", ENTRIES.slice(0, 4)],
  ])("a change of %s clears the selection", async (_what, entries) => {
    const s = await opened({ sftpNavigate: async () => remoteListing(entries, { listing: 2 }) });
    s.files.select("t", 2, none);
    s.files.job("t", transferJob(1, { state: "done" }));
    await tick();
    expect(s.files.of("t").listing?.listing).toBe(2);
    expect(picked(s.files)).toEqual([]);
    expect(s.files.selection("t")).toBeNull();
    // neither the cursor nor the anchor is left
    s.files.select("t", 3, { toggle: false, range: true });
    expect(picked(s.files)).toEqual([3]);
  });

  test("nothing captured before a refresh is sent under the new listing", async () => {
    const stale = async () => {
      throw apiError("listing_stale", "Out of date.");
    };
    let listings = 1;
    const s = await opened({
      // the reads after the job show another file at nearly every index
      sftpNavigate: async (_id, to) => {
        if (to.to === "entry") return stale();
        return remoteListing([...ENTRIES].reverse(), { listing: ++listings });
      },
      sftpRename: stale,
      sftpDelete: stale,
      sftpDownload: stale,
    });
    s.files.select("t", 0, none);
    const captured = s.files.selection("t")!;
    expect(captured).toEqual({ listing: 1, indices: [0] });
    s.files.job("t", transferJob(1, { state: "done" }));
    await tick();
    expect(s.files.of("t").listing?.listing).toBe(2);

    await s.files.rename("t", captured.listing, 0, "new.txt");
    await tick();
    await s.files.remove("t", captured.listing, captured.indices);
    await tick();
    await s.files.download("t", captured);
    await tick();
    // index 0 was a file at capture time and is a link now: the new listing is not asked
    await s.files.activate("t", captured.listing, 0);
    await tick();

    expect(s.calls.sftpRename).toEqual([["s-t", 1, 0, "new.txt"]]);
    expect(s.calls.sftpDelete).toEqual([["s-t", 1, [0]]]);
    expect(s.calls.sftpDownload).toEqual([["s-t", 1, [0]]]);
    const refresh = ["s-t", { to: "refresh" }];
    // every refusal was followed by a fresh read
    expect(s.calls.sftpNavigate).toEqual([
      refresh,
      refresh,
      refresh,
      refresh,
      ["s-t", { to: "entry", listing: 1, index: 0 }],
      refresh,
    ]);
    expect(s.files.of("t").error).toBeNull();
  });

  test("an old index is judged by Rust, not by the new listing", async () => {
    const s = await opened({
      sftpNavigate: async () => remoteListing([...ENTRIES].reverse(), { listing: 2 }),
    });
    await s.files.go("t", { to: "refresh" });
    // index 4 of the new listing is called zeta.txt: that says nothing about the old index 4
    await s.files.rename("t", 1, 4, "zeta.txt");
    // an index outside the new listing still goes to Rust under the old id
    await s.files.rename("t", 1, 9, "x");
    await s.files.activate("t", 1, 9);
    expect(s.calls.sftpRename).toEqual([
      ["s-t", 1, 4, "zeta.txt"],
      ["s-t", 1, 9, "x"],
    ]);
    expect(s.calls.sftpNavigate.at(-1)).toEqual(["s-t", { to: "entry", listing: 1, index: 9 }]);
    expect(s.calls.sftpDownload).toEqual([]);
  });

  test("download without a choice takes the selection and listing of that moment", async () => {
    const s = await opened({
      sftpNavigate: async () => remoteListing([...ENTRIES].reverse(), { listing: 2 }),
    });
    s.files.select("t", 2, none);
    await s.files.go("t", { to: "refresh" });
    await s.files.download("t");
    expect(s.calls.sftpDownload).toEqual([]);
    s.files.select("t", 0, none);
    await s.files.download("t");
    expect(s.calls.sftpDownload).toEqual([["s-t", 2, [0]]]);
  });

  test("activating a file downloads it, a folder opens it", async () => {
    const s = await opened({ sftpDownload: async () => 1 });
    await s.files.activate("t", 1, 2);
    expect(s.calls.sftpDownload).toEqual([["s-t", 1, [2]]]);
    expect(s.calls.sftpNavigate).toEqual([]);

    await s.files.activate("t", 1, 1);
    expect(s.calls.sftpNavigate).toEqual([["s-t", { to: "entry", listing: 1, index: 1 }]]);
    await s.files.activate("t", 2, 4);
    expect(s.calls.sftpNavigate[1]).toEqual(["s-t", { to: "entry", listing: 2, index: 4 }]);
    await s.files.activate("t", 3, 9);
    expect(s.calls.sftpNavigate).toHaveLength(2);
    expect(s.calls.sftpDownload).toHaveLength(1);
  });

  test("a late older reply is ignored", async () => {
    const first = deferred<RemoteListing>();
    const second = deferred<RemoteListing>();
    const replies = [first, second];
    const s = await opened({ sftpNavigate: () => replies.shift()!.promise });
    const a = s.files.go("t", { to: "up" });
    const b = s.files.go("t", { to: "refresh" });
    second.resolve(remoteListing([], { listing: 3 }));
    await b;
    expect(s.files.of("t").busy).toBe(false);
    first.resolve(remoteListing([], { listing: 2 }));
    await a;
    expect(s.files.of("t").listing?.listing).toBe(3);

    // an older failure says nothing either
    const old = deferred<RemoteListing>();
    const fresh = deferred<RemoteListing>();
    replies.push(old, fresh);
    const c = s.files.go("t", { to: "up" });
    const d = s.files.go("t", { to: "up" });
    old.reject(apiError("remote_denied", "No."));
    await c;
    expect(s.files.of("t")).toMatchObject({ busy: true, error: null });
    fresh.resolve(remoteListing([], { listing: 4 }));
    await d;
    expect(s.files.of("t")).toMatchObject({ busy: false, error: null });
  });

  test("an error is shown until the next action", async () => {
    let fail = true;
    const s = await opened({
      sftpNavigate: async () => {
        if (fail) throw apiError("remote_denied", "Permission denied.");
        return remoteListing([], { listing: 2 });
      },
    });
    await s.files.go("t", { to: "up" });
    expect(s.files.of("t")).toMatchObject({ busy: false, error: "Permission denied." });
    expect(s.files.of("t").listing?.listing).toBe(1);
    fail = false;
    await s.files.go("t", { to: "up" });
    expect(s.files.of("t").error).toBeNull();
  });

  test("cancelled is ignored", async () => {
    const cancelled = async () => {
      throw apiError("cancelled", "Cancelled.");
    };
    const s = await opened({ sftpNavigate: cancelled, sftpNewFolder: cancelled });
    await s.files.go("t", { to: "up" });
    await s.files.newFolder("t", "x");
    expect(s.files.of("t")).toMatchObject({ busy: false, error: null });
    expect(s.calls.sftpNavigate).toHaveLength(1);
  });

  test("a stale listing refreshes", async () => {
    const stale = async () => {
      throw apiError("listing_stale", "Out of date.");
    };
    const s = await opened({ sftpDownload: stale, sftpRename: stale });
    await s.files.download("t", { listing: 1, indices: [0] });
    await tick();
    expect(s.calls.sftpNavigate).toEqual([["s-t", { to: "refresh" }]]);
    expect(s.files.of("t")).toMatchObject({ busy: false, error: null });

    await s.files.rename("t", 2, 0, "new.txt");
    await tick();
    expect(s.calls.sftpNavigate).toHaveLength(2);
    expect(s.files.of("t").error).toBeNull();
  });

  test("a refresh that is stale itself does not loop", async () => {
    const s = await opened({
      sftpNavigate: async () => {
        throw apiError("listing_stale", "Out of date.");
      },
    });
    await s.files.go("t", { to: "entry", listing: 1, index: 1 });
    await tick();
    await tick();
    expect(s.calls.sftpNavigate).toHaveLength(2);
    expect(s.files.of("t").error).toBe("Out of date.");
  });

  test("new folder and rename show the folder they answer", async () => {
    const s = await opened();
    await s.files.newFolder("t", "docs");
    expect(s.calls.sftpNewFolder).toEqual([["s-t", 1, "docs"]]);
    await s.files.rename("t", 2, 0, "new.txt");
    expect(s.calls.sftpRename).toEqual([["s-t", 2, 0, "new.txt"]]);
    expect(s.files.of("t").listing?.listing).toBe(3);
  });

  test("an unchanged name is not sent", async () => {
    const s = await opened();
    await s.files.rename("t", 1, 0, "zeta.txt");
    await s.files.rename("t", 1, 9, "x");
    expect(s.calls.sftpRename).toEqual([]);
  });

  test("a failed change refreshes and keeps its error", async () => {
    const lost = async () => {
      throw apiError("sftp_lost", "The connection was lost.");
    };
    const s = await opened({ sftpNewFolder: lost, sftpRename: lost });
    await s.files.newFolder("t", "docs");
    await tick();
    expect(s.calls.sftpNavigate).toEqual([["s-t", { to: "refresh" }]]);
    expect(s.files.of("t")).toMatchObject({ busy: false, error: "The connection was lost." });
    expect(s.files.of("t").listing?.listing).toBe(2);
    await s.files.rename("t", 2, 0, "new.txt");
    await tick();
    expect(s.calls.sftpNavigate).toHaveLength(2);
    expect(s.files.of("t").error).toBe("The connection was lost.");
  });

  test("a failed refresh keeps the error of the change", async () => {
    const s = await opened({
      sftpNewFolder: async () => {
        throw apiError("name_exists", "That name is taken.");
      },
      sftpNavigate: async () => {
        throw apiError("sftp_lost", "The connection was lost.");
      },
    });
    await s.files.newFolder("t", "docs");
    await tick();
    expect(s.files.of("t")).toMatchObject({ busy: false, error: "That name is taken." });
  });

  test("a finished job refreshes the open panel", async () => {
    const s = await opened();
    s.files.job("t", transferJob(1, { state: "waiting" }));
    s.files.job("t", transferJob(1, { state: "running" }));
    await tick();
    expect(s.calls.sftpNavigate).toEqual([]);
    s.files.job("t", transferJob(1, { state: "done" }));
    await tick();
    expect(s.calls.sftpNavigate).toEqual([["s-t", { to: "refresh" }]]);
    // the same job again is not another end
    s.files.job("t", transferJob(1, { state: "done" }));
    await tick();
    expect(s.calls.sftpNavigate).toHaveLength(1);
    for (const [id, state] of [
      [2, "failed"],
      [3, "cancelled"],
    ] as const) {
      s.files.job("t", transferJob(id, { state }));
      await tick();
    }
    expect(s.calls.sftpNavigate).toHaveLength(3);

    s.files.toggle("t");
    s.files.job("t", transferJob(4, { state: "done" }));
    await tick();
    expect(s.calls.sftpNavigate).toHaveLength(3);
  });

  test("a finished job never overtakes a running command", async () => {
    const reply = deferred<RemoteListing>();
    let first = true;
    const s = await opened({
      sftpNavigate: () => {
        if (!first) return Promise.resolve(remoteListing([], { listing: 3 }));
        first = false;
        return reply.promise;
      },
    });
    const going = s.files.go("t", { to: "up" });
    s.files.job("t", transferJob(1, { state: "done" }));
    s.files.job("t", transferJob(2, { state: "failed" }));
    await tick();
    expect(s.calls.sftpNavigate).toHaveLength(1);
    reply.resolve(remoteListing([], { listing: 2 }));
    await going;
    await tick();
    // one refresh for both, after the reply
    expect(s.calls.sftpNavigate.map((c) => c[1])).toEqual([{ to: "up" }, { to: "refresh" }]);
    expect(s.files.of("t").listing?.listing).toBe(3);
  });

  /** Navigations answer only when the test says so, in the order they were sent. */
  async function held() {
    const replies: ReturnType<typeof deferred<RemoteListing>>[] = [];
    const s = await opened({
      sftpNavigate: () => {
        const reply = deferred<RemoteListing>();
        replies.push(reply);
        return reply.promise;
      },
    });
    const sent = () => s.calls.sftpNavigate.map((c) => (c[1] as { to: string }).to);
    const denied = apiError("remote_denied", "Permission denied.");
    return { ...s, replies, sent, denied };
  }

  test("a running refresh that a failed request overtook is made up", async () => {
    const s = await held();
    s.files.job("t", transferJob(1, { state: "done" }));
    const going = s.files.go("t", { to: "up" });
    s.replies[1]!.reject(s.denied);
    await going;
    expect(s.sent()).toEqual(["refresh", "up", "refresh"]);
    s.replies[2]!.resolve(remoteListing([], { listing: 2 }));
    await tick();
    expect(s.files.of("t")).toMatchObject({ busy: false, error: "Permission denied." });
    expect(s.files.of("t").listing?.listing).toBe(2);
    expect(s.sent()).toHaveLength(3);
  });

  test("a waiting refresh that a failed request overtook is made up", async () => {
    const s = await held();
    const first = s.files.go("t", { to: "up" });
    s.files.job("t", transferJob(1, { state: "done" }));
    const second = s.files.go("t", { to: "path", text: "x" });
    s.replies[1]!.reject(apiError("cancelled", "Cancelled."));
    await second;
    expect(s.sent()).toEqual(["up", "path", "refresh"]);
    s.replies[0]!.reject(s.denied);
    await first;
    expect(s.files.of("t")).toMatchObject({ busy: true, error: null });
  });

  test("a listing that arrives covers the refresh it overtook", async () => {
    const s = await held();
    s.files.job("t", transferJob(1, { state: "done" }));
    const going = s.files.go("t", { to: "up" });
    s.replies[1]!.resolve(remoteListing([], { listing: 2 }));
    await going;
    // and a later failure does not bring it back
    const again = s.files.go("t", { to: "up" });
    s.replies[2]!.reject(s.denied);
    await again;
    await tick();
    expect(s.sent()).toEqual(["refresh", "up", "up"]);
  });

  test("a failed refresh is not repeated", async () => {
    const s = await held();
    s.files.job("t", transferJob(1, { state: "done" }));
    s.replies[0]!.reject(s.denied);
    await tick();
    expect(s.sent()).toEqual(["refresh"]);
    expect(s.files.of("t")).toMatchObject({ busy: false, error: "Permission denied." });
    const going = s.files.go("t", { to: "up" });
    s.replies[1]!.reject(s.denied);
    await going;
    expect(s.sent()).toEqual(["refresh", "up"]);

    // unless another job ended while it ran
    s.files.job("t", transferJob(2, { state: "done" }));
    s.files.job("t", transferJob(3, { state: "done" }));
    s.replies[2]!.reject(s.denied);
    await tick();
    expect(s.sent()).toEqual(["refresh", "up", "refresh", "refresh"]);
  });

  test("a job that ends with the session says nothing about the refresh", async () => {
    const s = await opened({
      sftpNavigate: async () => {
        throw apiError("session_not_connected", "Not connected.");
      },
    });
    s.files.job("t", transferJob(1, { state: "failed" }));
    await tick();
    expect(s.files.of("t").error).toBeNull();
  });

  test("a job is replaced by its id and listed in id order", () => {
    const s = setup();
    s.files.job("t", transferJob(2));
    s.files.job("t", transferJob(1));
    const question = { id: 1, name: "a", linkTarget: false };
    s.files.job("t", transferJob(2, { state: "running", question }));
    expect(s.files.of("t").jobs.map((j) => j.id)).toEqual([1, 2]);
    expect(s.files.of("t").jobs[1]!.question).toEqual(question);
    s.files.job("t", transferJob(2, { state: "running" }));
    expect(s.files.of("t").jobs[1]!.question).toBeNull();
  });

  test("only 100 finished jobs are kept, the oldest by id go first", () => {
    const s = setup();
    s.files.job("t", transferJob(1, { state: "running" }));
    s.files.job("t", transferJob(2, { state: "waiting" }));
    for (let id = 3; id <= 103; id++) s.files.job("t", transferJob(id, { state: "done" }));
    const ids = () => s.files.of("t").jobs.map((j) => j.id);
    // 101 finished: job 3 goes, the unfinished ones stay
    expect(ids()).toHaveLength(102);
    expect(ids().slice(0, 3)).toEqual([1, 2, 4]);
    // an old job that ends late is itself the oldest finished one
    s.files.job("t", transferJob(1, { state: "failed" }));
    expect(ids().slice(0, 2)).toEqual([2, 4]);
  });

  test("a reconnect reloads the open panel", async () => {
    const s = await opened();
    s.files.selectAll("t");
    s.files.job("t", transferJob(1, { state: "running" }));
    const stuck = deferred<RemoteListing>();
    s.api.sftpNavigate = () => stuck.promise;
    const going = s.files.go("t", { to: "up" });
    s.files.state("t", "disconnected");
    expect(s.files.of("t")).toMatchObject({ open: true, busy: false });
    expect(picked(s.files)).toEqual([]);
    expect(s.files.of("t").jobs).toHaveLength(1);
    // the old connection's answer is nobody's
    stuck.reject(apiError("sftp_session_ended", "The session has ended."));
    await going;
    expect(s.files.of("t").error).toBeNull();
    // a job may fail after the state event: it is recorded, nothing is read
    s.files.job("t", transferJob(1, { state: "failed" }));
    expect(s.files.of("t").jobs[0]!.state).toBe("failed");
    expect(s.calls.sftpOpen).toHaveLength(1);

    s.files.state("t", "connecting");
    s.files.state("t", "connected");
    await tick();
    expect(s.calls.sftpOpen).toHaveLength(2);
    expect(s.files.of("t").listing?.listing).toBe(2);
    expect(s.files.of("t").jobs).toHaveLength(1);
  });

  test("a closed tab is forgotten, also for a late reply", async () => {
    const reply = deferred<RemoteListing>();
    const s = await opened({ sftpNavigate: () => reply.promise });
    s.files.job("t", transferJob(1, { state: "running" }));
    const going = s.files.go("t", { to: "up" });
    s.files.closed("t");
    reply.resolve(remoteListing([], { listing: 9 }));
    await going;
    expect(s.files.of("t")).toMatchObject({ open: false, listing: null, jobs: [] });
  });

  test("unfinished is true for waiting and running jobs", () => {
    const s = setup();
    expect(s.files.unfinished("t")).toBe(false);
    s.files.job("t", transferJob(1, { state: "waiting" }));
    expect(s.files.unfinished("t")).toBe(true);
    s.files.job("t", transferJob(1, { state: "running" }));
    expect(s.files.unfinished("t")).toBe(true);
    for (const state of ["done", "failed", "cancelled"] as const) {
      s.files.job("t", transferJob(1, { state }));
      expect(s.files.unfinished("t")).toBe(false);
    }
  });

  test("attention tells of a question first, then of jobs that wait or run", () => {
    const s = setup();
    expect(s.files.attention("t")).toBeNull();
    s.files.job("t", transferJob(1, { state: "waiting" }));
    expect(s.files.attention("t")).toBe("busy");
    s.files.job("t", transferJob(1, { state: "running" }));
    expect(s.files.attention("t")).toBe("busy");
    const question = { id: 4, name: "a", linkTarget: false };
    s.files.job("t", transferJob(1, { state: "running", question }));
    s.files.job("t", transferJob(2, { state: "waiting" }));
    expect(s.files.attention("t")).toBe("question");
    expect(s.files.attention("other")).toBeNull();
    s.files.job("t", transferJob(1, { state: "running" }));
    expect(s.files.attention("t")).toBe("busy");
    for (const [id, state] of [
      [1, "failed"],
      [2, "cancelled"],
    ] as const) {
      s.files.job("t", transferJob(id, { state }));
    }
    expect(s.files.attention("t")).toBeNull();
  });

  test("the next question is the one that has waited longest, on a connected tab", () => {
    const s = setup();
    s.files.state("t", "connected");
    s.files.state("u", "connected");
    expect(s.files.nextQuestion()).toBeNull();
    const ask = (id: number, name: string) => ({ id, name, linkTarget: false });
    s.files.job("u", transferJob(1, { state: "running", question: ask(1, "u1") }));
    s.files.job("t", transferJob(3, { state: "running", question: ask(1, "t1") }));
    expect(s.files.nextQuestion()).toEqual({
      tabId: "u",
      job: 1,
      label: "Upload 1",
      question: ask(1, "u1"),
    });
    // a repeated event for the same question does not move it to the back
    s.files.job("u", transferJob(1, { state: "running", question: ask(1, "u1") }));
    expect(s.files.nextQuestion()!.tabId).toBe("u");
    // the next question of that tab does
    s.files.job("u", transferJob(1, { state: "running", question: ask(2, "u2") }));
    expect(s.files.nextQuestion()!.tabId).toBe("t");

    s.files.state("t", "disconnected");
    expect(s.files.nextQuestion()!.question.name).toBe("u2");
    s.files.closed("u");
    expect(s.files.nextQuestion()).toBeNull();
  });

  test("one transfer dialog per tab at a time, free again however it ends", async () => {
    let reply = deferred<number | null>();
    const s = await opened({
      sftpDownload: () => reply.promise,
      sftpUpload: () => reply.promise,
      sftpUploadDropped: async () => 1,
    });
    const choice = { listing: 1, indices: [0] };
    for (const end of [
      () => reply.resolve(7),
      () => reply.resolve(null),
      () => reply.reject(apiError("too_many_jobs", "Too many transfers are waiting.")),
      () => reply.reject(apiError("cancelled")),
    ]) {
      reply = deferred<number | null>();
      const downloads = s.calls.sftpDownload.length;
      const first = s.files.download("t", choice);
      await s.files.download("t", choice);
      await s.files.upload("t", "files");
      await s.files.upload("t", "folder");
      expect(s.calls.sftpDownload).toHaveLength(downloads + 1);
      expect(s.calls.sftpUpload).toEqual([]);
      // a drop opens no dialog
      await s.files.uploadDropped("t", 3);
      end();
      await first;
    }
    expect(s.calls.sftpDownload).toHaveLength(4);
    expect(s.calls.sftpUploadDropped).toHaveLength(4);

    // an upload holds the place as well, and a message of the last action stays while it does
    reply = deferred<number | null>();
    const uploading = s.files.upload("t", "files");
    await s.files.download("t", choice);
    expect(s.calls.sftpUpload).toHaveLength(1);
    expect(s.calls.sftpDownload).toHaveLength(4);
    // another tab has its own
    s.files.state("u", "connected");
    s.files.toggle("u");
    await tick();
    const other = s.files.download("u", { listing: 2, indices: [0] });
    expect(s.calls.sftpDownload).toHaveLength(5);
    reply.resolve(null);
    await Promise.all([uploading, other]);
  });

  test("an answer or cancel that comes too late is no error", async () => {
    const gone = async () => {
      throw apiError("not_found", "That question is not open any more.");
    };
    const s = await opened({ sftpAnswer: gone, sftpCancel: gone });
    await s.files.answer("t", 2, 5, "skip");
    await s.files.cancel("t", 2);
    expect(s.calls.sftpAnswer).toHaveLength(1);
    expect(s.calls.sftpCancel).toHaveLength(1);
    expect(s.files.of("t").error).toBeNull();
  });

  test("another failure of an answer or cancel is shown", async () => {
    const failing = async () => {
      throw apiError("internal", "Something went wrong.");
    };
    const s = await opened({ sftpAnswer: failing, sftpCancel: failing });
    for (const act of [() => s.files.answer("t", 2, 5, "skip"), () => s.files.cancel("t", 2)]) {
      await act();
      expect(s.files.of("t").error).toBe("Something went wrong.");
    }
  });

  test("delete and download take the selection in row order", async () => {
    const s = await opened({ sftpDelete: async () => 1, sftpDownload: async () => 2 });
    expect(s.files.selection("t")).toBeNull();
    await s.files.remove("t", 1, []);
    await s.files.download("t");
    await s.files.download("t", { listing: 1, indices: [] });
    expect(s.calls.sftpDelete).toEqual([]);
    expect(s.calls.sftpDownload).toEqual([]);
    s.files.select("t", 0, none);
    s.files.select("t", 1, { toggle: true, range: false });
    const { listing, indices } = s.files.selection("t")!;
    await s.files.remove("t", listing, indices);
    await s.files.download("t");
    expect(s.calls.sftpDelete).toEqual([["s-t", 1, [1, 0]]]);
    expect(s.calls.sftpDownload).toEqual([["s-t", 1, [1, 0]]]);
  });

  test("uploads go to the shown listing; a cancelled dialog is no error", async () => {
    const s = await opened({
      sftpUpload: async () => null,
      sftpDownload: async () => null,
      sftpUploadDropped: async () => 3,
    });
    await s.files.upload("t", "folder");
    await s.files.download("t", { listing: 1, indices: [0] });
    await s.files.uploadDropped("t", 7);
    expect(s.calls.sftpUpload).toEqual([["s-t", 1, "folder"]]);
    expect(s.calls.sftpUploadDropped).toEqual([["s-t", 1, 7]]);
    expect(s.files.of("t").error).toBeNull();
  });

  test("nothing is uploaded before a folder is shown", async () => {
    const s = setup();
    s.files.toggle("t");
    await s.files.upload("t", "files");
    await s.files.uploadDropped("t", 1);
    await s.files.newFolder("t", "x");
    expect(s.calls.sftpUpload).toEqual([]);
    expect(s.calls.sftpUploadDropped).toEqual([]);
    expect(s.calls.sftpNewFolder).toEqual([]);
  });

  test("cancel, answer and clear finished reach the session", async () => {
    const s = await opened({ sftpClearFinished: async () => [1] });
    s.files.job("t", transferJob(1, { state: "done" }));
    s.files.job("t", transferJob(2, { state: "running" }));
    await s.files.cancel("t", 2);
    await s.files.answer("t", 2, 5, "replaceAll");
    await s.files.clearFinished("t");
    expect(s.calls.sftpCancel).toEqual([["s-t", 2]]);
    expect(s.calls.sftpAnswer).toEqual([["s-t", 2, 5, "replaceAll"]]);
    expect(s.calls.sftpClearFinished).toEqual([["s-t"]]);
    expect(s.files.of("t").jobs.map((j) => j.id)).toEqual([2]);
  });

  test("a cleared job does not come back with a late event", async () => {
    const s = await opened({ sftpClearFinished: async () => [1] });
    s.files.job("t", transferJob(1, { state: "running" }));
    await s.files.clearFinished("t");
    await tick();
    const reads = s.calls.sftpNavigate.length;
    // the job's end can arrive after the answer that already counts it
    s.files.job("t", transferJob(1, { state: "done" }));
    await tick();
    expect(s.files.of("t").jobs).toEqual([]);
    expect(s.calls.sftpNavigate).toHaveLength(reads + 1);
  });

  test("a refused job command shows its message", async () => {
    const s = await opened({
      sftpUpload: async () => {
        throw apiError("too_many_jobs", "Too many transfers are waiting.");
      },
    });
    await s.files.upload("t", "files");
    expect(s.files.of("t").error).toBe("Too many transfers are waiting.");
  });
});

describe("FilesStore, what the panel reads", () => {
  test("connected and the keyboard's row are told", async () => {
    const s = await opened();
    expect(s.files.of("t")).toMatchObject({ connected: true, cursor: null });
    const reached = s.files.step("t", 1, false);
    expect(s.files.of("t").cursor).toBe(reached);
    s.files.state("t", "disconnected");
    expect(s.files.of("t")).toMatchObject({ connected: false, cursor: null });
  });

  test("the rows are sorted once per listing and order", async () => {
    const s = await opened();
    const first = s.files.rows("t");
    expect(s.files.rows("t")).toBe(first);
    s.files.sortBy("t", "size");
    expect(s.files.rows("t")).not.toBe(first);
    const bySize = s.files.rows("t");
    await s.files.go("t", { to: "refresh" });
    expect(s.files.rows("t")).not.toBe(bySize);
  });
});

describe("FilesStore, holding refreshes", () => {
  const done = () => transferJob(1, { state: "done" });

  test("a held refresh runs on release", async () => {
    const s = await opened();
    const release = s.files.hold("t");
    s.files.job("t", done());
    await tick();
    expect(s.calls.sftpNavigate).toEqual([]);
    expect(s.files.of("t").listing?.listing).toBe(1);
    release();
    await tick();
    expect(s.calls.sftpNavigate).toEqual([["s-t", { to: "refresh" }]]);
    expect(s.files.of("t").listing?.listing).toBe(2);
  });

  test("every hold has to be released, and only once counts", async () => {
    const s = await opened();
    const a = s.files.hold("t");
    const b = s.files.hold("t");
    s.files.job("t", done());
    a();
    a();
    await tick();
    expect(s.calls.sftpNavigate).toEqual([]);
    b();
    await tick();
    expect(s.calls.sftpNavigate).toHaveLength(1);
  });

  test("release with nothing owed reads nothing", async () => {
    const s = await opened();
    s.files.hold("t")();
    await tick();
    expect(s.calls.sftpNavigate).toEqual([]);
  });

  test("a held tab still lists what the user asks for", async () => {
    const s = await opened();
    const release = s.files.hold("t");
    s.files.job("t", done());
    await s.files.go("t", { to: "up" });
    expect(s.calls.sftpNavigate).toEqual([["s-t", { to: "up" }]]);
    release();
    await tick();
    // that listing came after the job, so nothing is owed any more
    expect(s.calls.sftpNavigate).toHaveLength(1);
  });

  test("the follow-up of a failed change waits for the release too", async () => {
    const s = await opened({
      sftpRename: async () => {
        throw apiError("name_exists", "There is already one.");
      },
    });
    const release = s.files.hold("t");
    await s.files.rename("t", 1, 0, "other");
    expect(s.calls.sftpNavigate).toEqual([]);
    release();
    await tick();
    expect(s.calls.sftpNavigate).toEqual([["s-t", { to: "refresh" }]]);
  });

  test("an unknown or closed tab can be held and released", async () => {
    const s = await opened();
    s.files.hold("nobody")();
    const release = s.files.hold("t");
    s.files.job("t", done());
    s.files.closed("t");
    release();
    await tick();
    expect(s.calls.sftpNavigate).toEqual([]);
  });
});
