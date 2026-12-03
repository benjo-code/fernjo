<script lang="ts" module>
  /** `--row-height-tree`: the rows are placed by arithmetic, so the script needs the number. */
  export const ROW_HEIGHT = 24;
  /** Rows kept rendered above and below the visible ones. */
  const OVERSCAN = 10;
</script>

<script lang="ts">
  import { untrack } from "svelte";
  import type { FilesStore, SortKey } from "../files.svelte";
  import { formatModified, formatSize } from "../files-text";
  import { isMac } from "../shortcuts";
  import type { RemoteEntry } from "../types";
  import Icon from "./Icon.svelte";

  let {
    tabId,
    files,
    mac = isMac(),
    onrename,
    ondelete,
    onmenu,
  }: {
    tabId: string;
    files: FilesStore;
    mac?: boolean;
    /** F2; the panel decides whether the selection can be renamed. */
    onrename: () => void;
    /** The Delete key. */
    ondelete: () => void;
    /** A context menu at this point; `onRow` says whether it is about the selection. */
    onmenu: (x: number, y: number, onRow: boolean) => void;
  } = $props();

  const uid = $props.id();

  const view = $derived(files.of(tabId));
  const rows = $derived(files.rows(tabId));

  const COLUMNS: { key: SortKey; label: string }[] = [
    { key: "name", label: "Name" },
    { key: "size", label: "Size" },
    { key: "modified", label: "Modified" },
  ];
  const KINDS: Record<RemoteEntry["kind"], string | undefined> = {
    folder: "Folder",
    link: "Link",
    other: "Special file",
    file: undefined,
  };

  let grid = $state<HTMLElement>();

  export function focus() {
    grid?.focus();
  }

  let top = $state(0);
  let windowHeight = $state(window.innerHeight);

  // A folder can hold 10 000 entries: only the rows around the visible ones are in the page. The
  // list is never taller than the window, so the window's height bounds how many those are.
  const count = $derived(Math.ceil(windowHeight / ROW_HEIGHT) + 2 * OVERSCAN);
  const first = $derived(
    Math.max(0, Math.min(Math.floor(top / ROW_HEIGHT) - OVERSCAN, rows.length - count)),
  );
  const shown = $derived(rows.slice(first, first + count));
  const activeRow = $derived(
    shown.some((r) => r.index === view.cursor) ? `${uid}-row-${view.cursor}` : undefined,
  );

  // another folder starts at its top; the same folder read again stays where it is
  const path = $derived(view.listing?.path);
  $effect(() => {
    void path;
    untrack(() => scrollTo(0));
  });

  function scrollTo(y: number) {
    top = y;
    if (grid) grid.scrollTop = y;
  }

  /** Scrolls the row into view, below the sticky header (itself one row high). */
  function reveal(index: number) {
    const at = rows.findIndex((r) => r.index === index);
    if (!grid || at < 0) return;
    const height = grid.clientHeight || windowHeight;
    const y = at * ROW_HEIGHT;
    if (y < top) scrollTo(y);
    else if (y + 2 * ROW_HEIGHT > top + height) scrollTo(y + 2 * ROW_HEIGHT - height);
  }

  /** The row of an event, with the listing it was rendered from. */
  function rowOf(e: Event): { listing: number; index: number } | null {
    const el = (e.target as Element).closest<HTMLElement>("[data-index]");
    return el ? { listing: Number(el.dataset.listing), index: Number(el.dataset.index) } : null;
  }

  /** What the first click of a double click was on. */
  let pressed: ReturnType<typeof rowOf> = null;

  function onclick(e: MouseEvent) {
    const row = rowOf(e);
    if (e.detail < 2) pressed = row;
    if (row) files.select(tabId, row.index, { toggle: e.ctrlKey || e.metaKey, range: e.shiftKey });
  }

  function ondblclick(e: MouseEvent) {
    const row = rowOf(e);
    if (!row || e.ctrlKey || e.metaKey || e.shiftKey) return;
    // a listing that arrived between the clicks put another entry under the pointer
    if (pressed?.listing !== row.listing || pressed.index !== row.index) return;
    void files.activate(tabId, row.listing, row.index);
  }

  function oncontextmenu(e: MouseEvent) {
    e.preventDefault();
    const row = rowOf(e);
    // a right click inside the selection keeps it; elsewhere it selects just that row
    if (row && !view.selected.has(row.index)) {
      files.select(tabId, row.index, { toggle: false, range: false });
    }
    onmenu(e.clientX, e.clientY, row !== null);
  }

  function menuAtCursor() {
    const rect = activeRow ? document.getElementById(activeRow)?.getBoundingClientRect() : null;
    const box = rect ?? grid!.getBoundingClientRect();
    onmenu(box.left + 24, rect ? rect.bottom : box.top + ROW_HEIGHT, view.selected.size > 0);
  }

  function onkeydown(e: KeyboardEvent) {
    // the header buttons keep their own keys
    if (e.target !== grid || e.altKey) return;
    const command = mac ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey;
    if (command && !e.shiftKey && e.key.toLowerCase() === "a") {
      e.preventDefault();
      files.selectAll(tabId);
      return;
    }
    // the browser's "load again" key does here what it says: the folder is read again
    if (command && !e.shiftKey && e.key.toLowerCase() === "r") {
      e.preventDefault();
      void files.go(tabId, { to: "refresh" });
      return;
    }
    // every other chord belongs to the app
    if (e.ctrlKey || e.metaKey) return;
    switch (e.key) {
      case "ArrowDown":
      case "ArrowUp": {
        const reached = files.step(tabId, e.key === "ArrowDown" ? 1 : -1, e.shiftKey);
        if (reached !== null) reveal(reached);
        break;
      }
      case "Enter":
        // a held key must not ask for one dialog, or open one folder, after the other
        if (!e.repeat && view.listing && view.cursor !== null) {
          void files.activate(tabId, view.listing.listing, view.cursor);
        }
        break;
      case "Backspace":
        void files.go(tabId, { to: "up" });
        break;
      case "F2":
        onrename();
        break;
      case "Delete":
        ondelete();
        break;
      case "ContextMenu":
        menuAtCursor();
        break;
      case "F10":
        if (!e.shiftKey) return;
        menuAtCursor();
        break;
      default:
        return;
    }
    e.preventDefault();
  }
