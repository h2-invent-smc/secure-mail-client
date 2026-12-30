<script lang="ts">
  // Person aus dem Chat: Name, Matrix-Adresse und Übernahme ins Adressbuch.
  import { onMount } from "svelte";
  import * as api from "./api";
  import { focusNow } from "./focus";
  import ChatAvatar from "./ChatAvatar.svelte";
  import type { RoomStore } from "./chatRooms.svelte";
  import { copyText } from "./clipboard";
  import Icon from "./Icon.svelte";
  import SaveContact from "./SaveContact.svelte";

  let { store, person, onclose }: { store: RoomStore; person: api.ChatPerson; onclose: () => void } = $props();

  let known = $state<string[]>([]);
  let saving = $state(false);
  let blocked = $state(false);
  let asking = $state(false);
  let busy = $state(false);
  let error = $state("");

  /** Bei gleichen Namen hängt der Kern die Adresse an. */
  const name = $derived(person.name === person.id ? "" : person.name.replace(` (${person.id})`, ""));

  /** `null`: noch nicht bekannt. */
  let trusted = $state<api.ChatKnown | null>(null);
  const TRUST: Record<api.ChatKnown, string> = {
    none: "Diese Person hat noch kein Gerät mit Verschlüsselung angemeldet.",
    seen: "Nicht bestätigt. Vergleicht Symbole, um sicher zu sein, wer hier schreibt.",
    confirmed: "Bestätigt: Ihr habt Symbole verglichen.",
    changed: "Die Identität dieser Person hat sich geändert.",
    broken: "Die bestätigte Identität dieser Person hat sich geändert.",
  };
  async function compare() {
    busy = true;
    error = "";
    try {
      await api.chatCompareStart(person.id);
      onclose();
    } catch (e) {
      error = api.errorText(e);
    } finally {
      busy = false;
    }
  }

  const load = () =>
    api
      .chatContacts()
      .then((l) => (known = l.filter((c) => c.id === person.id).map((c) => c.name)))
      .catch(() => {});
  onMount(() => {
    void load();
    void api
      .chatKnown(person.id)
      .then((k) => (trusted = k))
      .catch(() => {});
    void api
      .chatBlocked()
      .then((l) => (blocked = l.includes(person.id)))
      .catch(() => {});
  });

  const mine = $derived(store.members?.me === person.id);
  async function write() {
    busy = true;
    error = "";
    try {
      const id = await api.chatDirect(person.id);
      onclose();
      store.enter(id);
    } catch (e) {
      error = api.errorText(e);
    } finally {
      busy = false;
    }
  }

  async function block(on: boolean) {
    busy = true;
    error = "";
    try {
      await api.chatBlock(person.id, on);
      blocked = on;
      asking = false;
    } catch (e) {
      error = api.errorText(e);
    } finally {
      busy = false;
    }
  }

  function key(e: KeyboardEvent) {
    if (e.key !== "Escape") return;
    e.preventDefault();
    onclose();
  }
</script>

{#if saving}
  <SaveContact {name} chat={person.id} onclose={onclose} />
{:else}
  <div class="modal-backdrop" role="presentation">
    <div class="modal" role="dialog" aria-modal="true" aria-labelledby="person-titel" tabindex="-1" use:focusNow onkeydown={key} data-testid="chat-person">
      <div class="who">
        <ChatAvatar {store} id={person.id} name={person.name} uri={person.avatar} />
        <div>
          <h2 id="person-titel">{name || person.id}</h2>
          <span class="id">{person.id}</span>
        </div>
      </div>
      {#if known.length}
        <p role="status">Im Adressbuch: <strong>{known.join(", ")}</strong></p>
      {:else}
        <p class="hint">Name und Bild sind frei wählbar. Eindeutig ist nur die Matrix-Adresse.</p>
      {/if}
      {#if trusted}
        <p class="trust" class:ok={trusted === "confirmed"} class:warn={trusted === "changed" || trusted === "broken"} role="status" data-testid="person-vertrauen">
          <Icon name={trusted === "confirmed" ? "check" : trusted === "seen" || trusted === "none" ? "unlock" : "warning"} size="s" /> {TRUST[trusted]}
        </p>
      {/if}
      {#if blocked}<p role="status">Blockiert. Du siehst keine Nachrichten und Einladungen dieser Person.</p>{/if}
      {#if asking}<p>Nach dem Blockieren siehst du keine Nachrichten und Einladungen dieser Person mehr, auf allen deinen Geräten. Sie erfährt davon nichts.</p>{/if}
      {#if error}<p class="error" role="alert">{error}</p>{/if}
      <div class="actions">
        {#if !blocked && !mine}<button type="button" class="secondary" disabled={busy} onclick={write} data-testid="person-anschreiben">Direkt schreiben</button>{/if}
        {#if !known.length}<button type="button" onclick={() => (saving = true)} data-testid="person-speichern">Im Adressbuch speichern</button>{/if}
        {#if trusted && trusted !== "none" && trusted !== "confirmed"}<button type="button" class="secondary" disabled={busy} onclick={compare} data-testid="person-vergleichen">Symbole vergleichen …</button>{/if}
        <button type="button" class="secondary" onclick={() => copyText(person.id, "Adresse")}>Adresse kopieren</button>
        {#if blocked}
          <button type="button" class="secondary" disabled={busy} onclick={() => block(false)} data-testid="person-freigeben">Blockierung aufheben</button>
        {:else if asking}
          <button type="button" class="danger" disabled={busy} onclick={() => block(true)} data-testid="person-blockieren-ja">Blockieren</button>
        {:else}
          <button type="button" class="secondary" onclick={() => (asking = true)} data-testid="person-blockieren">Blockieren …</button>
        {/if}
        <button type="button" class="secondary" onclick={onclose}>Schließen</button>
      </div>
    </div>
  </div>
{/if}

<style>
  .who {
    display: flex;
    align-items: center;
    gap: var(--sp-3);
    min-width: 0;
  }
  h2 {
    margin: 0;
  }
  h2,
  .id {
    overflow-wrap: anywhere;
  }
  .id {
    color: var(--text-2);
    user-select: text;
  }
  p {
    margin: 0;
  }
  .trust {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
  }
  .ok {
    color: var(--ok);
  }
  .warn {
    color: var(--warn);
  }
</style>
