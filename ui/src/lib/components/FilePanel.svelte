<script lang="ts">
  import { onDestroy, tick, untrack } from "svelte";
  import type { EntryChoice, FilesStore } from "../files.svelte";
  import { isMac } from "../shortcuts";
  import ConfirmDialog from "./ConfirmDialog.svelte";
  import ContextMenu, { type MenuItem } from "./ContextMenu.svelte";
  import FileList from "./FileList.svelte";
  import Icon from "./Icon.svelte";
  import NameDialog from "./NameDialog.svelte";
  import TransferList from "./TransferList.svelte";

  let {
    tabId,
    files,
    mac = isMac(),
  }: { tabId: string; files: FilesStore; mac?: boolean } = $props();

  const view = $derived(files.of(tabId));
  const listing = $derived(view.listing);
  /** There is a folder to act in. */
  const ready = $derived(view.connected && listing !== null);

  // A dialog or menu names entries of one listing, by its id as captured when it opened.
  type Dialog =
    | { kind: "newFolder"; listing: number }
    | { kind: "rename"; listing: number; index: number; name: string }
    | { kind: "delete"; listing: number; indices: number[]; title: string };

  let dialog = $state.raw<Dialog | null>(null);
  let menu = $state.raw<{ listing: number; x: number; y: number; items: MenuItem[] } | null>(null);

  // While one is open the store keeps its own refreshes back, so a finished job does not take the
  // listing away under the user's hands.
  let release: (() => void) | null = null;
  $effect(() => {
    const wanted = dialog !== null || menu !== null;
    untrack(() => {
      if (wanted) release ??= files.hold(tabId);
      else {
        release?.();
        release = null;
      }
    });
  });
  // after the teardown: state read during it would be the old one
  onDestroy(() => {
    if (release) queueMicrotask(release);
  });

  // Replaced all the same (a navigation arrived, the connection went): close what names it.
  $effect(() => {
    const shown = view.connected ? listing?.listing : undefined;
    untrack(() => {
      if (dialog && dialog.listing !== shown) dialog = null;
      if (menu && menu.listing !== shown) menu = null;
      if (shown === undefined) typed = null;
    });
  });

  function newFolder() {
    if (ready) dialog = { kind: "newFolder", listing: listing!.listing };
  }

  function rename(chosen: EntryChoice | null = files.selection(tabId)) {
    if (!chosen || chosen.indices.length !== 1) return;
    const index = chosen.indices[0]!;
    const entry = listing?.listing === chosen.listing ? listing.entries[index] : undefined;
    if (entry) dialog = { kind: "rename", listing: chosen.listing, index, name: entry.name };
  }

  function remove(chosen: EntryChoice | null = files.selection(tabId)) {
    if (!chosen || listing?.listing !== chosen.listing) return;
    const { indices } = chosen;
    const title =
      indices.length === 1
        ? `Delete “${listing.entries[indices[0]!]?.name}”?`
        : `Delete ${indices.length} items?`;
    dialog = { kind: "delete", listing: chosen.listing, indices, title };
  }

  // The action goes out first, the dialog closes (and releases the hold) after it: so an owed
  // refresh never gets ahead of the action in Rust.
  function submitName(name: string) {
    const open = dialog;
    dialog = null;
    if (open?.kind === "newFolder") void files.newFolder(tabId, name);
    else if (open?.kind === "rename" && name !== open.name) {
      void files.rename(tabId, open.listing, open.index, name);
    }
  }

  function confirmDelete() {
    const open = dialog;
    dialog = null;
    if (open?.kind === "delete") void files.remove(tabId, open.listing, open.indices);
  }

  function openMenu(x: number, y: number, onRow: boolean) {
    if (!listing) return;
    const chosen = onRow ? files.selection(tabId) : null;
    const items: MenuItem[] = [];
    if (chosen) {
      const one = chosen.indices.length === 1;
      if (one) {
        items.push({
          label: "Open",
          action: () => void files.activate(tabId, chosen.listing, chosen.indices[0]!),
          hint: "Enter",
          keys: "Enter",
        });
      }
      items.push({ label: "Download", action: () => void files.download(tabId, chosen) });
      if (one) {
        items.push({ label: "Rename", action: () => rename(chosen), hint: "F2", keys: "F2" });
      }
      items.push({ label: "Delete", action: () => remove(chosen), hint: "Del", keys: "Delete" });
    }
    items.push(
      { label: "New folder", action: newFolder },
      {
        label: "Refresh",
        action: () => void files.go(tabId, { to: "refresh" }),
        hint: "F5",
        keys: "F5",
      },
    );
    menu = { listing: listing.listing, x, y, items };
  }

  // Windows has no native dialog for files and folders at once, so there are two entries.
  function uploadMenu(e: MouseEvent) {
    if (!listing) return;
    const box = (e.currentTarget as HTMLElement).getBoundingClientRect();
    menu = {
      listing: listing.listing,
      x: box.left,
      y: box.bottom,
      items: [
        { label: "Upload files…", action: () => void files.upload(tabId, "files") },
        { label: "Upload folder…", action: () => void files.upload(tabId, "folder") },
      ],
    };
  }

  // --- the typed path --------------------------------------------------------------------------

  let typed = $state<string | null>(null);
  let pathInput = $state<HTMLInputElement>();
  let list = $state<FileList>();

  async function typePath() {
    if (!ready) return;
    typed = listing!.path;
    await tick();
    pathInput?.focus();
    pathInput?.select();
  }

  /** Back to the path as shown; the keyboard goes on in the list. */
  async function leavePath() {
    typed = null;
    await tick();
    list?.focus();
  }

  function onpathkeydown(e: KeyboardEvent) {
    if (e.key === "Enter") {
      e.preventDefault();
      const text = typed;
      void leavePath();
      // the shown path may carry marks for characters it cannot show: unchanged, it is not sent
      if (text && text !== listing?.path) void files.go(tabId, { to: "path", text });
    } else if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      void leavePath();
    }
  }

  // A long path is cut at its start: the path bar stays scrolled to its end, where the folder
  // that is shown is, also when the panel changes its width.
  let pathBar = $state<HTMLElement>();
  $effect(() => {
    const bar = pathBar;
    void listing?.path;
    if (!bar) return;
    const toEnd = () => {
      bar.scrollLeft = bar.scrollWidth;
    };
    toEnd();
    // a test environment without a ResizeObserver
    if (typeof ResizeObserver === "undefined") return;
    const watch = new ResizeObserver(toEnd);
    watch.observe(bar);
    return () => watch.disconnect();
  });

  let panel = $state<HTMLElement>();

  /**
   * In the web view F5 would reload the app and end every session, so while a panel is in the page
   * it is swallowed wherever the focus is (in a menu or dialog, or on the body after the focused
   * element went away). It refreshes the list only from the panel and its menu.
   */
  function onwindowkeydown(e: KeyboardEvent) {
    if (e.key !== "F5") return;
    const target = e.target instanceof Element ? e.target : null;
    // the shell and the remote machine have their own use for it
    if (target?.closest(".xterm, [data-remote-desktop]")) return;
    e.preventDefault();
    if (dialog || e.ctrlKey || e.metaKey || e.altKey || !view.connected) return;
    const inMenu = menu !== null && target?.closest('[role="menu"]') != null;
    if (!inMenu && !panel?.contains(target)) return;
    // the request first, then the menu (and with it the hold) goes
    void files.go(tabId, { to: "refresh" });
    menu = null;
  }
