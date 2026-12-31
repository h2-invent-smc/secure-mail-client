<script lang="ts">
  // Telefon: Seitenleiste (Anrufliste oder Kontakte) | Liste | Zieh-Griff |
  // Wählfeld. Raster und Breite wie bei Mail. Die Fußzeile zeigt den
  // SIP-Status statt des Relay-Status: Das Telefon nutzt nie den Relay.
  import { onMount } from "svelte";
  import * as api from "./api";
  import { initials, listDate } from "./format";
  import Icon from "./Icon.svelte";
  import ModeSwitch, { type Mode } from "./ModeSwitch.svelte";
  import { navigation } from "./navigation.svelte";
  import { duration, KEYS, phone } from "./telephony.svelte";
  import { prefs, LIST_DEFAULT, LIST_MAX, LIST_MIN } from "./prefs.svelte";
  import PhoneStatus from "./PhoneStatus.svelte";
  import SaveContact from "./SaveContact.svelte";
  import Splitter from "./Splitter.svelte";

  let {
    onmode,
    onsettings = () => {},
    onlock = () => {},
    dialTo = null,
  }: { onmode: (m: Mode) => void; onsettings?: (tab?: "telefon") => void; onlock?: () => void; /** Nummer aus einem tel-Link: füllt nur das Feld. */ dialTo?: { number: string } | null } = $props();

  let show = $state<"calls" | "contacts">("calls");
  let history = $state<api.PhoneHistoryRow[]>([]);
  let contacts = $state<api.PhoneContact[]>([]);
  let filter = $state("");
  /** Schnellfilter der Anrufliste. */
  let onlyMissed = $state(false);
  let entry = $state("");
  let error = $state("");
  let askClear = $state(false);
  /** Nummer aus der Anrufliste, die gerade gespeichert wird. */
  let saving = $state<{ name: string; number: string } | null>(null);
  let field = $state<HTMLInputElement | null>(null);
  /** Zugang eingetragen? Ohne Schlüsselbund fehlt nach einem Neustart nur
   *  das Passwort. */
  let hasAccount = $state<boolean | null>(null);

  $effect(() => {
    if (!dialTo) return;
    entry = dialTo.number;
    field?.focus();
  });

  const view = $derived(phone.view);
  const online = $derived(view.registration.state === "online");
  const canCall = $derived(online && !view.call);

  const kinds: Record<api.EntryKind, string> = { home: "Privat", work: "Arbeit", cell: "Mobil", other: "Andere" };
  const digits = (s: string) => s.replace(/[^\d+*#]/g, "");

  /** Kontakte nach Name oder Nummer. */
  function find(q: string): api.PhoneContact[] {
    const t = q.trim().toLowerCase();
    if (!t) return contacts;
    const d = digits(t).replace(/^(\+49|0049|0)/, "");
    return contacts.filter(
      (c) => c.name.toLowerCase().includes(t) || (d.length > 1 && c.phones.some((p) => digits(p.value).includes(d))),
    );
  }
  const shownContacts = $derived(find(filter));
  const shownCalls = $derived.by(() => {
    const t = filter.trim().toLowerCase();
    return history.filter((h) => (!onlyMissed || missed(h)) && (!t || [h.name, h.remoteName, h.number].some((x) => x?.toLowerCase().includes(t))));
  });
  const hits = $derived(entry.trim().length > 1 ? find(entry).slice(0, 5) : []);

  async function load() {
    try {
      [history, contacts] = await Promise.all([api.phoneHistory(), api.phoneContacts()]);
      const s = await api.phoneSettingsGet();
      hasAccount = s.account !== null;
    } catch (e) {
      error = api.errorText(e);
    }
  }

  onMount(() => {
    const off = api.onPhoneHistory(() => void load()).catch(() => null);
    return () => void off.then((f) => f?.());
  });
  // Beim Öffnen und nach einer Änderung in den Einstellungen.
  $effect(() => {
    void view.configured;
    void load();
  });

  // Verpasste Anrufe gelten erst als gesehen, wenn die Liste zu sehen ist.
  function seen() {
    if (show === "calls" && document.hasFocus()) void navigation.seenCalls();
  }
  $effect(() => {
    void history;
    seen();
  });

  function call(number: string) {
    if (canCall) void phone.dial(number);
  }
  function submit() {
    if (!entry.trim()) return;
    // Name eingetippt und eindeutig: dessen einzige Nummer wählen.
    const only = hits.length === 1 && hits[0]!.phones.length === 1 ? hits[0]!.phones[0]!.value : null;
    call(/\p{L}/u.test(entry) && only ? only : entry);
  }
  function press(k: string) {
    entry += k;
    field?.focus();
  }

  async function clear() {
    if (!askClear) {
      askClear = true;
      return;
    }
    askClear = false;
    try {
      await api.phoneHistoryClear();
      history = [];
    } catch (e) {
      error = api.errorText(e);
    }
  }

  const missed = (h: api.PhoneHistoryRow) => h.incoming && h.outcome === "missed";
  function describe(h: api.PhoneHistoryRow): string {
    if (h.outcome === "answered") return `${h.incoming ? "Eingehend" : "Ausgehend"}, ${duration(h.seconds)}`;
    const t: Record<string, string> = {
      missed: "Verpasst",
      declined: "Abgelehnt",
      cancelled: "Abgebrochen",
      busy: "Besetzt",
      noAnswer: "Nicht abgehoben",
      notFound: "Nummer unbekannt",
    };
    return t[h.outcome] ?? "Fehlgeschlagen";
  }
</script>

<svelte:window onfocus={seen} />

{#snippet callButton(number: string, who: string)}
  <button type="button" class="iconbtn" disabled={!canCall} title="Anrufen" aria-label={`${who} anrufen`} onclick={() => call(number)}>
    <Icon name="phone" />
  </button>
{/snippet}

{#snippet contactRows(list: api.PhoneContact[])}
  {#each list as c (c.id)}
    <li class="row">
      <span class="av" aria-hidden="true">{initials(c.name)}</span>
      <div class="txt">
        <span class="name">{c.name || "(ohne Namen)"}</span>
        {#each c.phones as p, i (i)}
          <span class="number">
            <span class="sub">{kinds[p.kind]}: {p.value}</span>
            {@render callButton(p.value, `${c.name || p.value} (${kinds[p.kind]})`)}
          </span>
        {/each}
      </div>
    </li>
  {/each}
{/snippet}

<div class="phone" style:--col-list={`${prefs.listWidth}px`}>
  <aside class="sidebar" aria-label="Telefon">
    <div class="titlebar" data-tauri-drag-region></div>
    {#if prefs.navigation === "list"}<ModeSwitch mode="phone" {onmode} />{/if}
    <nav aria-label="Telefon">
      <button type="button" class="item" aria-current={show === "calls" ? "page" : undefined} onclick={() => (show = "calls")} data-testid="telefon-anrufe">
        <Icon name="phone" /> Anrufliste
      </button>
      <button type="button" class="item" aria-current={show === "contacts" ? "page" : undefined} onclick={() => (show = "contacts")} data-testid="telefon-kontakte">
        <Icon name="contacts" /> Kontakte
      </button>
    </nav>
    <PhoneStatus part="reason" />
    <div class="foot">
      <button type="button" class="iconbtn" onclick={onlock} title="Tresor sperren" aria-label="Tresor sperren"><Icon name="lock" /></button>
      <PhoneStatus part="line" />
      <button type="button" class="iconbtn" onclick={() => onsettings()} title="Einstellungen öffnen (Strg/⌘ + ,)" aria-label="Einstellungen öffnen">
        <Icon name="gear" />
      </button>
    </div>
  </aside>

  <section class="list" aria-label={show === "calls" ? "Anrufliste" : "Kontakte mit Telefonnummer"}>
    <div class="head" data-tauri-drag-region>
      <h2>{show === "calls" ? "Anrufliste" : "Kontakte"}</h2>
      <label class="search">
        <Icon name="search" size="s" />
        <span class="sr-only">Liste filtern</span>
        <input type="search" placeholder="Suchen" bind:value={filter} onkeydown={(e) => e.key === "Escape" && (filter = "")} />
      </label>
    </div>
    {#if error}<p class="error note" role="alert">{error}</p>{/if}
    {#if show === "calls"}
      <div class="quickfilter" role="group" aria-label="Filter">
        <button type="button" aria-pressed={!onlyMissed} onclick={() => (onlyMissed = false)}>Alle</button>
        <button type="button" aria-pressed={onlyMissed} onclick={() => (onlyMissed = true)} data-testid="telefon-verpasst">Verpasst</button>
      </div>
      {#if shownCalls.length === 0}<p class="hint note">{filter ? "Keine Treffer." : onlyMissed ? "Keine verpassten Anrufe." : "Noch keine Anrufe."}</p>{/if}
      <ul class="rows">
        {#each shownCalls as h, i (i)}
          {@const who = h.name || h.number || "Unbekannte Nummer"}
          <li class="row" data-testid="telefon-anruf">
            <span class="dir" class:missed={missed(h)}><Icon name={h.incoming ? "callIn" : "callOut"} label={h.incoming ? "Eingehend" : "Ausgehend"} /></span>
            <div class="txt">
              <span class="name" class:missed={missed(h)}>{who}</span>
              <span class="sub">{describe(h)}{#if h.name && h.number}&nbsp;· {h.number}{:else if h.remoteName}&nbsp;· laut Netz „{h.remoteName}“{/if}</span>
            </div>
            <span class="sub">{listDate(h.at)}</span>
            {#if h.number && !h.name}
              <button type="button" class="iconbtn" title="Kontakt speichern" aria-label={`${h.number} als Kontakt speichern`} onclick={() => (saving = { name: h.remoteName ?? "", number: h.number })} data-testid="nummer-speichern">
                <Icon name="userPlus" />
              </button>
            {/if}
            {#if h.number}{@render callButton(h.number, who)}{/if}
          </li>
        {/each}
      </ul>
      {#if history.length > 0}
        <div class="actions bottom">
          <button type="button" class="small {askClear ? 'danger' : 'secondary'}" onclick={clear} data-testid="telefon-liste-leeren">
            {askClear ? "Wirklich alle löschen" : "Liste leeren …"}
          </button>
          {#if askClear}<button type="button" class="small secondary" onclick={() => (askClear = false)}>Abbrechen</button>{/if}
        </div>
      {/if}
    {:else}
      {#if shownContacts.length === 0}<p class="hint note">{filter ? "Keine Treffer." : "Keine Kontakte mit Telefonnummer."}</p>{/if}
      <ul class="rows">{@render contactRows(shownContacts)}</ul>
    {/if}
  </section>

  <Splitter value={prefs.listWidth} min={LIST_MIN} max={LIST_MAX} defaultValue={LIST_DEFAULT} onchange={(w, commit) => prefs.setListWidth(w, commit)} />

  <section class="right" aria-label="Wählen">
    <div class="dial">
      {#if !view.configured && hasAccount !== null}
        <div class="empty" data-testid="telefon-leer">
          <Icon name="phone" size="l" />
          <p>{hasAccount ? "Das SIP-Passwort fehlt. Bitte gib es in den Einstellungen erneut ein." : "Noch kein SIP-Zugang eingerichtet."}</p>
          <button type="button" onclick={() => onsettings("telefon")} data-testid="telefon-einrichten">Einrichten …</button>
        </div>
      {:else if view.configured}
        <form onsubmit={(e) => { e.preventDefault(); submit(); }}>
          <label>
            <span class="sr-only">Nummer oder Name</span>
            <input type="text" inputmode="tel" autocomplete="off" spellcheck="false" maxlength="60" placeholder="Nummer oder Name" bind:value={entry} bind:this={field} data-testid="telefon-nummer" />
          </label>
          {#if hits.length > 0}<ul class="rows hits" aria-label="Passende Kontakte">{@render contactRows(hits)}</ul>{/if}
          <div class="keys" role="group" aria-label="Wähltasten">
            {#each KEYS as k (k)}<button type="button" class="secondary" onclick={() => press(k)}>{k}</button>{/each}
          </div>
          <button type="submit" class="go" disabled={!canCall || !entry.trim()} data-testid="telefon-anrufen"><Icon name="phone" /> Anrufen</button>
        </form>
      {/if}
    </div>
  </section>
</div>

{#if saving}
  <SaveContact name={saving.name} number={saving.number} onsaved={() => void load()} onclose={() => (saving = null)} />
{/if}

<style>
  .phone {
    display: grid;
    grid-template-columns: var(--col-sidebar) var(--col-list) auto minmax(0, 1fr);
    grid-template-rows: minmax(0, 1fr);
    height: 100%;
    background: var(--bg-content);
  }
  .sidebar {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    background: var(--bg-sidebar);
    border-right: 1px solid var(--line);
  }
  .titlebar {
    height: var(--titlebar-h);
    flex: none;
  }
  nav {
    flex: 1;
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
    padding: 0 var(--sp-2);
    border: none;
    background: none;
    color: var(--text);
    font-weight: 400;
    text-align: left;
  }
  .item:hover {
    background: var(--bg-hover);
  }
  .item[aria-current="page"] {
    background: var(--sel-bg);
    color: var(--on-accent);
  }
  /* Beide Fußzeilen gleich hoch, damit ihre Linie durchläuft. */
  .foot,
  .bottom {
    box-sizing: border-box;
    min-height: 44px;
  }
  .foot {
    flex: none;
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    border-top: 1px solid var(--line);
    padding: var(--sp-2) var(--sp-3);
    font-size: var(--fs-s);
    color: var(--text-2);
  }
  .list {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
  }
  .head {
    height: var(--titlebar-h);
    flex: none;
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    padding: 0 var(--sp-3) 0 var(--sp-4);
    border-bottom: 1px solid var(--line);
    background: var(--bg-toolbar);
  }
  .head h2 {
    flex: 0 1 auto;
    max-width: 45%;
    margin: 0;
    font-size: var(--fs-m);
  }
  .search {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 28px;
    flex: 1 1 0;
    min-width: 0;
    padding: 0 10px;
    border-radius: var(--radius-m);
    background: var(--bg-subtle);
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
  .note {
    margin: 0;
    padding: var(--sp-3) var(--sp-4);
  }
  .rows {
    list-style: none;
    margin: 0;
    padding: var(--sp-1) var(--sp-2);
    overflow-y: auto;
    flex: 1;
  }
  .row {
    display: flex;
    align-items: center;
    justify-content: flex-start;
    gap: var(--sp-3);
    min-height: 44px;
    padding: 4px 10px;
    border-radius: var(--radius-m);
  }
  .row:hover {
    background: var(--bg-hover);
  }
  .av {
    width: 30px;
    height: 30px;
    border-radius: 50%;
    flex: none;
    display: grid;
    place-items: center;
    font-size: var(--fs-xs);
    font-weight: 600;
    background: var(--sel-inactive);
    color: var(--text);
  }
  .dir {
    color: var(--text-2);
  }
  .txt {
    display: grid;
    min-width: 0;
    flex: 1;
  }
  .name {
    font-weight: 500;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .missed {
    color: var(--danger);
  }
  .sub {
    font-size: var(--fs-s);
    color: var(--text-2);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .number {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--sp-2);
    min-width: 0;
  }
  .bottom {
    flex: none;
    padding: var(--sp-2) var(--sp-4);
    border-top: 1px solid var(--line);
  }
  .right {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
  }
  .dial {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    display: grid;
    align-content: center;
    justify-items: center;
    gap: var(--sp-3);
    padding: var(--sp-5);
  }
  .dial form {
    width: min(100%, 300px);
  }
  .dial input {
    width: 100%;
    min-height: 40px;
    font-size: var(--fs-title);
    text-align: center;
  }
  .hits {
    max-height: 180px;
    padding: 0;
    border: 1px solid var(--line);
    border-radius: var(--radius-m);
  }
  .keys {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: var(--sp-2);
  }
  .keys button {
    justify-self: stretch;
    min-height: 48px;
    font-size: var(--fs-title);
  }
  .go {
    justify-self: stretch;
    min-height: 40px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: var(--sp-2);
  }
  .empty {
    display: grid;
    justify-items: center;
    gap: var(--sp-3);
    color: var(--text-2);
    text-align: center;
  }
  .empty p {
    margin: 0;
  }
  .empty button {
    justify-self: center;
  }
</style>
