<script lang="ts">
  // Meetling-Konferenz anlegen und den Raum einladen. In den Raum gehen Link
  // und Einwahl, nie der Bearbeitungslink. Eine Konferenz lässt sich nicht
  // zurücknehmen: Scheitert das Senden, schickt ein neuer Versuch dieselbe.
  import { onMount } from "svelte";
  import * as api from "./api";
  import { focusNow } from "./focus";
  import Icon from "./Icon.svelte";

  let { room, onclose }: { room: api.ChatRoom; onclose: () => void } = $props();

  let servers = $state<api.MeetlingServer[] | null>(null);
  let server = $state("");
  let invite = $state("");
  let busy = $state(false);
  let error = $state("");

  onMount(() => {
    void api
      .meetlingServers()
      .then((l) => {
        servers = l;
        // Bei mehreren wählt der Mensch, nie die Reihenfolge der Liste.
        server = l.length === 1 ? l[0]!.id : "";
        if (!l.length) error = "Dein Meetling-Konto hat keinen Server für Konferenzen.";
      })
      .catch((e) => (error = api.errorText(e)));
  });

  async function start() {
    busy = true;
    error = "";
    try {
      invite ||= (await api.meetlingCreate(server)).invite;
      await api.chatSend(room.id, invite);
      onclose();
    } catch (e) {
      error = invite ? `${api.errorText(e)} Die Konferenz ist angelegt, die Einladung ist noch nicht gesendet.` : api.errorText(e);
    } finally {
      busy = false;
    }
  }
  function key(e: KeyboardEvent) {
    if (e.key !== "Escape" || busy) return;
    e.preventDefault();
    onclose();
  }
</script>

<div class="modal-backdrop" role="presentation">
  <div class="modal" role="dialog" aria-modal="true" aria-labelledby="konferenz-titel" tabindex="-1" onkeydown={key} data-testid="konferenz">
    <h2 id="konferenz-titel">Meetling-Konferenz starten</h2>
    <p>Die Konferenz wird sofort angelegt. Alle in „{room.name}“ bekommen Link und Einwahl als Nachricht.</p>
    {#if !room.encrypted}<p class="error"><Icon name="unlock" size="s" /> Dieser Raum ist nicht verschlüsselt. Der Homeserver kann den Link lesen.</p>{/if}
    {#if servers?.length}
      <label>Meetling-Server
        <select bind:value={server} disabled={busy || !!invite} data-testid="konferenz-server">
          {#if servers.length > 1}<option value="" disabled>Bitte wählen</option>{/if}
          {#each servers as s (s.id)}<option value={s.id}>{s.name}</option>{/each}
        </select>
      </label>
    {/if}
    {#if error}<p class="error" role="alert">{error}</p>{/if}
    <div class="actions">
      <button type="button" class="secondary" disabled={busy} use:focusNow onclick={onclose}>Abbrechen</button>
      <button type="button" disabled={busy || !server} onclick={start} data-testid="konferenz-ja">{busy ? "Wird angelegt …" : "Anlegen und einladen"}</button>
    </div>
  </div>
</div>