</script>

<svelte:window onkeydown={onwindowkeydown} />

<section bind:this={panel} class="panel" aria-label="Files on the server" data-files-panel={tabId}>
  <div class="bar">
    <button
      type="button"
      class="tool icon-only"
      aria-label="Up"
      title="Up (Backspace)"
      disabled={!ready || listing!.crumbs.length < 2}
      onclick={() => void files.go(tabId, { to: "up" })}
    >
      <Icon name="up" size={14} />
    </button>
    <button
      type="button"
      class="tool icon-only"
      aria-label="Refresh"
      title="Refresh (F5)"
      disabled={!view.connected}
      onclick={() => void files.go(tabId, { to: "refresh" })}
    >
      <Icon name="reconnect" size={14} />
    </button>
    {#if typed !== null && ready}
      <input
        bind:this={pathInput}
        class="path-input"
        type="text"
        aria-label="Folder path"
        autocomplete="off"
        autocapitalize="off"
        spellcheck="false"
        bind:value={typed}
        onkeydown={onpathkeydown}
        onblur={() => (typed = null)}
      />
    {:else if ready}
      <nav bind:this={pathBar} class="path" aria-label="Folder">
        {#each listing!.crumbs as crumb, index (index)}
          {@const last = index === listing!.crumbs.length - 1}
          {#if index > 1}<span class="slash" aria-hidden="true">/</span>{/if}
          <button
            type="button"
            class="crumb"
            class:last
            data-crumb={index}
            aria-current={last ? "location" : undefined}
            title={last ? "Type a path" : undefined}
            onclick={() =>
              last
                ? void typePath()
                : void files.go(tabId, { to: "crumb", listing: listing!.listing, index })}
          >
            {crumb}
          </button>
        {/each}
        <!-- the empty rest of the path bar -->
        <button
          type="button"
          class="rest"
          aria-label="Type a path"
          title="Type a path"
          onclick={() => void typePath()}
        ></button>
      </nav>
    {/if}
  </div>
  <div class="bar actions">
    <button type="button" class="tool" disabled={!ready} aria-haspopup="menu" onclick={uploadMenu}>
      Upload…
    </button>
    <button
      type="button"
      class="tool"
      disabled={!ready || view.selected.size === 0}
      onclick={() => void files.download(tabId)}
    >
      Download
    </button>
    <button type="button" class="tool" disabled={!ready} onclick={newFolder}>New folder</button>
  </div>

  {#if view.error}
    <p class="error" role="alert">
      <Icon name="alert" size={14} />
      <span>{view.error}</span>
    </p>
  {/if}

  {#if !view.connected}
    <p class="state">Not connected.</p>
  {:else if listing}
    {#if listing.truncated}
      <p class="notice">Only the first 10 000 entries are shown.</p>
    {/if}
    {#if listing.leftOut > 0}
      <p class="notice">
        {listing.leftOut === 1
          ? "1 entry with a name that cannot be used is not shown."
          : `${listing.leftOut} entries with names that cannot be used are not shown.`}
      </p>
    {/if}
    <FileList
      bind:this={list}
      {tabId}
      {files}
      {mac}
      onrename={() => rename()}
      ondelete={() => remove()}
      onmenu={openMenu}
    />
    <p class="hint">Drop files here to upload</p>
  {:else if view.busy}
    <p class="state">Loading…</p>
  {/if}
  <!-- also without a connection: what was cut off stays listed -->
  <TransferList {tabId} {files} />
</section>

{#if menu}
  <ContextMenu x={menu.x} y={menu.y} items={menu.items} onClose={() => (menu = null)} />
{/if}

{#if dialog?.kind === "delete"}
  <ConfirmDialog
    title={dialog.title}
    detail="Folders are deleted with everything inside. This cannot be undone."
    confirmLabel="Delete"
    onConfirm={confirmDelete}
    onCancel={() => (dialog = null)}
  />
{:else if dialog}
  <NameDialog
    title={dialog.kind === "rename" ? `Rename “${dialog.name}”` : "New folder"}
    confirmLabel={dialog.kind === "rename" ? "Rename" : "Create"}
    initial={dialog.kind === "rename" ? dialog.name : ""}
    onSubmit={submitName}
    onCancel={() => (dialog = null)}
  />
{/if}

<style>
  .panel {
    display: flex;
    flex-direction: column;
    width: 100%;
    height: 100%;
    min-width: 0;
    overflow: hidden;
    background: var(--color-bg);
    border-left: 1px solid var(--color-border);
    color: var(--color-text);
  }

  .bar {
    display: flex;
    flex: none;
    align-items: center;
    gap: var(--space-3);
    min-width: 0;
    padding: var(--space-3) var(--space-3) 0 var(--space-4);
  }

  .actions {
    flex-wrap: wrap;
    padding-bottom: var(--space-3);
    border-bottom: 1px solid var(--color-border);
  }

  .tool {
    display: flex;
    flex: none;
    align-items: center;
    justify-content: center;
    height: 26px;
    padding: 0 var(--space-3);
    border: 1px solid var(--color-border-strong);
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--color-text);
    font: inherit;
    font-size: var(--text-sm);
    font-weight: var(--weight-medium);
    cursor: default;
  }

  .tool:hover {
    background: var(--color-hover);
  }

  .tool:disabled {
    border-color: var(--color-border);
    background: transparent;
    color: var(--color-text-muted);
  }

  .icon-only {
    width: 26px;
    padding: 0;
  }

  /* every step of a long path may shrink, the folder shown not; what still does not fit is
     scrolled out of sight at the start */
  .path {
    display: flex;
    flex: 1 1 0;
    align-items: center;
    min-width: 0;
    height: 26px;
    overflow: hidden;
    font-size: var(--text-sm);
  }

  .crumb {
    flex: 0 1 auto;
    min-width: 16px;
    height: 22px;
    padding: 0 var(--space-2);
    overflow: hidden;
    border: 0;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--color-text-muted);
    font: inherit;
    text-overflow: ellipsis;
    white-space: nowrap;
    cursor: default;
  }

  .crumb.last {
    flex-shrink: 0;
    max-width: 70%;
    color: var(--color-text);
    font-weight: var(--weight-strong);
  }

  .crumb:hover,
  .rest:hover {
    background: var(--color-hover);
  }

  .slash {
    flex: none;
    color: var(--color-text-muted);
  }

  .rest {
    flex: 1 0 24px;
    align-self: stretch;
    padding: 0;
    border: 0;
    border-radius: var(--radius-sm);
    background: transparent;
    cursor: text;
  }

  .path-input {
    flex: 1 1 0;
    min-width: 0;
    height: 26px;
    padding: 0 var(--space-3);
    border: 1px solid var(--color-border-input);
    border-radius: var(--radius-sm);
    background: var(--color-surface);
    color: var(--color-text);
    font: inherit;
    font-size: var(--text-sm);
  }

  .error {
    display: flex;
    flex: none;
    gap: var(--space-3);
    margin: 0;
    padding: var(--space-3) var(--space-4);
    border-bottom: 1px solid var(--color-border);
    color: var(--color-danger);
    font-size: var(--text-sm);
    overflow-wrap: anywhere;
  }

  .notice {
    flex: none;
    margin: 0;
    padding: var(--space-2) var(--space-4);
    border-bottom: 1px solid var(--color-border);
    color: var(--color-text-muted);
    font-size: var(--text-sm);
  }

  .state {
    margin: 0;
    padding: var(--space-5) var(--space-4);
    color: var(--color-text-muted);
    font-size: var(--text-sm);
  }

  .hint {
    flex: none;
    margin: 0;
    padding: var(--space-3);
    border-top: 1px solid var(--color-border);
    color: var(--color-text-muted);
    font-size: var(--text-sm);
    text-align: center;
  }
</style>
