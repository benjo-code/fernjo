<script lang="ts">
  import type { FilesStore } from "../files.svelte";
  import { formatSize } from "../files-text";
  import type { OverwriteAnswer, TransferJob } from "../types";
  import Icon from "./Icon.svelte";

  let { tabId, files }: { tabId: string; files: FilesStore } = $props();

  const jobs = $derived(files.of(tabId).jobs);
  const unfinished = (job: TransferJob) => job.state === "waiting" || job.state === "running";
  const anyFinished = $derived(jobs.some((job) => !unfinished(job)));

  const ANSWERS: [OverwriteAnswer, string][] = [
    ["replace", "Replace"],
    ["skip", "Skip"],
    ["replaceAll", "Replace all"],
    ["skipAll", "Skip all"],
    ["cancel", "Cancel"],
  ];

  /** How far a running job is: items for a delete, else bytes; `max` 0 while that is unknown. */
  function progressOf(job: TransferJob): { done: number; max: number; text: string } {
    if (job.op === "delete") {
      const { filesDone: done, filesTotal: max } = job;
      return { done, max, text: max ? `${done} of ${max} items` : "Preparing…" };
    }
    const { bytesDone: done, bytesTotal: max } = job;
    const known = max > 0 || job.filesTotal > 0;
    return {
      done,
      max,
      text: known ? `${formatSize(done)} of ${formatSize(max)}` : "Preparing…",
    };
  }

  const problemsOf = (job: TransferJob) => job.report.length + job.moreLines;
  const counted = (n: number) => (n === 1 ? "1 problem" : `${n} problems`);

  let root = $state<HTMLElement>();

  /**
   * A question that appears takes the focus (on Skip) only from inside the panel: pulled out of the
   * terminal, an Enter meant for the shell would answer it. A field being typed in keeps it too.
   */
  function asked(node: HTMLElement) {
    const panel = node.closest("[data-files-panel]") ?? root;
    const active = document.activeElement;
    if (panel?.contains(active) && !active?.matches("input, textarea")) {
      node.querySelector<HTMLElement>('[data-answer="skip"]')?.focus({ preventScroll: true });
    }
    node.scrollIntoView?.({ block: "nearest" });
  }

  function answer(e: MouseEvent, job: TransferJob, question: number, chosen: OverwriteAnswer) {
    // the second click of a double click would answer a question that only just appeared
    if (e.detail > 1) return;
    const button = e.currentTarget as HTMLElement;
    // the buttons go with the answer; the focus waits on the job, so the next question gets it
    if (button.contains(document.activeElement)) {
      button.closest<HTMLElement>("[data-job]")?.focus({ preventScroll: true });
    }
    void files.answer(tabId, job.id, question, chosen);
  }

  /** A held Enter must not answer one question after the other. */
  function onanswerkeydown(e: KeyboardEvent) {
    if (e.key === "Enter" && e.repeat) e.preventDefault();
  }
</script>

