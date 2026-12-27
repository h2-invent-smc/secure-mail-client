<script lang="ts">
  // Termin bearbeiten: Meetling-Konferenz erstellen und in Notiz und Ort
  // eintragen. An Meetling geht nur die Wahl des Servers, kein Termininhalt.
  // Das Anlegen lässt sich nicht zurücknehmen und nicht gefahrlos
  // wiederholen: kein automatischer zweiter Versuch, während des Anlegens
  // bleibt der Dialog offen (`creating`).
  import { onDestroy, tick } from "svelte";
  import * as api from "./api";
  import Icon from "./Icon.svelte";

  let {
    description = $bindable(),
    location = $bindable(),
    creating = $bindable(false),
    disabled = false,
  }: { description: string; location: string; creating?: boolean; disabled?: boolean } = $props();

  /** Platz für den Konferenztext (die Notiz fasst 10.000 Zeichen). */
  const MAX_NOTE = 8000;
  const exists = $derived(/Meetling-Konferenz\s+Teilnehmen:/.test(description));

  let loading = $state(false);
  let servers = $state<api.MeetlingServer[]>([]);
  let server = $state("");
  let error = $state("");
  let info = $state("");
  let select = $state<HTMLSelectElement | null>(null);
  let alive = true;
  onDestroy(() => (alive = false));

  async function add() {
    error = info = "";
    if (description.length > MAX_NOTE) {
      error = "Die Notiz ist zu lang für die Konferenzdaten. Bitte zuerst kürzen.";
      return;
    }
    loading = true;
    try {
      const s = await api.meetlingGet();
      if (!alive) return;
      if (!s.url) {
        error = "Du bist nicht bei Meetling angemeldet. Das geht unter Einstellungen → Meetling.";
        return;
      }
      const list = await api.meetlingServers();
      // Bearbeitung inzwischen abgebrochen: nichts mehr anlegen.
      if (!alive) return;
      if (list.length === 0) {
        error = "Dein Meetling-Konto hat keinen Server für Konferenzen.";
      } else if (list.length === 1) {
        await create(list[0]!.id);
      } else {
        servers = list;
        server = list[0]!.id;
        void tick().then(() => select?.focus());
      }
    } catch (e) {
      error = api.errorText(e);
    } finally {
      loading = false;
    }
  }

  async function create(id: string) {
    error = info = "";
    creating = true;
    try {
      const c = await api.meetlingCreate(id);
      servers = [];
      description = description.trim() ? `${description.trimEnd()}\n\n${c.text}` : c.text;
      if (!location.trim()) location = c.location;
      info = "Konferenz erstellt und in die Notiz eingetragen. Zum Übernehmen den Termin speichern.";
    } catch (e) {
      error = api.errorText(e);
    } finally {
      creating = false;
    }
  }
</script>

<div class="meetling" data-testid="meetling">
  {#if servers.length > 0}
    <label>Meetling-Server
      <select bind:value={server} bind:this={select} disabled={creating} data-testid="meetling-server">
        {#each servers as s (s.id)}<option value={s.id}>{s.name}</option>{/each}
      </select>
    </label>
    <div class="actions">
      <button type="button" disabled={disabled || creating} onclick={() => create(server)} data-testid="meetling-erstellen">{creating ? "Wird erstellt …" : "Konferenz erstellen"}</button>
      <button type="button" class="secondary" disabled={creating} onclick={() => (servers = [])}>Ohne Konferenz</button>
    </div>
  {:else if !exists}
    <button type="button" class="secondary add" disabled={disabled || loading || creating} onclick={add} aria-describedby="meetling-sofort" data-testid="meetling-hinzufuegen">
      <Icon name="video" size="s" /> {loading || creating ? "Wird erstellt …" : "Meetling-Konferenz hinzufügen"}
    </button>
    <p class="hint" id="meetling-sofort">Die Konferenz entsteht sofort in Meetling, auch wenn du den Termin danach nicht speicherst.</p>
  {:else if !info}
    <p class="hint" data-testid="meetling-vorhanden">Dieser Termin enthält bereits eine Meetling-Konferenz.</p>
  {/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  {#if info}<p class="hint" role="status">{info}</p>{/if}
</div>

<style>
  .meetling {
    display: grid;
    gap: var(--sp-1);
  }
  .add {
    display: inline-flex;
    align-items: center;
    gap: var(--sp-2);
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--sp-2);
  }
  .hint,
  .error {
    margin: 0;
  }
</style>
