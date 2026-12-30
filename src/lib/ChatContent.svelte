<script lang="ts">
  // Formatierter Inhalt einer Nachricht. Der Kern liefert nur Elemente aus
  // fester Auswahl; hier entsteht nie HTML aus fremdem Text.
  import type { ChatElement, ChatNode } from "./api";
  import Icon from "./Icon.svelte";

  let {
    nodes,
    onlink,
    oncopy,
  }: { nodes: ChatNode[]; onlink: (e: ChatElement) => void; oncopy: (code: string) => void } = $props();
</script>

{#snippet list(l: ChatNode[])}
  {#each l as n, i (i)}{#if typeof n === "string"}{n}{:else}{@render element(n)}{/if}{/each}
{/snippet}

{#snippet element(e: ChatElement)}
  {#if e.t === "pre"}
    <figure class="code">
      <figcaption>
        <span>{e.lang ?? "Code"}</span>
        <button type="button" onclick={() => oncopy(e.code ?? "")} title="Code kopieren" aria-label="Code kopieren" data-testid="code-kopieren"><Icon name="copy" size="s" /> Kopieren</button>
      </figcaption>
      <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
      <pre tabindex="0"><code>{e.code}</code></pre>
    </figure>
  {:else if e.t === "a"}
    <button type="button" class="lnk" title={e.href} onclick={() => onlink(e)} data-testid="chat-link">{@render list(e.c ?? [])}</button>
  {:else if e.t === "mention"}<span class="mention" title={e.id}>{@render list(e.c ?? [])}</span>
  {:else if e.t === "br"}<br />
  {:else if e.t === "hr"}<hr />
  {:else if e.t === "ol"}<ol start={e.start ?? 1}>{@render list(e.c ?? [])}</ol>
  {:else if e.t === "table"}<div class="table"><table>{@render list(e.c ?? [])}</table></div>
  {:else}<svelte:element this={e.t}>{@render list(e.c ?? [])}</svelte:element>{/if}
{/snippet}

<div class="content">{@render list(nodes)}</div>

<style>
  .content {
    min-width: 0;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: text;
  }
  .content :global(:is(p, ul, ol, blockquote, h1, h2, h3, h4, h5, h6)) {
    margin: 0 0 var(--sp-2);
  }
  .content > :global(:last-child) {
    margin-bottom: 0;
  }
  .content :global(:is(h1, h2, h3, h4, h5, h6)) {
    font-size: var(--fs-m);
    font-weight: 600;
  }
  .content :global(h1) {
    font-size: var(--fs-l);
  }
  .content :global(:is(ul, ol)) {
    padding-left: var(--sp-5);
  }
  .content :global(li > :is(p, ul, ol)) {
    margin: 0;
  }
  .content :global(blockquote) {
    padding-left: var(--sp-2);
    border-left: 2px solid currentcolor;
  }
  .content :global(:not(pre) > code) {
    padding: 0 3px;
    border-radius: var(--radius-s);
    background: color-mix(in srgb, currentcolor 12%, transparent);
    font-size: 0.92em;
  }
  hr {
    margin: var(--sp-2) 0;
    border: none;
    border-top: 1px solid currentcolor;
  }
  .lnk {
    display: inline;
    min-height: 0;
    padding: 0;
    border: none;
    background: none;
    color: inherit;
    font: inherit;
    text-align: left;
    text-decoration: underline;
    white-space: inherit;
    overflow-wrap: anywhere;
    cursor: pointer;
  }
  .mention {
    font-weight: 600;
  }
  .code {
    white-space: normal;
    margin: 0 0 var(--sp-2);
    min-width: 0;
    overflow: hidden;
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-m);
    background: var(--bg-content);
    color: var(--text);
  }
  figcaption {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--sp-3);
    padding: 2px var(--sp-2);
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-xs);
    color: var(--text-2);
  }
  figcaption button {
    display: flex;
    align-items: center;
    gap: var(--sp-1);
    min-height: 22px;
    padding: 0 var(--sp-1);
    border: none;
    background: none;
    color: var(--link);
    font-size: inherit;
    font-weight: 400;
  }
  pre {
    max-height: 420px;
    margin: 0;
    padding: var(--sp-2);
    overflow: auto;
    white-space: pre;
    overflow-wrap: normal;
    font-size: var(--fs-s);
    line-height: 1.45;
    tab-size: 4;
  }
  .table {
    max-width: 100%;
    margin-bottom: var(--sp-2);
    overflow-x: auto;
  }
  .table :global(:is(th, td)) {
    padding: 2px var(--sp-2);
    border: 1px solid currentcolor;
    text-align: left;
    vertical-align: top;
  }
  table {
    border-collapse: collapse;
    white-space: normal;
  }
</style>
