<script lang="ts">
  // Einstellungen → Regeln & Makros: Regeln laufen von selbst, Makros auf
  // Wunsch. Beide Listen teilen sich einen Reiter.
  import MacrosSettings from "./MacrosSettings.svelte";
  import RulesSettings from "./RulesSettings.svelte";

  type View = "regeln" | "makros";
  let { initial = "regeln" }: { initial?: View } = $props();
  // svelte-ignore state_referenced_locally
  let view = $state<View>(initial);
  const VIEWS: { id: View; label: string }[] = [
    { id: "regeln", label: "Regeln (automatisch)" },
    { id: "makros", label: "Makros (auf Klick)" },
  ];

  function key(e: KeyboardEvent) {
    if (e.key !== "ArrowRight" && e.key !== "ArrowLeft") return;
    e.preventDefault();
    view = view === "regeln" ? "makros" : "regeln";
    (e.currentTarget as HTMLElement).querySelector<HTMLElement>(`[data-view="${view}"]`)?.focus();
  }
</script>

<div class="bar">
  <div class="seg" role="radiogroup" aria-label="Regeln oder Makros" tabindex="-1" onkeydown={key}>
    {#each VIEWS as v (v.id)}
      <button type="button" role="radio" aria-checked={view === v.id} tabindex={view === v.id ? 0 : -1} data-view={v.id} onclick={() => (view = v.id)}>{v.label}</button>
    {/each}
  </div>
</div>
{#if view === "regeln"}<RulesSettings />{:else}<MacrosSettings />{/if}

<style>
  .bar {
    flex: none;
    display: flex;
    justify-content: center;
    padding: var(--sp-2) var(--sp-4);
    border-bottom: 1px solid var(--line);
  }
  .seg {
    display: flex;
    gap: 2px;
    padding: 2px;
    border-radius: var(--radius-m);
    background: var(--bg-subtle);
  }
  .seg button {
    border: 0;
    background: transparent;
    color: var(--text);
    font-size: var(--fs-s);
    padding: 3px var(--sp-3);
    border-radius: calc(var(--radius-m) - 2px);
    min-height: 24px;
  }
  .seg button[aria-checked="true"] {
    background: var(--bg-content);
    box-shadow: var(--shadow-s);
    font-weight: 600;
  }
</style>
