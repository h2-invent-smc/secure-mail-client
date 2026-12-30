<script lang="ts">
  // Reaktionen unter einer Nachricht; ein Klick setzt oder nimmt die eigene.
  import type * as api from "./api";

  let { reactions, name, onreact }: { reactions: api.ChatReaction[]; name: (id: string) => string; onreact: (key: string) => void } = $props();

  const who = (r: api.ChatReaction) => {
    const more = r.count - r.people.length;
    return r.people.map(name).join(", ") + (more > 0 ? ` und ${more} weitere` : "");
  };
</script>

<div class="reactions" role="group" aria-label="Reaktionen">
  {#each reactions as r (r.key)}
    <button type="button" class:own={r.own} aria-pressed={r.own} title={who(r)} aria-label={`${r.key}, ${r.count}: ${who(r)}`} onclick={() => onreact(r.key)} data-testid="reaktion">
      <span>{r.key}</span>{r.count}
    </button>
  {/each}
</div>

<style>
  .reactions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--sp-1);
  }
  button {
    display: flex;
    align-items: center;
    gap: var(--sp-1);
    min-width: 0;
    min-height: 0;
    max-width: 100%;
    padding: 2px var(--sp-2);
    border: 1px solid var(--line);
    border-radius: var(--radius-pill);
    background: var(--bg-content);
    color: var(--text);
    font-size: var(--fs-s);
    overflow-wrap: anywhere;
  }
  button.own {
    border-color: var(--accent);
    background: var(--accent-soft);
  }
</style>