</script>

<svelte:window bind:innerHeight={windowHeight} />

<div
  bind:this={grid}
  class="grid"
  class:on-row={activeRow !== undefined}
  role="grid"
  tabindex="0"
  aria-label="Files"
  aria-multiselectable="true"
  aria-busy={view.busy}
  aria-rowcount={rows.length + 1}
  aria-activedescendant={activeRow}
  onscroll={() => (top = grid!.scrollTop)}
  {onclick}
  {ondblclick}
  {oncontextmenu}
  {onkeydown}
>
  <div class="row head" role="row" aria-rowindex="1">
    {#each COLUMNS as column (column.key)}
      {@const sorted = view.sort.key === column.key}
      <div
        class="cell {column.key}"
        role="columnheader"
        aria-sort={sorted ? (view.sort.down ? "descending" : "ascending") : undefined}
      >
        <button type="button" onclick={() => files.sortBy(tabId, column.key)}>
          {column.label}
          {#if sorted}
            <span class="direction" class:down={view.sort.down}>
              <Icon name="up" size={12} />
            </span>
          {/if}
        </button>
      </div>
    {/each}
  </div>
  <div role="presentation" style:height="{first * ROW_HEIGHT}px"></div>
  {#each shown as { index, entry }, at (index)}
    {@const kind = KINDS[entry.kind]}
    <div
      id="{uid}-row-{index}"
      class="row entry"
      class:selected={view.selected.has(index)}
      class:cursor={view.cursor === index}
      role="row"
      aria-rowindex={first + at + 2}
      aria-selected={view.selected.has(index)}
      data-listing={view.listing?.listing}
      data-index={index}
    >
      <div class="cell name-cell" role="gridcell" title={entry.name}>
        <!-- a plain file needs no word; the other kinds are told apart by shape and name -->
        <span class="kind" role={kind ? "img" : "presentation"} aria-label={kind}>
          <Icon name={entry.kind === "other" ? "file" : entry.kind} size={14} />
        </span>
        <span class="name">{entry.name}</span>
      </div>
      <!-- a folder's own size says nothing about what is inside -->
      <div class="cell size" role="gridcell">
        {entry.kind === "folder" ? "" : formatSize(entry.size)}
      </div>
      <div class="cell modified" role="gridcell">{formatModified(entry.modified)}</div>
    </div>
  {/each}
  <div
    role="presentation"
    style:height="{Math.max(0, rows.length - first - shown.length) * ROW_HEIGHT}px"
  ></div>
  {#if rows.length === 0}
    <p class="empty">This folder is empty.</p>
  {/if}
</div>

<style>
  .grid {
    flex: 1 1 0;
    min-height: 0;
    overflow-x: hidden;
    overflow-y: auto;
    user-select: none;
    -webkit-user-select: none;
  }

  .row {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 72px 80px;
    align-items: center;
    height: var(--row-height-tree);
    white-space: nowrap;
  }

  .head {
    position: sticky;
    top: 0;
    z-index: 1;
    background: var(--color-bg);
    border-bottom: 1px solid var(--color-border);
    color: var(--color-text-muted);
    font-size: var(--text-sm);
  }

  .head button {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    width: 100%;
    height: 22px;
    padding: 0;
    border: 0;
    background: transparent;
    color: inherit;
    font: inherit;
    cursor: default;
  }

  .head button:hover {
    color: var(--color-text);
  }

  .head .size button {
    justify-content: flex-end;
  }

  .direction {
    display: flex;
  }

  .direction.down {
    transform: rotate(180deg);
  }

  .entry:hover {
    background: var(--color-hover);
  }

  /* as in the tree: the higher-contrast row, the ink bar and semibold */
  .entry.selected {
    background: var(--color-selection);
    box-shadow: inset 3px 0 0 var(--color-selection-bar);
    font-weight: var(--weight-strong);
  }

  /* the list has the focus; the outline says which row the keyboard is on, and only without such a
     row does the list itself carry the global outline */
  .grid.on-row:focus-visible {
    outline: none;
  }

  .grid:focus-visible .entry.cursor {
    outline: 1px solid var(--color-focus);
    outline-offset: -1px;
  }

  .cell {
    min-width: 0;
    padding: 0 var(--space-3);
    overflow: hidden;
  }

  .name-cell {
    display: flex;
    align-items: center;
    gap: var(--space-3);
  }

  .name-cell,
  .head .name {
    padding-left: var(--space-4);
  }

  .kind {
    display: flex;
    flex: none;
    color: var(--color-text-muted);
  }

  /* the spaces of a name are part of it */
  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: pre;
  }

  .entry .size,
  .entry .modified {
    color: var(--color-text-muted);
    font-size: var(--text-sm);
  }

  .entry.selected .size,
  .entry.selected .modified {
    color: var(--color-text);
  }

  .size {
    text-align: right;
  }

  .empty {
    margin: 0;
    padding: var(--space-5) var(--space-4);
    color: var(--color-text-muted);
    font-size: var(--text-sm);
  }
</style>
