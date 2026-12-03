// View state for the panel sizes. Rust knows nothing about them: they are a per-device view
// preference, so localStorage holds them and every access is guarded (it can be blocked or corrupt).

export const LAYOUT_KEY = "fernjo.layout.v1";
export const SIDEBAR_DEFAULT = 300;
export const SIDEBAR_MIN = 240;
export const SIDEBAR_MAX = 560;
/** The header row of the properties panel: the smallest it can be. */
export const PANEL_MIN = 26;
/** Upper bound for a stored panel height before the window clamps it further. */
const PANEL_STORE_MAX = 4000;
/** The file panel right of a terminal: its first width, its smallest, and what the terminal keeps. */
export const FILES_DEFAULT = 420;
export const FILES_MIN = 300;
export const TERMINAL_MIN = 320;
const FILES_STORE_MAX = 4000;

/**
 * Tree rows kept visible while the panel is content-sized: the panel gives way first. 21 (not 23)
 * since the quick connect field took 36 px of fixed chrome: two rows (48 px) give that back, so
 * the panel has at least as much room at 1280x800 as before.
 */
export const TREE_ROWS_DEFAULT = 21;
/** Tree rows kept visible once the user has set a panel height: they chose the trade. */
export const TREE_ROWS_SIZED = 6;

/** Heights (px) of the sidebar's fixed rows around the tree; Sidebar.svelte's CSS produces them. */
export const SIDEBAR_CHROME = { head: 44, quickConnect: 36, foot: 37 } as const;
/**
 * What the tree slot's minimum leaves out of the window height: the fixed chrome, the panel's
 * header row (`PANEL_MIN`) and 13 px of slack. `.tree-slot` in Sidebar.svelte uses the same
 * number (`100vh - 156px`); a new fixed row in the sidebar means raising both.
 */
export const TREE_RESERVE = 156;

/**
 * The tree slot's minimum height. Sidebar.svelte mirrors it in CSS: `.tree-slot` is the default
 * (`panelSized` false), and `.panel-sized`, `.note-open` and `.bars-open` (a notice bar or the sync
 * line is shown) use the small one; the two must stay in step or the sidebar overflows.
 */
export function treeMinHeight(
  panelSized: boolean,
  rowHeight: number,
  viewportHeight: number,
): number {
  const rows = panelSized ? TREE_ROWS_SIZED : TREE_ROWS_DEFAULT;
  return Math.min(rowHeight * rows, viewportHeight - TREE_RESERVE);
}

/** The widest the sidebar may be in a window of this width. */
export function sidebarMax(viewportWidth: number): number {
  return Math.max(SIDEBAR_MIN, Math.min(SIDEBAR_MAX, Math.floor(viewportWidth / 2)));
}

export function clampSidebarWidth(value: number, viewportWidth: number): number {
  if (!Number.isFinite(value)) return SIDEBAR_DEFAULT;
  return Math.round(Math.min(sidebarMax(viewportWidth), Math.max(SIDEBAR_MIN, value)));
}

/**
 * `available` is the sidebar height minus the fixed chrome (filter, notices, footer), `treeMin`
 * the tree slot's minimum height. The panel never gets so tall that the tree drops below it.
 */
export function clampPanelHeight(value: number, available: number, treeMin: number): number {
  const max = Math.max(PANEL_MIN, available - treeMin);
  if (!Number.isFinite(value)) return PANEL_MIN;
  return Math.round(Math.min(max, Math.max(PANEL_MIN, value)));
}

/**
 * The file panel's width in a session area this wide. The terminal comes first: in an area too
 * narrow for both minimums the panel gets what is left over, down to nothing.
 */
export function clampFilesWidth(px: number, areaWidth: number): number {
  const wanted = Number.isFinite(px) ? Math.max(FILES_MIN, px) : FILES_DEFAULT;
  return Math.max(0, Math.round(Math.min(wanted, areaWidth - TERMINAL_MIN)));
}

const isSize = (v: unknown, min: number, max: number): v is number =>
  typeof v === "number" && Number.isFinite(v) && v >= min && v <= max;

export class LayoutStore {
  sidebarWidth = $state(SIDEBAR_DEFAULT);
  /** `null`: the panel is as tall as its content, as before this setting existed. */
  propertiesHeight = $state<number | null>(null);
  /** The stored width of the file panel; `clampFilesWidth` fits it into the window. */
  filesWidth = $state(FILES_DEFAULT);
  viewportWidth = $state(typeof window === "undefined" ? 1280 : window.innerWidth);

  constructor() {
    try {
      const raw = localStorage.getItem(LAYOUT_KEY);
      if (raw === null) return;
      const v: unknown = JSON.parse(raw);
      if (typeof v !== "object" || v === null) return;
      const o = v as Record<string, unknown>;
      if (isSize(o.sidebarWidth, SIDEBAR_MIN, SIDEBAR_MAX)) this.sidebarWidth = o.sidebarWidth;
      if (isSize(o.propertiesHeight, PANEL_MIN, PANEL_STORE_MAX)) {
        this.propertiesHeight = o.propertiesHeight;
      }
      if (isSize(o.filesWidth, FILES_MIN, FILES_STORE_MAX)) this.filesWidth = o.filesWidth;
    } catch {
      // blocked or corrupt storage: the defaults stay
    }
  }

  /** The width the shell actually uses: the stored one, held inside what this window allows. */
  get effectiveSidebarWidth(): number {
    return clampSidebarWidth(this.sidebarWidth, this.viewportWidth);
  }

  setSidebarWidth(px: number): void {
    this.sidebarWidth = clampSidebarWidth(px, SIDEBAR_MAX * 2);
    this.#save();
  }

  setPropertiesHeight(px: number | null): void {
    this.propertiesHeight =
      px === null || !Number.isFinite(px)
        ? null
        : Math.round(Math.min(PANEL_STORE_MAX, Math.max(PANEL_MIN, px)));
    this.#save();
  }

  setFilesWidth(px: number): void {
    this.filesWidth = Number.isFinite(px)
      ? Math.round(Math.min(FILES_STORE_MAX, Math.max(FILES_MIN, px)))
      : FILES_DEFAULT;
    this.#save();
  }

  resetFilesWidth(): void {
    this.setFilesWidth(FILES_DEFAULT);
  }

  resetSidebarWidth(): void {
    this.setSidebarWidth(SIDEBAR_DEFAULT);
  }

  resetPropertiesHeight(): void {
    this.setPropertiesHeight(null);
  }

  #save(): void {
    try {
      localStorage.setItem(
        LAYOUT_KEY,
        JSON.stringify({
          sidebarWidth: this.sidebarWidth,
          propertiesHeight: this.propertiesHeight,
          filesWidth: this.filesWidth,
        }),
      );
    } catch {
      // the size only lasts for this run
    }
  }
}