{#if jobs.length > 0}
  <section bind:this={root} class="transfers" aria-label="Transfers">
    <div class="head">
      <span class="heading">Transfers</span>
      {#if anyFinished}
        <button type="button" class="tool" onclick={() => void files.clearFinished(tabId)}>
          Clear finished
        </button>
      {/if}
    </div>
    <ul class="jobs">
      {#each jobs as job (job.id)}
        <li class="job" data-job={job.id} tabindex="-1">
          <div class="line">
            <span class="label">{job.label}</span>
            {#if unfinished(job)}
              <button
                type="button"
                class="tool icon-only"
                aria-label={`Cancel ${job.label}`}
                title="Cancel"
                onclick={() => void files.cancel(tabId, job.id)}
              >
                <Icon name="close" size={12} />
              </button>
            {/if}
          </div>
          {#if job.state === "waiting"}
            <p class="status">Waiting</p>
          {:else if job.state === "running"}
            {@const progress = progressOf(job)}
            <!-- two elements: a bar without a value is "under way", one set to 0 is not -->
            {#if progress.max > 0}
              <progress
                aria-label={`Progress of ${job.label}`}
                value={progress.done}
                max={progress.max}
              ></progress>
            {:else}
              <progress aria-label={`Progress of ${job.label}`}></progress>
            {/if}
            <p class="status running">
              <span class="amount">{progress.text}</span>
              <span class="current" title={job.current}>{job.current}</span>
            </p>
          {:else}
            {#if job.state === "failed"}
              <p class="error">
                <Icon name="alert" size={14} />
                <span>{job.error ?? "Failed"}</span>
              </p>
            {:else if job.state === "cancelled"}
              <p class="status">Cancelled</p>
            {:else if problemsOf(job) === 0}
              <p class="status">Done</p>
            {/if}
            {#if problemsOf(job) > 0}
              <details class="report">
                <summary>
                  {job.state === "done" ? "Done, " : ""}{counted(problemsOf(job))}
                </summary>
                <ul>
                  {#each job.report as line, index (index)}
                    <li>{line}</li>
                  {/each}
                </ul>
                {#if job.moreLines > 0}<p>and {job.moreLines} more</p>{/if}
              </details>
            {/if}
          {/if}
          {#if job.question}
            {@const question = job.question}
            {#key question.id}
              <div class="question" role="alert" data-question use:asked>
                <p>
                  {question.linkTarget
                    ? `“${question.name}” is a link. The file it points to will be replaced.`
                    : `“${question.name}” already exists.`}
                </p>
                <div class="answers">
                  {#each ANSWERS as [chosen, label] (chosen)}
                    <button
                      type="button"
                      class="tool"
                      data-answer={chosen}
                      onkeydown={onanswerkeydown}
                      onclick={(e) => answer(e, job, question.id, chosen)}
                    >
                      {label}
                    </button>
                  {/each}
                </div>
              </div>
            {/key}
          {/if}
        </li>
      {/each}
    </ul>
  </section>
{/if}

<style>
  /* at the foot of the panel; many jobs scroll here and leave the file list its room */
  .transfers {
    flex: 0 1 auto;
    max-height: 50%;
    min-height: 0;
    margin-top: auto;
    overflow-y: auto;
    border-top: 1px solid var(--color-border);
    font-size: var(--text-sm);
  }

  .head {
    position: sticky;
    top: 0;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
    min-height: 26px;
    padding: var(--space-2) var(--space-3) var(--space-2) var(--space-4);
    background: var(--color-bg);
    border-bottom: 1px solid var(--color-border);
  }

  .heading {
    font-weight: var(--weight-strong);
  }

  .jobs {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .job {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    padding: var(--space-2) var(--space-3) var(--space-3) var(--space-4);
    border-bottom: 1px solid var(--color-border);
  }

  .job:last-child {
    border-bottom: 0;
  }

  .line {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    min-height: 22px;
  }

  .label {
    flex: 1 1 0;
    min-width: 0;
    overflow-wrap: anywhere;
    font-weight: var(--weight-medium);
  }

  .tool {
    flex: none;
    height: 22px;
    padding: 0 var(--space-3);
    border: 1px solid var(--color-border-strong);
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--color-text);
    font: inherit;
    font-weight: var(--weight-medium);
    cursor: default;
  }

  .tool:hover {
    background: var(--color-hover);
  }

  .icon-only {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 22px;
    padding: 0;
    border-color: transparent;
  }

  p {
    margin: 0;
  }

  .status {
    color: var(--color-text-muted);
  }

  .running {
    display: flex;
    gap: var(--space-4);
    min-width: 0;
  }

  .amount {
    flex: none;
  }

  .current {
    flex: 1 1 0;
    min-width: 0;
    overflow: hidden;
    text-align: right;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* ink, not the yellow key */
  progress {
    appearance: none;
    -webkit-appearance: none;
    width: 100%;
    height: var(--space-2);
    border: 0;
    border-radius: var(--radius-sm);
    overflow: hidden;
    background: var(--color-selection);
  }

  progress::-webkit-progress-bar {
    background: var(--color-selection);
  }

  progress::-webkit-progress-value {
    background: var(--color-selection-bar);
  }

  progress::-moz-progress-bar {
    background: var(--color-selection-bar);
  }

  .error {
    display: flex;
    gap: var(--space-3);
    color: var(--color-danger);
    overflow-wrap: anywhere;
  }

  .report {
    color: var(--color-text-muted);
    overflow-wrap: anywhere;
  }

  .report summary {
    color: var(--color-text);
    cursor: default;
  }

  .report ul {
    margin: var(--space-2) 0 0;
    padding: 0 0 0 var(--space-5);
    user-select: text;
  }

  .question {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    padding: var(--space-3);
    /* scrolled into view, it stays clear of the sticky head */
    scroll-margin-top: calc(var(--space-6) + var(--space-3));
    background: var(--color-surface);
    border: 1px solid var(--color-border-strong);
    border-radius: var(--radius-sm);
    overflow-wrap: anywhere;
  }

  .answers {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-3);
  }
</style>
