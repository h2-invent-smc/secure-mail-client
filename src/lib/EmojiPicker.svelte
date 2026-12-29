<script lang="ts" module>
  // Zuletzt gewählt, nur für diese Sitzung.
  let recent = $state<string[]>([]);
</script>

<script lang="ts">
  // Emoji-Auswahl neben dem Eingabefeld: Gruppen, Suche mit deutschen Namen,
  // Pfeiltasten. Gezeichnet wird mit der Emoji-Schrift des Systems. Die Daten
  // (`scripts/emojis.mjs`) lädt die App erst beim Öffnen, nie aus dem Netz.
  import { onMount } from "svelte";
  import Icon from "./Icon.svelte";

  let { onpick, onclose }: { onpick: (emoji: string) => void; onclose: () => void } = $props();

  type Emoji = [emoji: string, name: string, tags: string];
  const TABS = ["😀", "👋", "🐶", "🍕", "🚗", "⚽", "💡", "❤️", "🏁"];
  const COLS = 8;

  let groups = $state.raw<{ name: string; emojis: Emoji[] }[]>([]);
  let tab = $state(recent.length ? -1 : 0);
  let query = $state("");
  let box = $state<HTMLElement | null>(null);
  let field = $state<HTMLInputElement | null>(null);

  onMount(() => {
    field?.focus();
    void import("./emojis.de.json").then((m) => (groups = m.default as { name: string; emojis: Emoji[] }[]));
  });

  const all = $derived(groups.flatMap((g) => g.emojis));
  const shown = $derived.by<{ name: string; emojis: Emoji[] }>(() => {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    if (words.length) {
      const hit = all.filter(([, n, t]) => words.every((w) => `${n} ${t}`.toLowerCase().includes(w)));
      return { name: hit.length ? "Treffer" : "Keine Treffer", emojis: hit.slice(0, 200) };
    }
    if (tab >= 0) return groups[tab] ?? { name: "", emojis: [] };
    return { name: "Zuletzt benutzt", emojis: recent.flatMap((r) => all.filter(([e]) => e === r)) };
  });

  function pick(e: string) {
    recent = [e, ...recent.filter((r) => r !== e)].slice(0, 24);
    onpick(e);
  }

  function key(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onclose();
      return;
    }
    const cells = [...(box?.querySelectorAll<HTMLButtonElement>(".grid button") ?? [])];
    const at = cells.indexOf(document.activeElement as HTMLButtonElement);
    if (at < 0) {
      if (e.key === "ArrowDown" && e.target === field) {
        e.preventDefault();
        cells[0]?.focus();
      } else if (e.key === "Enter" && e.target === field && query.trim() && shown.emojis[0]) {
        e.preventDefault();
        pick(shown.emojis[0][0]);
      }
      return;
    }
    const step = { ArrowRight: 1, ArrowLeft: -1, ArrowDown: COLS, ArrowUp: -COLS }[e.key];
    if (!step) return;
    e.preventDefault();
    if (at + step < 0) field?.focus();
    else cells[at + step]?.focus();
  }
</script>

<!-- svelte-ignore a11y_interactive_supports_focus -->
<div class="picker" role="dialog" aria-label="Emoji wählen" bind:this={box} onkeydown={key} data-testid="emoji-auswahl">
  <label class="search">
    <Icon name="search" size="s" />
    <span class="sr-only">Emoji suchen</span>
    <input type="search" placeholder="Emoji suchen" bind:value={query} bind:this={field} />
  </label>
  <div class="tabs" role="group" aria-label="Gruppen">
    <button type="button" aria-pressed={tab === -1 && !query} title="Zuletzt benutzt" aria-label="Zuletzt benutzt" onclick={() => ((tab = -1), (query = ""))}>🕘</button>
    {#each groups as g, i (g.name)}
      <button type="button" aria-pressed={tab === i && !query} title={g.name} aria-label={g.name} onclick={() => ((tab = i), (query = ""))}>{TABS[i]}</button>
    {/each}
  </div>
  <p class="name" role="status">{shown.name}</p>
  <div class="grid">
    {#each shown.emojis as [e, name], i (e)}
      <button type="button" title={name} aria-label={name} tabindex={i === 0 ? 0 : -1} onclick={() => pick(e)}>{e}</button>
    {/each}
  </div>
</div>

<style>
  .picker {
    display: grid;
    gap: var(--sp-2);
    width: 320px;
    padding: var(--sp-3);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-l);
    background: var(--bg-content);
    box-shadow: 0 8px 24px var(--bg-overlay);
  }
  .search {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    height: 28px;
    padding: 0 var(--sp-3);
    border-radius: var(--radius-pill);
    background: var(--bg-subtle);
    color: var(--text-2);
  }
  .search:focus-within {
    outline: 2px solid var(--focus);
  }
  .search input {
    all: unset;
    flex: 1;
    min-width: 0;
    font-size: var(--fs-s);
    color: var(--text);
  }
  .tabs {
    display: flex;
    justify-content: space-between;
    padding-bottom: var(--sp-2);
    border-bottom: 1px solid var(--line);
  }
  button {
    display: grid;
    place-items: center;
    min-width: 0;
    padding: 0;
    border: none;
    border-radius: var(--radius-s);
    background: none;
    color: var(--text);
    line-height: 1;
  }
  .tabs button {
    width: 28px;
    height: 28px;
    font-size: var(--fs-l);
  }
  .tabs button[aria-pressed="true"] {
    background: var(--accent-soft);
  }
  button:hover {
    background: var(--bg-hover);
  }
  .name {
    margin: 0;
    font-size: var(--fs-xs);
    color: var(--text-2);
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(8, 1fr);
    align-content: start;
    height: 208px;
    overflow-y: auto;
  }
  .grid button {
    height: 34px;
    font-size: var(--fs-title);
  }
</style>
