<script lang="ts">
  // Neuer Chat: Person anschreiben, Raum anlegen, beitreten, öffentliche finden.
  import { onMount } from "svelte";
  import * as api from "./api";
  import type { RoomStore } from "./chatRooms.svelte";
  import { focusNow } from "./focus";

  let { store, onclose }: { store: RoomStore; onclose: () => void } = $props();

  type Tab = "person" | "create" | "find";
  const TABS: [Tab, string][] = [
    ["person", "Person"],
    ["create", "Neuer Raum"],
    ["find", "Beitreten"],
  ];
  let tab = $state<Tab>("person");
  let busy = $state(false);
  let error = $state("");

  let person = $state("");
  let contacts = $state<{ id: string; name: string }[]>([]);
  let name = $state("");
  let topic = $state("");
  let open = $state(false);
  let encrypted = $state(true);
  /** Ein Space statt eines Raums. */
  let space = $state(false);
  let invite = $state("");
  let query = $state("");
  let server = $state("");
  let found = $state<api.ChatFound[] | null>(null);
  /** Eine Adresse oder ein Link statt eines Suchbegriffs. */
  const address = $derived(/^\s*([#!]\S+|https:\/\/matrix\.to\/\S+|matrix:\S+)\s*$/.test(query));

  onMount(() => {
    void api
      .chatContacts()
      .then((l) => (contacts = l))
      .catch(() => {});
  });
  const shown = $derived.by(() => {
    const q = person.trim().toLowerCase();
    return contacts.filter((c) => `${c.name} ${c.id}`.toLowerCase().includes(q)).slice(0, 8);
  });

  async function run(f: () => Promise<void>) {
    if (busy) return;
    busy = true;
    error = "";
    try {
      await f();
    } catch (e) {
      error = api.errorText(e);
    } finally {
      busy = false;
    }
  }
  const go = (f: () => Promise<string>) =>
    run(async () => {
      const id = await f();
      onclose();
      store.enter(id);
    });
  const direct = (id: string) => go(() => api.chatDirect(id));
  const create = () =>
    go(() => api.chatCreate({ name, topic, public: open, encrypted: encrypted && !space, space, invite: invite.split(/[\s,;]+/).filter(Boolean) }));
  const search = () =>
    address ? go(() => api.chatJoin(query)) : run(async () => void (found = await api.chatPublic(query, server)));
  function key(e: KeyboardEvent) {
    if (e.key !== "Escape") return;
    e.preventDefault();
    onclose();
  }
</script>

<div class="modal-backdrop" role="presentation">
  <div class="modal" role="dialog" aria-modal="true" aria-labelledby="neu-titel" tabindex="-1" onkeydown={key} data-testid="chat-neu">
    <h2 id="neu-titel">Neuer Chat</h2>
    <div class="tabs" role="group" aria-label="Art">
      {#each TABS as [t, label] (t)}
        <button type="button" aria-pressed={tab === t} onclick={() => ((tab = t), (error = ""))}>{label}</button>
      {/each}
    </div>
    {#if tab === "person"}
      <form onsubmit={(e) => (e.preventDefault(), void direct(person))}>
        <label>Matrix-Adresse oder Name aus dem Adressbuch <input bind:value={person} use:focusNow placeholder="@name:example.org" data-testid="neu-person" /></label>
        {#if shown.length}
          <ul aria-label="Kontakte">
            {#each shown as c (c.id)}
              <li><button type="button" class="pick" disabled={busy} onclick={() => direct(c.id)}><b>{c.name || c.id}</b><span>{c.id}</span></button></li>
            {/each}
          </ul>
        {/if}
        <p class="hint">Gibt es noch keinen Direktchat, legt die App einen verschlüsselten an und lädt die Person ein.</p>
        {@render foot("Chat öffnen", !person.trim().startsWith("@"))}
      </form>
    {:else if tab === "create"}
      <form onsubmit={(e) => (e.preventDefault(), void create())}>
        <label>Name <input bind:value={name} use:focusNow maxlength="100" data-testid="neu-name" /></label>
        <label>Thema (freiwillig) <input bind:value={topic} maxlength="500" /></label>
        <label>Einladen (freiwillig) <input bind:value={invite} placeholder="@name:example.org, @name2:example.org" data-testid="neu-einladen" /></label>
        <label class="check"><input type="checkbox" bind:checked={open} onchange={() => (encrypted = !open)} data-testid="neu-oeffentlich" /> Öffentlich: Jeder kann den Raum finden und beitreten</label>
        <label class="check"><input type="checkbox" bind:checked={space} data-testid="neu-space" /> Space: fasst Räume zusammen, ohne eigene Nachrichten</label>
        {#if !space}<label class="check"><input type="checkbox" bind:checked={encrypted} /> Ende-zu-Ende verschlüsselt</label>{/if}
        <p class="hint">
          {space ? "Räume nimmst du danach in ihren Details in den Space auf." : encrypted ? "Verschlüsselung lässt sich später nicht mehr abschalten." : "Der Homeserver kann alle Nachrichten in diesem Raum lesen."}
          {open ? "Ob er im Verzeichnis erscheint, entscheidet der Server." : ""}
        </p>
        {@render foot(space ? "Space anlegen" : "Raum anlegen", !name.trim())}
      </form>
    {:else}
      <form onsubmit={(e) => (e.preventDefault(), void search())}>
        <label>Raumadresse, Link oder Suchbegriff <input bind:value={query} use:focusNow placeholder="#name:example.org" data-testid="neu-suche" /></label>
        {#if !address}<label>Server (leer: der eigene) <input bind:value={server} placeholder="example.org" /></label>{/if}
        {#if found && !address}
          <ul class="found" aria-label="Öffentliche Räume">
            {#each found as f (f.address)}
              <li>
                <span class="f"><b>{f.name}</b><span>{f.address} · {f.members === 1 ? "1 Mitglied" : `${f.members} Mitglieder`}</span>{#if f.topic}<span class="topic">{f.topic}</span>{/if}</span>
                <button type="button" class="small" disabled={busy} onclick={() => go(async () => f.joined ?? (await api.chatJoin(f.address)))}>{f.joined ? "Öffnen" : "Beitreten"}</button>
              </li>
            {:else}
              <li class="hint">Keine öffentlichen Räume gefunden.</li>
            {/each}
          </ul>
        {/if}
        <p class="hint">Der Homeserver erfährt, wonach du suchst. In öffentlichen Räumen liest jeder mit.</p>
        {@render foot(address ? "Beitreten" : "Suchen", false)}
      </form>
    {/if}
  </div>
</div>

{#snippet foot(label: string, off: boolean)}
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  <div class="actions">
    <button type="submit" disabled={busy || off} data-testid="neu-ja">{busy ? "Bitte warten …" : label}</button>
    <button type="button" class="secondary" onclick={onclose}>Abbrechen</button>
  </div>
{/snippet}

<style>
  form,
  label:not(.check) {
    display: grid;
    gap: var(--sp-2);
  }
  form {
    gap: var(--sp-3);
  }
  .check {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
  }
  .tabs {
    display: flex;
    gap: var(--sp-1);
  }
  .tabs button {
    border: none;
    border-radius: var(--radius-pill);
    background: none;
    color: var(--text-2);
  }
  .tabs button[aria-pressed="true"] {
    background: var(--accent-soft);
    color: var(--accent);
    font-weight: 600;
  }
  ul {
    display: grid;
    gap: var(--sp-1);
    max-height: 260px;
    margin: 0;
    padding: 0;
    overflow-y: auto;
    list-style: none;
  }
  .pick {
    display: grid;
    width: 100%;
    height: auto;
    padding: var(--sp-1) var(--sp-2);
    border: none;
    background: none;
    color: var(--text);
    text-align: left;
  }
  .pick:hover {
    background: var(--bg-hover);
  }
  .pick span,
  .f span {
    font-size: var(--fs-s);
    color: var(--text-2);
    overflow-wrap: anywhere;
  }
  .found li {
    display: flex;
    align-items: center;
    gap: var(--sp-3);
    padding: var(--sp-1) 0;
  }
  .f {
    flex: 1;
    display: grid;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .f .topic {
    max-height: 3em;
    overflow: hidden;
  }
  p {
    margin: 0;
  }
</style>
