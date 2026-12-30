<script lang="ts">
  // Ausgewählte Dateien über dem Eingabefeld, vor dem Senden.
  import * as api from "./api";
  import { draw, picture } from "./chatFiles";
  import { size } from "./format";
  import Icon from "./Icon.svelte";

  let { picks, onremove }: { picks: api.ChatPick[]; onremove: (id: number) => void } = $props();

  function preview(canvas: HTMLCanvasElement, id: number) {
    void api
      .chatPickView(id)
      .then((b) => draw(canvas, picture(b)))
      .catch(() => {});
  }
</script>

{#if picks.length}
  <ul aria-label="Dateien zum Senden" data-testid="chat-auswahl">
    {#each picks as p (p.id)}
      <li>
        {#if p.picture}<canvas use:preview={p.id}></canvas>{:else}<Icon name="note" />{/if}
        <span><b>{p.name}</b><span>{size(p.size)}</span></span>
        <button type="button" class="iconbtn" title="Entfernen" aria-label={`${p.name} entfernen`} onclick={() => onremove(p.id)}><Icon name="close" size="s" /></button>
      </li>
    {/each}
  </ul>
{/if}

<style>
  ul {
    display: flex;
    flex-wrap: wrap;
    gap: var(--sp-2);
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    max-width: 260px;
    padding: var(--sp-1) var(--sp-2);
    border: 1px solid var(--line);
    border-radius: var(--radius-m);
    background: var(--bg-subtle);
  }
  canvas {
    width: 40px;
    height: 40px;
    object-fit: cover;
    border-radius: var(--radius-m);
  }
  li > span {
    display: grid;
    min-width: 0;
    font-size: var(--fs-s);
  }
  li span span {
    color: var(--text-2);
  }
  b {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
