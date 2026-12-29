<script lang="ts">
  // Namensvorschläge beim Tippen von „@“. Die Tasten nimmt das Eingabefeld
  // entgegen und reicht sie an `key` weiter; der Fokus bleibt dort.
  import * as api from "./api";
  import ChatAvatar from "./ChatAvatar.svelte";
  import type { RoomStore } from "./chatRooms.svelte";
  import Icon from "./Icon.svelte";

  let {
    store,
    room,
    text,
    caret,
    active = $bindable(null),
    onpick,
  }: {
    store: RoomStore;
    room: string;
    text: string;
    caret: number;
    /** `id` des gewählten Eintrags, für `aria-activedescendant`. */
    active?: string | null;
    onpick: (from: number, to: number, label: string) => void;
  } = $props();

  const MAX_SHOWN = 8;
  const ALL = "@room";

  let members = $state.raw<{ people: api.ChatPerson[]; everyone: boolean } | null>(null);
  let loading = false;
  let at = $state(0);
  /** An dieser Stelle hat Esc die Vorschläge geschlossen. */
  let closed = $state(-1);

  const query = $derived(/(?:^|[\s(])@([^\n@]{0,60})$/u.exec(text.slice(0, caret))?.[1] ?? null);
  const from = $derived(caret - (query?.length ?? 0) - 1);

  $effect(() => {
    if (query === null || members || loading) return;
    loading = true;
    void api
      .chatMembers(room)
      .then((m) => (members = m))
      .catch(() => {})
      .finally(() => (loading = false));
  });

  const list = $derived.by(() => {
    if (query === null || !members || closed === from) return [];
    const q = query.toLowerCase();
    const fits = (p: api.ChatPerson) => {
      const name = p.name.toLowerCase();
      return name.startsWith(q) || name.includes(` ${q}`) || p.id.toLowerCase().startsWith(`@${q}`);
    };
    const all = members.everyone && "room".startsWith(q) ? [null] : [];
    return [...members.people.filter(fits), ...all].slice(0, MAX_SHOWN);
  });
  $effect(() => {
    void query;
    at = 0;
  });
  $effect(() => {
    active = list.length ? `erwaehnung-${at}` : null;
  });

  /** Mehrdeutige Namen führt der Kern mit Adresse; dann zählt nur sie. */
  const label = (p: api.ChatPerson | null) => (!p ? ALL : p.name === p.id || p.name.endsWith(`(${p.id})`) ? p.id : `@${p.name}`);
  const pick = (i: number) => onpick(from, caret, label(list[i] ?? null));

  /** `true`: Die Taste ist verarbeitet. */
  export function key(e: KeyboardEvent): boolean {
    if (!list.length || e.isComposing) return false;
    if (e.key === "ArrowDown") at = (at + 1) % list.length;
    else if (e.key === "ArrowUp") at = (at + list.length - 1) % list.length;
    else if ((e.key === "Enter" && !e.shiftKey) || e.key === "Tab") pick(at);
    else if (e.key === "Escape") closed = from;
    else return false;
    e.preventDefault();
    return true;
  }
</script>

{#if list.length}
  <ul id="erwaehnungen" role="listbox" aria-label="Person erwähnen" data-testid="erwaehnungen">
    {#each list as p, i (p?.id ?? ALL)}
      <!-- svelte-ignore a11y_click_events_have_key_events -->
      <li id={`erwaehnung-${i}`} role="option" aria-selected={i === at} onpointerdown={(e) => e.preventDefault()} onclick={() => pick(i)}>
        {#if p}
          <ChatAvatar {store} id={p.id} name={p.name} uri={p.avatar} size="s" />
          <span class="name">{p.name}</span>
          <span class="id">{p.id}</span>
        {:else}
          <Icon name="users" />
          <span class="name">{ALL}</span>
          <span class="id">alle im Raum benachrichtigen</span>
        {/if}
      </li>
    {/each}
  </ul>
{/if}

<style>
  ul {
    position: absolute;
    left: var(--sp-4);
    right: var(--sp-4);
    bottom: calc(100% - var(--sp-1));
    z-index: 5;
    max-width: 480px;
    margin: 0;
    padding: var(--sp-1);
    list-style: none;
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-l);
    background: var(--bg-content);
    box-shadow: var(--shadow-dialog);
  }
  li {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    min-height: 36px;
    padding: 0 var(--sp-2);
    border-radius: var(--radius-m);
    cursor: default;
  }
  li[aria-selected="true"] {
    background: var(--sel-bg);
    color: var(--on-accent);
  }
  .name,
  .id {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .id {
    flex: 1;
    min-width: 0;
    font-size: var(--fs-xs);
    color: var(--text-2);
  }
  li[aria-selected="true"] .id {
    color: inherit;
  }
</style>
