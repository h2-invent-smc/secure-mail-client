<script lang="ts">
  // Schneller Wechsel zwischen Räumen (Strg/⌘ + K): tippen, Pfeiltasten, Enter.
  import type { RoomStore } from "./chatRooms.svelte";
  import ChatAvatar from "./ChatAvatar.svelte";
  import { focusNow } from "./focus";

  let { store, onclose }: { store: RoomStore; onclose: () => void } = $props();

  let query = $state("");
  let at = $state(0);
  const list = $derived.by(() => {
    const q = query.trim().toLowerCase();
    const fit = store.list.filter((r) => r.id !== store.id && r.name.toLowerCase().includes(q));
    // Wortanfänge zuerst, sonst nach der letzten Nachricht.
    const first = (n: string) => (q && ` ${n.toLowerCase()}`.includes(` ${q}`) ? 0 : 1);
    return fit.sort((a, b) => first(a.name) - first(b.name)).slice(0, 9);
  });
  $effect(() => {
    void query;
    at = 0;
  });
  function open(id: string | undefined) {
    if (!id) return;
    onclose();
    void store.open(id);
  }
  function key(e: KeyboardEvent) {
    const n = list.length || 1;
    if (e.key === "ArrowDown") at = (at + 1) % n;
    else if (e.key === "ArrowUp") at = (at + n - 1) % n;
    else if (e.key === "Enter") open(list[at]?.id);
    else if (e.key === "Escape") onclose();
    else return;
    e.preventDefault();
  }
</script>

<div class="modal-backdrop" role="presentation" onpointerdown={(e) => e.target === e.currentTarget && onclose()}>
  <div class="modal" role="dialog" aria-modal="true" aria-label="Zu Raum wechseln" data-testid="chat-wechsel">
    <input
      type="search"
      placeholder="Zu Raum oder Person wechseln"
      aria-label="Zu Raum oder Person wechseln"
      role="combobox"
      aria-expanded="true"
      aria-controls="wechsel-liste"
      aria-activedescendant={list[at] ? `wechsel-${at}` : undefined}
      bind:value={query}
      onkeydown={key}
      use:focusNow
    />
    <ul id="wechsel-liste" role="listbox" aria-label="Räume">
      {#each list as r, n (r.id)}
        <!-- svelte-ignore a11y_click_events_have_key_events -->
        <li id="wechsel-{n}" role="option" aria-selected={n === at} onclick={() => open(r.id)}>
          <ChatAvatar {store} id={r.id} name={r.name} uri={r.avatar} size="s" />
          <span>{r.name}</span>
          {#if r.unread}<b>{r.unread}</b>{/if}
        </li>
      {:else}
        <li class="hint" role="presentation">Kein Raum mit diesem Namen.</li>
      {/each}
    </ul>
  </div>
</div>

<style>
  ul {
    display: grid;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li[role="option"] {
    display: flex;
    align-items: center;
    gap: var(--sp-3);
    padding: var(--sp-2);
    border-radius: var(--radius-m);
    cursor: pointer;
  }
  li[aria-selected="true"] {
    background: var(--sel-bg);
    color: var(--on-accent);
  }
  li span {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
