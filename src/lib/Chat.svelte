<script lang="ts">
  // Bereich Chat (Matrix): Räume, Einladungen und der geöffnete Raum (#215).
  import { onMount, untrack } from "svelte";
  import * as api from "./api";
  import type { ChatPerson as ChatPersonData } from "./api";
  import ChatAvatar from "./ChatAvatar.svelte";
  import ChatDetails from "./ChatDetails.svelte";
  import ChatNew from "./ChatNew.svelte";
  import ChatSpace from "./ChatSpace.svelte";
  import ChatSearch from "./ChatSearch.svelte";
  import ChatPerson from "./ChatPerson.svelte";
  import ChatRoom from "./ChatRoom.svelte";
  import { RoomStore } from "./chatRooms.svelte";
  import { chat } from "./chatStore.svelte";
  import ChatStatus from "./ChatStatus.svelte";
  import ChatSwitch from "./ChatSwitch.svelte";
  import { listDate } from "./format";
  import Icon from "./Icon.svelte";
  import ModeSwitch, { type Mode } from "./ModeSwitch.svelte";
  import { LIST_DEFAULT, LIST_MAX, LIST_MIN, prefs } from "./prefs.svelte";
  import { showToast } from "./toast.svelte";
  import { trust } from "./trustStore.svelte";
  import Splitter from "./Splitter.svelte";

  let {
    onmode,
    onsettings = () => {},
    onlock = () => {},
    direct: contact = null,
    onevent = () => {},
  }: {
    onmode: (m: Mode) => void;
    onsettings?: (tab?: "chat") => void;
    onlock?: () => void;
    /** Direktchat mit dieser Matrix-Adresse öffnen. */
    direct?: { address: string } | null;
    /** Neuer Termin mit diesem Inhalt. */
    onevent?: (d: { title: string; note: string }) => void;
  } = $props();

  type Kind = "all" | "unread" | "direct" | "group" | "mention" | "favourite";
  /** Eigene Punkte in der Seitenleiste. */
  const TITLES: Partial<Record<Kind, string>> = { favourite: "Favoriten", direct: "Direkt", mention: "Erwähnungen" };
  const KINDS: [Kind, string][] = [
    ["all", "Alle"],
    ["unread", "Ungelesen"],
    ["direct", "Direkt"],
    ["group", "Gruppen"],
  ];
  /** Mehr Zeilen erst auf Wunsch, damit lange Listen flüssig bleiben. */
  const PAGE = 100;

  const store = new RoomStore();
  onMount(() => store.follow());
  onMount(() => {
    if (!contact) return;
    const known = store.id;
    api
      .chatDirect(contact.address)
      // Hat der Nutzer inzwischen selbst gewählt, bleibt es dabei.
      .then((id) => store.id === known && store.enter(id))
      .catch((e) => showToast(api.errorText(e)));
  });

  // Nach dem Abmelden bleibt nichts vom alten Konto stehen.
  $effect(() => {
    if (!chat.view.account) untrack(() => store.reset());
  });

  let kind = $state<Kind>("all");
  let filter = $state("");
  let limit = $state(PAGE);
  let creating = $state(false);
  /** Aus den Details eines Space. */
  let person = $state<ChatPersonData | null>(null);
  let switching = $state(false);
  let view = $state<ReturnType<typeof ChatRoom> | null>(null);
  let listEl = $state<HTMLElement | null>(null);

  const joined = $derived(store.list.filter((r) => !r.invited));
  const count = (rooms: { unread: number }[]) => rooms.reduce((n, r) => n + r.unread, 0);
  const total = $derived(count(joined));
  const favourites = $derived(count(joined.filter((r) => r.favourite)));
  const mentions = $derived(joined.filter((r) => r.mentioned).length);
  const direct = $derived(count(joined.filter((r) => r.direct)));

  const matching = $derived.by(() => {
    const q = filter.trim().toLowerCase();
    const inside = store.space && new Set(store.space.rooms);
    return store.list.filter((r) => {
      if (inside && !inside.has(r.id)) return false;
      if (q && !r.name.toLowerCase().includes(q)) return false;
      if (kind === "favourite") return r.favourite;
      if (r.invited || kind === "all") return true;
      if (kind === "mention") return r.mentioned || r.id === store.id;
      if (kind === "unread") return r.unread > 0 || r.mentioned || r.id === store.id;
      return r.direct === (kind === "direct");
    });
  });
  const invites = $derived(matching.filter((r) => r.invited));
  const rooms = $derived(matching.filter((r) => !r.invited));
  /** Zahl der Räume in der Überschrift. */
  const shown = $derived((store.space || kind === "favourite" ? rooms : joined).length);
  /** Ab zwei Zeichen auch in den Nachrichten. */
  const searching = $derived(filter.trim().length > 1);
  const within = (s: { rooms: string[] }) => count(joined.filter((r) => s.rooms.includes(r.id)));
  const badge = (n: number) => (n > 99 ? "99+" : String(n));

  function choose(k: Kind) {
    kind = k;
    limit = PAGE;
  }
  /** Wählt einen Space oder mit `null` wieder alle Räume. */
  function select(space: string | null, k: Kind = "all") {
    store.spaceId = space;
    if (store.details === "space") store.details = null;
    choose(k);
  }
  // Strg/⌘ + K, außer über einem offenen Dialog.
  function shortcut(e: KeyboardEvent) {
    if (e.key.toLowerCase() !== "k" || !(e.ctrlKey || e.metaKey) || e.shiftKey || e.altKey) return;
    if (!chat.view.account || document.querySelector("[aria-modal=true]")) return;
    e.preventDefault();
    switching = true;
  }
  function key(e: KeyboardEvent) {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    const rows = [...(listEl?.querySelectorAll<HTMLButtonElement>("button.row") ?? [])];
    const at = rows.indexOf(document.activeElement as HTMLButtonElement);
    const next = rows[at + (e.key === "ArrowDown" ? 1 : -1)];
    if (at < 0 || !next) return;
    e.preventDefault();
    next.focus();
  }
