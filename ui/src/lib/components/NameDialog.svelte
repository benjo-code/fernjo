<script lang="ts">
  let {
    title,
    confirmLabel,
    initial = "",
    onSubmit,
    onCancel,
  }: {
    title: string;
    confirmLabel: string;
    /** What the field starts with (the current name, when renaming). */
    initial?: string;
    /** The name as typed; spaces are part of a file name. Never called with an empty one. */
    onSubmit: (name: string) => void;
    onCancel: () => void;
  } = $props();

  const uid = $props.id();

  // a copy on purpose: the field is the user's from here on
  // svelte-ignore state_referenced_locally
  let name = $state(initial);
  let dialog = $state<HTMLElement>();
  let input = $state<HTMLInputElement>();

  $effect(() => {
    const root = dialog;
    if (!root) return;
    const opener = document.activeElement as HTMLElement | null;
    input?.focus();
    input?.select();
    return () => {
      const active = document.activeElement;
      if (!active || active === document.body || root.contains(active)) opener?.focus?.();
    };
  });

  function onsubmit(e: SubmitEvent) {
    e.preventDefault();
    if (name !== "") onSubmit(name);
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onCancel();
    } else if (e.key === "Tab") {
      // keep focus inside the dialog
      e.preventDefault();
      const all = [...dialog!.querySelectorAll<HTMLElement>("input, button:not(:disabled)")];
      const index = all.indexOf(document.activeElement as HTMLElement);
      const next = e.shiftKey ? index - 1 + all.length : index + 1;
      all[next % all.length]?.focus();
    }
  }
</script>

<!-- a click beside the dialog must not move the focus to the page behind it, where Escape would
     be lost and Tab could reach the terminal -->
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
    role="dialog"
    aria-modal="true"
    aria-labelledby="{uid}-title"
    tabindex="-1"
    {onkeydown}
  >
    <form {onsubmit}>
      <h2 class="title" id="{uid}-title">{title}</h2>
      <input
        bind:this={input}
        type="text"
        aria-label="Name"
        autocomplete="off"
        autocapitalize="off"
        spellcheck="false"
        bind:value={name}
      />
      <div class="actions">
        <button type="button" class="btn" onclick={onCancel}>Cancel</button>
        <button type="submit" class="btn primary" disabled={name === ""}>{confirmLabel}</button>
      </div>
    </form>
  </div>
</div>

<style>
  .overlay {
    position: fixed;
    inset: 0;
    z-index: 30;
    display: flex;
    align-items: center;
    justify-content: center;
    background: var(--color-overlay);
  }

  .dialog {
    width: 360px;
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

  /* it can hold a file name from the server, which may be one long word: shown as it is, and
     when it is very long it scrolls here, so the field and the buttons stay in the window */
  .title {
    max-height: 40vh;
    margin: 0 0 var(--space-4);
    overflow-y: auto;
    font-size: var(--text-md);
    font-weight: var(--weight-strong);
    overflow-wrap: anywhere;
    white-space: pre-wrap;
  }

  input {
    width: 100%;
    height: 32px;
    padding: 0 var(--space-3);
    border: 1px solid var(--color-border-input);
    border-radius: var(--radius-sm);
    background: var(--color-surface);
    color: var(--color-text);
    font: inherit;
  }

  .actions {
    display: flex;
    justify-content: flex-end;
    gap: var(--space-3);
    margin-top: var(--space-5);
  }

  /* the dialog's one action */
  .primary {
    border-color: var(--color-accent);
    background: var(--color-accent);
    color: var(--color-accent-text);
  }

  .primary:hover {
    background: var(--color-accent);
  }

  .primary:disabled {
    border-color: var(--color-border);
    background: transparent;
    color: var(--color-text-muted);
  }
</style>
