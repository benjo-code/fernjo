<script lang="ts">
  let { state }: { state: "question" | "busy" } = $props();

  const label = $derived(
    state === "question" ? "A transfer is waiting for your answer" : "Transfers running",
  );
</script>

<!-- One shape per state, as with the lamps, but in ink: filled dot for a question, ring for work. -->
<span class="mark" data-transfers={state} role="img" aria-label={label} title={label}></span>

<style>
  .mark {
    box-sizing: border-box;
    display: block;
    flex: none;
    width: var(--space-3);
    height: var(--space-3);
    border: 1.5px solid var(--color-text-muted);
    border-radius: 50%;
  }

  [data-transfers="question"] {
    border-color: var(--color-text);
    background: var(--color-text);
  }
</style>
