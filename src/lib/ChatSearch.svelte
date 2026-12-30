<script lang="ts">
  // Treffer der Nachrichtensuche unter der Raumliste. Gesucht wird nur auf dem
  // Gerät; ein Klick springt zur Fundstelle.
  import { onMount } from "svelte";
  import * as api from "./api";
  import ChatAvatar from "./ChatAvatar.svelte";
  import type { RoomStore } from "./chatRooms.svelte";
  import { ChatSearchState, RANGES } from "./searchStore.svelte";
  import { listDate } from "./format";
  import Loading from "./Loading.svelte";

  let { store, text }: { store: RoomStore; text: string } = $props();

  /** So lange nach dem letzten Zeichen beginnt die Suche. */
  const DELAY = 250;

  const search = new ChatSearchState();
  onMount(() => search.follow());

  let hits = $state.raw<api.ChatHit[] | null>(null);
  let error = $state("");
  let here = $state(false);
  let sender = $state<string | null>(null);
  /** Absender der ungefilterten Treffer. */
  let people = $state.raw<api.ChatPerson[]>([]);

  const scope = $derived(here && store.room && !store.room.invited ? store.room.id : null);
  const range = $derived(search.view?.settings.range);
  const unreadable = $derived(search.view?.progress.unreadable ?? 0);

  let run = 0;
  $effect(() => {
    const [t, room, who] = [text.trim(), scope, sender];
    void range;
    const n = ++run;
    const timer = setTimeout(async () => {
      try {
        const found = await api.chatSearch(t, room, who);
        if (n !== run) return;
        hits = found;
        error = "";
        if (!who) people = [...new Map(found.map((h) => [h.sender.id, h.sender])).values()];
      } catch (e) {
        if (n === run) error = api.errorText(e);
      }
    }, DELAY);
    return () => clearTimeout(timer);
  });

  const room = (id: string) => store.list.find((r) => r.id === id);
</script>

<section aria-labelledby="nachrichten-titel" data-testid="chat-suche">
  <h3 id="nachrichten-titel">Nachrichten</h3>
  <div class="opts">
    <select aria-label="Zeitraum" value={range ?? "6"} onchange={(e) => search.set({ range: e.currentTarget.value as api.ChatSearchRange })} data-testid="chat-suche-zeitraum">
      {#each RANGES as [v, label] (v)}<option value={v}>{label}</option>{/each}
    </select>
    {#if store.room && !store.room.invited}
      <select aria-label="Räume" value={here ? "here" : "all"} onchange={(e) => (here = e.currentTarget.value === "here")} data-testid="chat-suche-raum">
        <option value="all">Alle Räume</option>
        <option value="here">Nur {store.room.name}</option>
      </select>
    {/if}
    {#if people.length > 1 || sender}
      <select aria-label="Absender" value={sender ?? ""} onchange={(e) => (sender = e.currentTarget.value || null)} data-testid="chat-suche-person">
        <option value="">Alle Personen</option>
        {#each people as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
      </select>
    {/if}
  </div>
  <p class="hint" data-testid="chat-suche-stand">
    {search.reach}
    {#if unreadable}{unreadable === 1 ? "1 Nachricht ist" : `${unreadable} Nachrichten sind`} nicht lesbar, weil der Schlüssel fehlt.{/if}
  </p>
  {#if error || search.error}<p class="error" role="alert">{error || search.error}</p>{/if}
  {#if hits === null}
    {#if !error}<div class="wait"><Loading text="Wird gesucht …" /></div>{/if}
  {:else if !hits.length}
    <p class="hint" role="status">Keine Nachrichten gefunden.</p>
  {:else}
    <ul aria-label="Gefundene Nachrichten">
      {#each hits as h (h.event)}
        {@const r = room(h.room)}
        <li>
          <button type="button" class="row" aria-current={store.at === h.event ? "true" : undefined} onclick={() => store.open(h.room, h.event)} data-testid="chat-treffer">
            <ChatAvatar {store} id={h.sender.id} name={h.sender.name} uri={h.sender.avatar} />
            <span class="lines">
              <span class="l1"><span class="name">{h.sender.name}</span><span class="when">{listDate(h.time / 1000)}</span></span>
              {#if r && !r.direct}<span class="in">in {r.name}</span>{/if}
              <span class="text">{#each h.parts as [t, hit], i (i)}{#if hit}<mark>{t}</mark>{:else}{t}{/if}{/each}</span>
            </span>
          </button>
        </li>
      {/each}
    </ul>
    {#if hits.length >= 100}<p class="hint">Gezeigt werden die 100 neuesten Treffer.</p>{/if}
  {/if}
</section>

<style>
  section {
    margin-top: var(--sp-2);
    border-top: 1px solid var(--line);
  }
  h3 {
    margin: var(--sp-3) var(--sp-2) var(--sp-1);
    font-size: var(--fs-xs);
    color: var(--text-2);
  }
  .opts {
    display: flex;
    flex-wrap: wrap;
    gap: var(--sp-1);
    padding: 0 var(--sp-2);
  }
  select {
    max-width: 100%;
    font-size: var(--fs-s);
  }
  p {
    margin: 0;
    padding: var(--sp-2);
    font-size: var(--fs-s);
  }
  .wait {
    padding: var(--sp-2);
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .row {
    width: 100%;
    display: flex;
    align-items: flex-start;
    gap: var(--sp-3);
    height: auto;
    padding: var(--sp-2);
    border: none;
    border-radius: var(--radius-m);
    background: none;
    color: var(--text);
    font-weight: 400;
    text-align: left;
  }
  .row:hover {
    background: var(--bg-hover);
  }
  .row[aria-current] {
    background: var(--sel-bg);
    color: var(--on-accent);
  }
  .row[aria-current] :is(.when, .in, .text) {
    color: inherit;
  }
  mark {
    background: var(--mark-bg);
    color: inherit;
    border-radius: 2px;
    padding: 0 1px;
  }
  .row[aria-current] mark {
    background: rgb(255 255 255 / 0.28);
  }
  .lines {
    flex: 1;
    display: grid;
    gap: 2px;
    min-width: 0;
  }
  .l1 {
    display: flex;
    gap: var(--sp-1);
    min-width: 0;
  }
  .name,
  .in {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .when {
    flex: none;
    margin-left: auto;
    font-size: var(--fs-xs);
    color: var(--text-2);
  }
  .in {
    font-size: var(--fs-xs);
    color: var(--text-2);
  }
  .text {
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
    overflow-wrap: anywhere;
    font-size: var(--fs-s);
    color: var(--text-2);
  }
</style>