</script>

<svelte:window onkeydown={shortcut} />

{#snippet row(r: (typeof store.list)[number])}
  <li>
    <button
      type="button"
      class="row"
      class:unread={r.unread > 0 || r.mentioned || r.invited}
      aria-current={r.id === store.id ? "true" : undefined}
      onclick={() => store.open(r.id)}
      data-testid="chat-raum"
    >
      <ChatAvatar {store} id={r.id} name={r.name} uri={r.avatar} />
      <span class="lines">
        <span class="l1">
          <span class="name">{r.name}</span>
          {#if r.encrypted}<span class="lk" title="Verschlüsselt"><Icon name="lock" size="s" /><span class="sr-only">verschlüsselt</span></span>{/if}
          {#if r.favourite}<span class="lk fav" title="Favorit"><Icon name="star" size="s" /><span class="sr-only">Favorit</span></span>{/if}
          {#if r.muted}<span class="lk" title="Stumm"><Icon name="bellOff" size="s" /><span class="sr-only">stumm</span></span>{/if}
          {#if r.time && !r.invited}<span class="when">{listDate(r.time / 1000)}</span>{/if}
        </span>
        <span class="l2">
          <span class="last">
            {#if r.invited}
              {r.inviter ? `Einladung von ${r.inviter.name}` : "Einladung"}
            {:else if r.last}
              {#if r.last.unsent}<b class="bad">Nicht gesendet:</b>{:else if r.last.own}Du:{:else if !r.direct}{r.last.sender}:{/if}
              {r.last.text}
            {/if}
          </span>
          {#if r.unread > 0 || r.mentioned}
            <span class="badge" title={r.mentioned ? "Du wurdest erwähnt" : undefined}>{r.mentioned ? "@" : ""}{r.unread ? badge(r.unread) : ""}<span class="sr-only"> ungelesen</span></span>
          {/if}
        </span>
      </span>
    </button>
  </li>
{/snippet}

<div class="chat" class:none={!chat.view.account} style:--col-list="{prefs.listWidth}px">
  <aside class="sidebar" aria-label="Chat">
    <div class="titlebar" data-tauri-drag-region></div>
    <ModeSwitch mode="chat" {onmode} />
    <nav aria-label="Chat">
      {#if chat.view.account}
        <button type="button" class="item" aria-current={!store.space && !TITLES[kind] ? "true" : undefined} onclick={() => select(null)}>
          <Icon name="chat" /> Alle Chats {#if total}<span class="n">{badge(total)}</span>{/if}
        </button>
        <button type="button" class="item" aria-current={!store.space && kind === "favourite" ? "true" : undefined} onclick={() => select(null, "favourite")} data-testid="chat-favoriten">
          <Icon name="star" /> Favoriten {#if favourites}<span class="n">{badge(favourites)}</span>{/if}
        </button>
        <button type="button" class="item" aria-current={!store.space && kind === "direct" ? "true" : undefined} onclick={() => select(null, "direct")}>
          <Icon name="user" /> Direkt {#if direct}<span class="n">{badge(direct)}</span>{/if}
        </button>
        <button type="button" class="item" aria-current={!store.space && kind === "mention" ? "true" : undefined} onclick={() => select(null, "mention")} data-testid="chat-erwaehnungen">
          <Icon name="bell" /> Erwähnungen {#if mentions}<span class="n">{badge(mentions)}</span>{/if}
        </button>
        {#if store.spaces.length}
          <h3>Spaces</h3>
          {#each store.spaces as s (s.id)}
            {@const n = within(s)}
            <button type="button" class="item" style:--depth={Math.min(s.depth, 4)} aria-current={s.id === store.spaceId ? "true" : undefined} title={s.name} onclick={() => select(s.id)} data-testid="chat-space">
              <Icon name="users" /> <span class="label">{s.name}</span> {#if n}<span class="n">{badge(n)}</span>{/if}
            </button>
          {/each}
        {/if}
      {/if}
    </nav>
    <ChatStatus part="reason" />
    <div class="foot">
      <button type="button" class="iconbtn" onclick={onlock} title="Tresor sperren" aria-label="Tresor sperren"><Icon name="lock" /></button>
      <ChatStatus part="line" />
      <button type="button" class="iconbtn" onclick={() => onsettings()} title="Einstellungen öffnen (Strg/⌘ + ,)" aria-label="Einstellungen öffnen">
        <Icon name="gear" />
      </button>
    </div>
  </aside>

  {#if chat.view.account}
    <section class="list" aria-label="Räume">
      <div class="head" data-tauri-drag-region>
        <div class="t">
          <h2 title={store.space?.name}>{store.space ? store.space.name : (TITLES[kind] ?? "Alle Chats")}</h2>
          <span>{shown === 1 ? "1 Raum" : `${shown} Räume`}</span>
        </div>
        <label class="search">
          <Icon name="search" size="s" />
          <span class="sr-only">Räume und Nachrichten durchsuchen</span>
          <input type="search" placeholder="Suchen" bind:value={filter} onkeydown={(e) => e.key === "Escape" && (filter = "")} data-testid="chat-suchfeld" />
        </label>
        {#if store.space}<button type="button" class="iconbtn" title="Details zum Space" aria-label="Details zum Space" aria-pressed={store.details === "space"} onclick={() => (store.details = store.details === "space" ? null : "space")} data-testid="space-details-knopf"><Icon name="pane" /></button>{/if}
        <button type="button" class="iconbtn" title="Neuer Chat" aria-label="Neuer Chat" onclick={() => (creating = true)} data-testid="chat-neu-knopf"><Icon name="compose" /></button>
      </div>
      {#if trust.view.device === "unconfirmed"}
        <div class="confirm" role="status" data-testid="chat-unbestaetigt">
          <span><Icon name="warning" size="s" /> Dieses Gerät ist noch nicht bestätigt. Verschlüsselte Räume sind nur eingeschränkt nutzbar.</span>
          <button type="button" class="link" onclick={() => onsettings("chat")}>Bestätigen …</button>
        </div>
      {/if}
      <div class="chips" role="group" aria-label="Filter">
        {#each KINDS as [k, label] (k)}
          <button type="button" class="chip" aria-pressed={kind === k} onclick={() => choose(k)}>{label}</button>
        {/each}
      </div>
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div class="scroll" bind:this={listEl} onkeydown={key}>
        {#if invites.length}
          <h3>Einladungen</h3>
          <ul>{#each invites as r (r.id)}{@render row(r)}{/each}</ul>
        {/if}
        <ul aria-label="Räume">{#each rooms.slice(0, limit) as r (r.id)}{@render row(r)}{/each}</ul>
        {#if rooms.length > limit}
          <button type="button" class="more" onclick={() => (limit += PAGE)}>Weitere anzeigen</button>
        {:else if !rooms.length && !invites.length && !searching}
          <p class="hint">{kind === "favourite" && !filter ? "Noch keine Favoriten. Der Stern oben im geöffneten Chat nimmt ihn hier auf." : kind === "mention" && !filter ? "Keine ungelesenen Erwähnungen." : filter || kind !== "all" ? "Keine Treffer." : "Noch keine Räume."}</p>
        {/if}
        {#if store.space && !searching}<ChatSpace {store} space={store.space} />{/if}
        {#if searching}<ChatSearch {store} text={filter} />{/if}
      </div>
    </section>
    <Splitter value={prefs.listWidth} min={LIST_MIN} max={LIST_MAX} defaultValue={LIST_DEFAULT} label="Breite der Raumliste" onchange={(w, commit) => prefs.setListWidth(w, commit)} />
  {/if}

  <div class="main">
    {#if chat.view.account && store.room}
      <div class="open">
        {#key `${store.room.id} ${store.at ?? ""} ${store.thread ?? ""}`}<ChatRoom bind:this={view} {store} room={store.room} {onevent} />{/key}
        {#if store.details === "room" && !store.room.invited}
          {#key store.room.id}
            <ChatDetails {store} room={store.room} onshow={(e) => view?.show(e)} onperson={(p) => view?.showPerson(p)} onclose={() => (store.details = null)} />
          {/key}
        {/if}
        {@render about()}
      </div>
    {:else}
      <div class="open">
        <div class="nothing">
          <div class="mhead" data-tauri-drag-region></div>
          <div class="empty">
            {#if chat.view.account}
              <p class="hint">Wähle links einen Raum.</p>
            {:else}
              <h2>Noch kein Matrix-Konto</h2>
              <p class="hint">Melde dich mit deinem Matrix-Konto an, um zu chatten.</p>
              <button type="button" onclick={() => onsettings("chat")} data-testid="chat-einrichten">Anmelden …</button>
            {/if}
          </div>
        </div>
        {@render about()}
      </div>
    {/if}
  </div>
</div>

{#snippet about()}
  {#if store.details === "space" && store.space}
    {#key store.space.id}
      <ChatDetails {store} room={store.space} space onshow={() => {}} onperson={(p) => (person = p)} onclose={() => (store.details = null)} />
    {/key}
  {/if}
{/snippet}

{#if person}<ChatPerson {store} {person} onclose={() => (person = null)} />{/if}
{#if creating}<ChatNew {store} onclose={() => (creating = false)} />{/if}
{#if switching}<ChatSwitch {store} onclose={() => (switching = false)} />{/if}

<style>
  .open {
    position: relative;
    flex: 1;
    display: flex;
    min-height: 0;
    container-type: inline-size;
  }
  .nothing {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-width: 0;
  }
  nav h3 {
    margin: var(--sp-3) 0 0;
    padding: var(--sp-1) var(--sp-2);
    font-size: var(--fs-s);
    color: var(--text-2);
  }
  .label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .open > :global(.room) {
    flex: 1;
  }
  /* Zu schmal für beides: Der Detailbereich liegt über dem Verlauf. */
  @container (max-width: 640px) {
    .open > :global(aside) {
      position: absolute;
      inset: 0 0 0 auto;
      z-index: 3;
    }
  }
  .chat {
    display: grid;
    grid-template-columns: var(--col-sidebar) minmax(0, var(--col-list)) 0 minmax(0, 1fr);
    height: 100%;
  }
  .chat.none {
    grid-template-columns: var(--col-sidebar) minmax(0, 1fr);
  }
  .sidebar,
  .list,
  .main {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
  }
  .sidebar {
    background: var(--bg-sidebar);
    border-right: 1px solid var(--line);
  }
  .list {
    border-right: 1px solid var(--line);
  }
  .titlebar,
  .head,
  .mhead {
    box-sizing: border-box;
    height: var(--titlebar-h);
    flex: none;
  }
  .head,
  .mhead {
    border-bottom: 1px solid var(--line);
    background: var(--bg-toolbar);
  }
  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--sp-2);
    padding: 0 var(--sp-4);
  }
  .t {
    min-width: 0;
  }
  .t h2 {
    font-size: var(--fs-m);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .t span {
    font-size: var(--fs-xs);
    color: var(--text-2);
  }
  .confirm {
    display: grid;
    gap: var(--sp-1);
    justify-items: start;
    padding: var(--sp-2) var(--sp-4);
    background: var(--warn-bg);
    color: var(--warn);
    font-size: var(--fs-s);
  }
  .search {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 28px;
    width: 130px;
    flex: none;
    padding: 0 10px;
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
  nav {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    display: grid;
    align-content: start;
    gap: 2px;
    padding: 0 var(--sp-2);
  }
  .item {
    justify-self: stretch;
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    height: var(--row-sidebar);
    padding: 0 var(--sp-2) 0 calc(var(--sp-2) + var(--depth, 0) * var(--sp-3));
    border: none;
    background: none;
    color: var(--text);
    font-weight: 400;
    text-align: left;
  }
  .n {
    margin-left: auto;
    font-size: var(--fs-xs);
    color: var(--text-2);
  }
  .item[aria-current] {
    background: var(--sel-bg);
    color: var(--on-accent);
  }
  .item[aria-current] .n {
    color: inherit;
  }
  .foot {
    box-sizing: border-box;
    flex: none;
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    min-height: 44px;
    border-top: 1px solid var(--line);
    padding: var(--sp-2) var(--sp-3);
    font-size: var(--fs-s);
    color: var(--text-2);
  }
  .chips {
    flex: none;
    display: flex;
    flex-wrap: wrap;
    gap: var(--sp-1);
    padding: var(--sp-2) var(--sp-3);
    border-bottom: 1px solid var(--line);
  }
  .chip {
    height: 24px;
    padding: 0 10px;
    border: none;
    border-radius: var(--radius-pill);
    background: none;
    color: var(--text-2);
    font-size: var(--fs-s);
  }
  .chip[aria-pressed="true"] {
    background: var(--accent-soft);
    color: var(--accent);
    font-weight: 600;
  }
  .scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: var(--sp-1) var(--sp-2);
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  h3 {
    margin: var(--sp-2) var(--sp-2) var(--sp-1);
    font-size: var(--fs-xs);
    color: var(--text-2);
  }
  .row {
    width: 100%;
    display: flex;
    align-items: center;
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
  .row[aria-current] :is(.last, .when, .lk, .bad) {
    color: inherit;
  }
  .lines {
    flex: 1;
    display: grid;
    gap: 2px;
    min-width: 0;
  }
  .l1,
  .l2 {
    display: flex;
    align-items: center;
    gap: var(--sp-1);
    min-width: 0;
  }
  .name,
  .last {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .unread .name {
    font-weight: 600;
  }
  .lk {
    flex: none;
    display: inline-flex;
    color: var(--text-2);
  }
  .lk.fav {
    color: var(--cal-yellow);
  }
  .when {
    flex: none;
    margin-left: auto;
    font-size: var(--fs-xs);
    color: var(--text-2);
  }
  .last {
    flex: 1;
    min-width: 0;
    font-size: var(--fs-s);
    color: var(--text-2);
  }
  .bad {
    font-weight: 400;
    color: var(--danger);
  }
  .badge {
    flex: none;
    min-width: 18px;
    box-sizing: border-box;
    padding: 0 6px;
    border-radius: var(--radius-pill);
    background: var(--sel-bg);
    color: var(--on-accent);
    font-size: var(--fs-xs);
    font-weight: 600;
    line-height: 18px;
    text-align: center;
  }
  .more {
    margin: var(--sp-2);
  }
  .scroll .hint {
    padding: var(--sp-3) var(--sp-2);
  }
  .empty {
    flex: 1;
    display: grid;
    align-content: center;
    justify-items: center;
    gap: var(--sp-3);
    padding: var(--sp-5);
    text-align: center;
  }
  h2,
  p {
    margin: 0;
  }
</style>
