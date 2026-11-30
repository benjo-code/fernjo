<script lang="ts">
  import { untrack } from "svelte";
  import type { FilesStore } from "../files.svelte";
  import type { OverwriteAnswer } from "../types";

  let { files, titleOf }: { files: FilesStore; titleOf: (tabId: string) => string } = $props();

  const asked = $derived(files.nextQuestion());
  /** Changes with every question, also when the dialog stays for the next one. */
  const key = $derived(asked && `${asked.tabId}/${asked.question.id}`);

  const ANSWERS: [OverwriteAnswer, string][] = [
    ["replace", "Replace"],
    ["skip", "Skip"],
    ["replaceAll", "Replace all"],
    ["skipAll", "Skip all"],
    // "Cancel" alone would read as "close this question"
    ["cancel", "Cancel transfer"],
  ];

  const uid = $props.id();

  /** How long what was under way when the question came is given to pass, in milliseconds. */
  const QUIET_MS = 700;
  /** Until then a click of the pointer does not count (`performance.now()` time). */
  let quietUntil = 0;
  /** The question came while the user was elsewhere: keys wait for the pause too, and each one
   * starts it again. */
  let holdKeys = false;

  let dialog = $state<HTMLElement>();
  /** Where the focus was before the dialog came. */
  let opener: HTMLElement | null = null;

  $effect(() => {
    const root = dialog;
    if (!root) return;
    opener = document.activeElement as HTMLElement | null;
    return () => {
      const active = document.activeElement;
      if (!active || active === document.body || root.contains(active)) {
        opener?.focus?.({ preventScroll: true });
      }
    };
  });

  const skipButton = () => dialog?.querySelector<HTMLElement>('[data-answer="skip"]');

  // The question can appear at any time, so the next Enter may be meant for something else: it
  // starts on an answer (the harmless one) only when the user is at the file panel that asks, or
  // on an answer already. Otherwise the dialog itself has the focus and no key answers.
  $effect(() => {
    const root = dialog;
    if (!root || !key) return;
    untrack(() => {
      const active = document.activeElement;
      if (root.contains(active)) {
        if (active !== root) skipButton()?.focus();
        return;
      }
      const panel = opener?.closest("[data-files-panel]");
      const atPanel =
        panel?.getAttribute("data-files-panel") === asked!.tabId &&
        !opener!.matches("input, textarea");
      quietUntil = performance.now() + QUIET_MS;
      holdKeys = !atPanel;
      (atPanel ? skipButton() : root)?.focus();
    });
  });

  function answer(e: MouseEvent, chosen: OverwriteAnswer) {
    // the second click of a double click would answer a question that only just appeared, and so
    // would a click or a key that was on its way before (`detail` 0: a click made by a key)
    const early = performance.now() < quietUntil && (holdKeys || e.detail > 0);
    if (e.detail > 1 || early || !asked) return;
    void files.answer(asked.tabId, asked.job, asked.question.id, chosen);
  }

  function onkeydown(e: KeyboardEvent) {
    if (holdKeys && performance.now() < quietUntil) {
      // typed for what was there before ("Tab, Tab" for completion would reach "Replace all")
      e.preventDefault();
      e.stopPropagation();
      quietUntil = performance.now() + QUIET_MS;
    } else if (e.key === "Escape") {
      // vim and friends use it all the time: it must not decide anything about a transfer
      e.preventDefault();
      e.stopPropagation();
    } else if (e.key === "Enter" && e.repeat) {
      // a held Enter must not answer one question after the other
      e.preventDefault();
    } else if (e.key === "Tab") {
      // keep the focus inside; from the dialog itself, Tab reaches Skip first
      e.preventDefault();
      const buttons = [...dialog!.querySelectorAll("button")];
      const at = buttons.indexOf(document.activeElement as HTMLButtonElement);
      if (at < 0) (e.shiftKey ? buttons.at(-1) : skipButton())?.focus();
      else buttons.at((at + (e.shiftKey ? -1 : 1)) % buttons.length)?.focus();
    }
  }
</script>

{#if asked}
  <!-- a click beside the dialog must not move the focus to the page behind it -->
  <div
    class="overlay"
    role="presentation"
    onmousedown={(e) => {
      if (e.target === e.currentTarget) e.preventDefault();
    }}
  >
    <div
      bind:this={dialog}
      class="dialog"
      role="alertdialog"
      aria-modal="true"
      aria-labelledby="{uid}-title"
      aria-describedby="{uid}-detail"
      tabindex="-1"
      {onkeydown}
    >
      <h2 class="title" id="{uid}-title">
        {asked.question.linkTarget
          ? `“${asked.question.name}” is a link. The file it points to will be replaced.`
          : `“${asked.question.name}” already exists.`}
      </h2>
      <p class="detail" id="{uid}-detail">{titleOf(asked.tabId)} · {asked.label}</p>
      <div class="answers">
        {#each ANSWERS as [chosen, label] (chosen)}
          <button type="button" class="btn" data-answer={chosen} onclick={(e) => answer(e, chosen)}>
            {label}
          </button>
        {/each}
      </div>
    </div>
  </div>
{/if}

<style>
  /* above the other dialogs: the transfer stands still until this is answered */
  .overlay {
    position: fixed;
    inset: 0;
    z-index: 40;
    display: flex;
    align-items: center;
    justify-content: center;
    background: var(--color-overlay);
  }

  .dialog {
    width: 520px;
    max-width: calc(100vw - var(--space-6));
    max-height: calc(100vh - var(--space-6));
    overflow-y: auto;
    padding: var(--space-5);
    background: var(--color-surface-raised);
    border: 1px solid var(--color-border);
    border-radius: var(--radius-md);
    box-shadow: var(--shadow-raised);
    outline: none;
  }

  .title {
    margin: 0;
    font-size: var(--text-md);
    font-weight: var(--weight-strong);
    overflow-wrap: anywhere;
  }

  .detail {
    margin: var(--space-2) 0 0;
    color: var(--color-text-muted);
    font-size: var(--text-sm);
    overflow-wrap: anywhere;
  }

  .answers {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: var(--space-3);
    margin-top: var(--space-5);
  }

  /* the focused answer is what Enter presses, so it also shows when a click led here */
  .answers .btn:focus {
    outline: 1px solid var(--color-focus);
    outline-offset: -1px;
  }
</style>
