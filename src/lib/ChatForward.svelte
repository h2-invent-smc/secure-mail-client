<script lang="ts">
  // Nachricht weiterleiten: an Räume, Direktchats und Kontakte mit
  // Matrix-Adresse. Weitergegeben wird Text oder Datei, nicht der Absender.
  import { onMount } from "svelte";
  import * as api from "./api";
  import { focusNow } from "./focus";
  import ChatAvatar from "./ChatAvatar.svelte";
  import { messageMarkdown } from "./chatMarkdown";
  import type { RoomStore } from "./chatRooms.svelte";
  import Icon from "./Icon.svelte";
  import { showToast } from "./toast.svelte";

  let {
    store,
    room,
    message,
    onclose,
  }: { store: RoomStore; room: api.ChatRoom; message: api.ChatMessage; onclose: () => void } = $props();

  const MAX_SHOWN = 50;

  let query = $state("");
  let contacts = $state<{ id: string; name: string }[]>([]);
  let chosen = $state<string[]>([]);
  let busy = $state(false);
  let error = $state("");

  onMount(() => {
    void api
      .chatContacts()
      .then((l) => (contacts = l.filter((c, i) => l.findIndex((x) => x.id === c.id) === i)))
      .catch((e) => (error = api.errorText(e)));
  });

  const has = (...text: string[]) => text.join(" ").toLowerCase().includes(query.trim().toLowerCase());
  const rooms = $derived(store.list.filter((r) => !r.invited && r.id !== room.id));
  const shownRooms = $derived(rooms.filter((r) => has(r.name)).slice(0, MAX_SHOWN));
  const shownContacts = $derived(contacts.filter((c) => has(c.name, c.id)).slice(0, MAX_SHOWN));
  const open = $derived(room.encrypted && rooms.some((r) => chosen.includes(r.id) && !r.encrypted));
  const nameOf = (id: string) => rooms.find((r) => r.id === id)?.name ?? contacts.find((c) => c.id === id)?.name ?? id;

  async function send() {
    busy = true;
    error = "";
    const failed: string[] = [];
    let done = 0;
    for (const to of chosen) {
      try {
        await api.chatForward(room.id, message.key, to);
        done += 1;
      } catch (e) {
        failed.push(to);
        error += `${nameOf(to)}: ${api.errorText(e)} `;
      }
    }
    busy = false;
    if (done) showToast(done === 1 ? "Nachricht weitergeleitet." : `Nachricht an ${done} Chats weitergeleitet.`);
    if (failed.length) chosen = failed;
    else onclose();
  }
  function key(e: KeyboardEvent) {
    if (e.key !== "Escape") return;
    e.preventDefault();
    onclose();
  }
</script>

<div class="modal-backdrop" role="presentation">
  <div class="modal" role="dialog" aria-modal="true" aria-labelledby="weiter-titel" tabindex="-1" onkeydown={key} data-testid="weiterleiten">
    <h2 id="weiter-titel">Nachricht weiterleiten</h2>
    <p class="preview">{message.file ? `${message.file.name}${message.text ? `: ${message.text}` : ""}` : messageMarkdown(message)}</p>
    <label>Chat oder Kontakt suchen <input type="search" bind:value={query} use:focusNow /></label>
    <div class="list">
      {#if shownRooms.length}
        <h3>Chats</h3>
        <ul>
          {#each shownRooms as r (r.id)}
            <li>
              <label>
                <input type="checkbox" value={r.id} bind:group={chosen} />
                <ChatAvatar {store} id={r.id} name={r.name} uri={r.avatar} size="s" />
                <span class="name">{r.name}</span>
                {#if !r.encrypted}<span class="hint">nicht verschlüsselt</span>{/if}
              </label>
            </li>
          {/each}
        </ul>
      {/if}
      {#if shownContacts.length}
        <h3>Kontakte</h3>
        <ul>
          {#each shownContacts as c (c.id)}
            <li>
              <label>
                <input type="checkbox" value={c.id} bind:group={chosen} />
                <ChatAvatar {store} id={c.id} name={c.name || c.id} uri={null} size="s" />
                <span class="name">{c.name || c.id}</span>
                <span class="hint">{c.id}</span>
              </label>
            </li>
          {/each}
        </ul>
        <p class="hint">Gibt es mit einem Kontakt noch keinen Direktchat, legt die App einen verschlüsselten an und lädt die Person ein.</p>
      {/if}
      {#if !shownRooms.length && !shownContacts.length}<p class="hint">Keine Treffer.</p>{/if}
    </div>
    {#if open}<p class="warning" role="status"><Icon name="warning" size="s" /> Die Nachricht stammt aus einem verschlüsselten Chat. Mindestens ein Ziel ist nicht verschlüsselt.</p>{/if}
    {#if error}<p class="error" role="alert">{error}</p>{/if}
    <div class="actions">
      <button type="button" disabled={busy || !chosen.length} onclick={send} data-testid="weiterleiten-ja">Weiterleiten{chosen.length > 1 ? ` (${chosen.length})` : ""}</button>
      <button type="button" class="secondary" disabled={busy} onclick={onclose}>Abbrechen</button>
    </div>
  </div>
</div>

<style>
  .preview {
    margin: 0;
    max-height: 4.5em;
    padding: var(--sp-2) var(--sp-3);
    overflow: hidden;
    border-radius: var(--radius-m);
    background: var(--bg-subtle);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .list {
    max-height: 320px;
    overflow-y: auto;
  }
  h3 {
    margin: var(--sp-2) 0 var(--sp-1);
    font-size: var(--fs-xs);
    color: var(--text-2);
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  li label {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    min-height: 36px;
    padding: 0 var(--sp-2);
    border-radius: var(--radius-s);
    color: var(--text);
  }
  li label:hover {
    background: var(--bg-hover);
  }
  .name,
  li .hint {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  li .hint {
    margin-left: auto;
    font-size: var(--fs-xs);
  }
</style>
