<script lang="ts">
  // Nachricht dem Betreiber des eigenen Matrix-Servers melden.
  import * as api from "./api";
  import { focusNow } from "./focus";
  import { showToast } from "./toast.svelte";

  let { room, message, onclose }: { room: api.ChatRoom; message: api.ChatMessage; onclose: () => void } = $props();

  let reason = $state("");
  let block = $state(false);
  let busy = $state(false);
  let sent = $state(false);
  let error = $state("");

  async function send() {
    busy = true;
    error = "";
    try {
      // Scheitert nur das Blockieren, wird nicht zweimal gemeldet.
      if (!sent) await api.chatReport(room.id, message.key, reason);
      sent = true;
      if (block) await api.chatBlock(message.sender.id, true);
      showToast(block ? "Nachricht gemeldet, Person blockiert." : "Nachricht gemeldet.");
      onclose();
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

<div class="modal-backdrop" role="presentation">
  <div class="modal" role="dialog" aria-modal="true" aria-labelledby="melden-titel" tabindex="-1" onkeydown={key} data-testid="melden">
    <h2 id="melden-titel">Nachricht melden</h2>
    <p>
      Die Meldung geht an den Betreiber deines Matrix-Servers. Er erfährt Raum, Nachricht und Begründung.
      {#if room.encrypted}Den Text der verschlüsselten Nachricht kann er nicht lesen.{/if}
    </p>
    <label>Begründung (freiwillig) <textarea rows="3" maxlength="1000" bind:value={reason} disabled={sent} use:focusNow></textarea></label>
    <label class="check"><input type="checkbox" bind:checked={block} /> {message.sender.id} außerdem blockieren</label>
    {#if error}<p class="error" role="alert">{sent ? "Gemeldet, aber nicht blockiert. " : ""}{error}</p>{/if}
    <div class="actions">
      <button type="button" disabled={busy} onclick={send} data-testid="melden-ja">{sent ? "Erneut blockieren" : "Melden"}</button>
      <button type="button" class="secondary" disabled={busy} onclick={onclose}>{sent ? "Schließen" : "Abbrechen"}</button>
    </div>
  </div>
</div>

<style>
  h2,
  p {
    margin: 0;
  }
  .check {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    overflow-wrap: anywhere;
  }
  .check input {
    flex: none;
    margin: 0;
    accent-color: var(--accent);
  }
</style>
