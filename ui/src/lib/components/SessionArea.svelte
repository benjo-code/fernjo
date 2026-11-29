<script lang="ts">
  import type { FilesStore } from "../files.svelte";
  import { clampFilesWidth, FILES_MIN, type LayoutStore } from "../layout.svelte";
  import RdpView from "../rdp/RdpView.svelte";
  import type { SessionStore } from "../sessions.svelte";
  import TerminalView from "../terminal/TerminalView.svelte";
  import type { TerminalSettings } from "../types";
  import type { VaultStore } from "../vault.svelte";
  import FilePanel from "./FilePanel.svelte";
  import Icon from "./Icon.svelte";
  import Lamp from "./Lamp.svelte";
  import SessionPrompt from "./SessionPrompt.svelte";
  import Splitter from "./Splitter.svelte";

  let {
    sessions,
    vault,
    settings,
    hidden = false,
    files,
    layout,
  }: {
    sessions: SessionStore;
    /** For the inline unlock prompt of a tab that waits for the vault. */
    vault: VaultStore;
    settings: TerminalSettings;
    /** Another view (the vault manager) covers the area; the terminals stay mounted behind it. */
    hidden?: boolean;
    /** The file panels of the SSH tabs; the panel needs `layout` for its width. */
    files?: FilesStore;
    layout?: LayoutStore;
  } = $props();

  const terminals = $state<Record<string, ReturnType<typeof TerminalView> | null>>({});

  export function focusTerminal(tabId: string) {
    terminals[tabId]?.focus();
  }

  // what the shell's grid leaves beside the sidebar
  const areaWidth = $derived(layout ? layout.viewportWidth - layout.effectiveSidebarWidth : 0);
  const filesMax = $derived(clampFilesWidth(areaWidth, areaWidth));
  const filesWidth = $derived(layout ? clampFilesWidth(layout.filesWidth, areaWidth) : 0);
</script>

<div class="area" class:hidden>
  {#each sessions.tabs as tab (tab.id)}
    <div class="pane" class:inactive={hidden || tab.id !== sessions.activeId}>
      <!-- The reason a tab dropped (the tab itself only shows the mark and its title). It sits above
           the terminal's box instead of over it, so the terminal never loses lines under the bar:
           the box shrinks when the bar appears and grows when it goes, and the ResizeObserver in
           TerminalView refits either way. -->
      {#if !hidden && tab.id === sessions.activeId && tab.state === "disconnected"}
        <div class="dropped" role="status">
          <Lamp state="dropped" />
          <span class="reason">{tab.detail ?? "Disconnected"}</span>
          <button
            type="button"
            class="reconnect"
            aria-label={`Reconnect ${tab.title}`}
            onclick={() => sessions.reconnect(tab.id)}
          >
            <Icon name="reconnect" size={12} />
            Reconnect
          </button>
        </div>
      {/if}
      <div class="row">
        <div class="body">
          {#if tab.protocol === "rdp"}
            <RdpView
              {tab}
              {sessions}
              visible={!hidden && tab.id === sessions.activeId}
              locked={tab.state === "needsVault" || tab.prompt !== null}
            />
          {:else}
            <TerminalView
              bind:this={terminals[tab.id]}
              {tab}
              {sessions}
              {settings}
              visible={!hidden && tab.id === sessions.activeId}
              locked={tab.state === "needsVault" || tab.prompt !== null}
            />
          {/if}
        </div>
        <!-- Only the tab in front has its panel in the page: what it shows lives in the store, and
             a drop can only land on a panel that is seen. -->
        {#if files && layout && !hidden && tab.id === sessions.activeId && tab.protocol === "ssh" && files.of(tab.id).open}
          <div class="divider">
            <Splitter
              orientation="vertical"
              invert
              label="Resize the file panel"
              value={filesWidth}
              min={Math.min(FILES_MIN, filesMax)}
              max={filesMax}
              onchange={(px) => layout.setFilesWidth(px)}
              onreset={() => layout.resetFilesWidth()}
            />
          </div>
          <div class="side" style:width="{filesWidth}px">
            <FilePanel tabId={tab.id} {files} />
          </div>
        {/if}
      </div>
      <!-- Only the tab in front shows its prompt, so it can take the keyboard when it appears (a
           prompt of another tab waits, and typed text is not kept across a tab switch). -->
      {#if !hidden && tab.id === sessions.activeId}
        <SessionPrompt {tab} {sessions} {vault} />
      {/if}
    </div>
  {/each}
</div>

<style>
  .area {
    position: relative;
    flex: 1 1 0;
    min-height: 0;
    background: var(--term-bg);
  }

  .area.hidden {
    display: none;
  }

  .pane {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
  }

  /* under the bar: the session, and the file panel right of it when it is open */
  .row {
    display: flex;
    flex: 1 1 0;
    min-height: 0;
  }

  /* the terminal's own box: what the file panel leaves */
  .body {
    position: relative;
    flex: 1 1 0;
    min-width: 0;
    min-height: 0;
  }

  /* takes no room; the splitter's hit area hangs over the panel's left edge */
  .divider {
    position: relative;
    flex: none;
    width: 0;
  }

  .side {
    flex: none;
    min-width: 0;
    min-height: 0;
  }

  .dropped {
    display: flex;
    flex: none;
    align-items: center;
    gap: var(--space-3);
    padding: var(--space-2) var(--space-3);
    background: var(--color-sidebar);
    border-bottom: 1px solid var(--color-border);
    color: var(--color-text);
    font-size: var(--text-sm);
  }

  .reason {
    flex: 1 1 0;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* outlined, not yellow: the tab's own icon button is the one yellow key (One Key Rule) */
  .reconnect {
    display: flex;
    flex: none;
    align-items: center;
    gap: var(--space-2);
    height: 20px;
    padding: 0 var(--space-3) 0 var(--space-2);
    border: 1px solid var(--color-border-strong);
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--color-text);
    font: inherit;
    font-size: var(--text-xs);
    cursor: default;
  }

  .reconnect:hover {
    background: var(--color-hover);
  }

  /* an empty box would still catch the pointer above the active terminal */
  .pane.inactive {
    display: none;
  }
</style>
