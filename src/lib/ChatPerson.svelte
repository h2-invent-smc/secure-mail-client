<script lang="ts">
  // Person aus dem Chat: Name, Matrix-Adresse und Übernahme ins Adressbuch.
  import { onMount } from "svelte";
  import * as api from "./api";
  import ChatAvatar from "./ChatAvatar.svelte";
  import type { RoomStore } from "./chatRooms.svelte";
  import { copyText } from "./clipboard";
  import SaveContact from "./SaveContact.svelte";

  let { store, person, onclose }: { store: RoomStore; person: api.ChatPerson; onclose: () => void } = $props();

  let known = $state<string[]>([]);
  let saving = $state(false);

  /** Bei gleichen Namen hängt der Kern die Adresse an. */
  const name = $derived(person.name === person.id ? "" : person.name.replace(` (${person.id})`, ""));

  const load = () =>
    api
      .chatContacts()
      .then((l) => (known = l.filter((c) => c.id === person.id).map((c) => c.name)))
      .catch(() => {});
  onMount(load);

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
    <div class="modal" role="dialog" aria-modal="true" aria-labelledby="person-titel" tabindex="-1" onkeydown={key} data-testid="chat-person">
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
      <div class="actions">
        <!-- svelte-ignore a11y_autofocus -->
        {#if !known.length}<button type="button" autofocus onclick={() => (saving = true)} data-testid="person-speichern">Im Adressbuch speichern</button>{/if}
        <button type="button" class="secondary" onclick={() => copyText(person.id, "Adresse")}>Adresse kopieren</button>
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
</style>
