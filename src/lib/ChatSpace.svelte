<script lang="ts">
  // Räume eines Space, in denen ich noch nicht bin.
  import * as api from "./api";
  import type { RoomStore } from "./chatRooms.svelte";

  let { store, space }: { store: RoomStore; space: api.ChatSpace } = $props();

  let all = $state.raw<api.ChatSpaceRoom[] | null>(null);
  let error = $state("");
  let busy = $state(false);

  // Neu laden, wenn der Space andere Räume enthält.
  const known = $derived(`${space.id} ${space.children.join(" ")}`);
  $effect(() => {
    const now = known;
    error = "";
    void api
      .chatSpaceRooms(space.id)
      .then((l) => now === known && (all = l))
      .catch((e) => now === known && (error = api.errorText(e)));
  });
  const mine = $derived(new Set([...store.list.filter((r) => !r.invited), ...store.spaces].map((r) => r.id)));
  const others = $derived((all ?? []).filter((r) => !mine.has(r.id)));

  async function join(r: api.ChatSpaceRoom) {
    busy = true;
    error = "";
    try {
      store.enter(await api.chatJoin(r.address));
    } catch (e) {
      error = api.errorText(e);
    } finally {
      busy = false;
    }
  }
</script>

{#if others.length}
  <h3>Weitere Räume im Space</h3>
  <ul aria-label="Weitere Räume im Space" data-testid="space-weitere">
    {#each others as r (r.id)}
      <li>
        <span><b>{r.name}</b><span class="hint">{r.space ? "Space · " : ""}{r.members === 1 ? "1 Mitglied" : `${r.members} Mitglieder`}{r.topic ? ` · ${r.topic}` : ""}</span></span>
        <button type="button" class="small secondary" disabled={busy} aria-label={`${r.name} beitreten`} onclick={() => join(r)}>Beitreten</button>
      </li>
    {/each}
  </ul>
{/if}
{#if error}<p class="error" role="alert">{error}</p>{/if}

<style>
  h3 {
    margin: 0;
    padding: var(--sp-3) var(--sp-4) var(--sp-1);
    font-size: var(--fs-s);
    color: var(--text-2);
  }
  ul {
    margin: 0;
    padding: 0 var(--sp-2);
    list-style: none;
  }
  li {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    padding: var(--sp-2);
  }
  li > span {
    flex: 1;
    display: grid;
    min-width: 0;
  }
  b,
  .hint {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .error {
    padding: 0 var(--sp-4);
  }
</style>
