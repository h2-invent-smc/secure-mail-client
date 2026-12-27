<script lang="ts">
  // Termin bearbeiten: Option „Meetling-Konferenz“, standardmäßig aus. Nur
  // wenn sie an ist, legt das Speichern des Termins eine Konferenz an
  // (`ensure`) und trägt sie in Notiz und Ort ein. An Meetling geht nur die
  // Wahl des Servers, kein Termininhalt.
  // Das Anlegen lässt sich nicht zurücknehmen und nicht gefahrlos
  // wiederholen: Nach einem Fehler ist die Option wieder aus, ein weiteres
  // Speichern legt also nie unbemerkt eine zweite Konferenz an.
  import * as api from "./api";

  let {
    description = $bindable(),
    location = $bindable(),
    creating = $bindable(false),
    disabled = false,
  }: { description: string; location: string; creating?: boolean; disabled?: boolean } = $props();

  /** Platz für den Konferenztext (die Notiz fasst 10.000 Zeichen). */
  const MAX_NOTE = 8000;
  const exists = $derived(/Meetling-Konferenz\s+Teilnehmen:/.test(description));

  let on = $state(false);
  let servers = $state<api.MeetlingServer[]>([]);
  let server = $state("");
  let error = $state("");
  /** Laufende Abfrage der Server; das Speichern wartet darauf. */
  let ready: Promise<void> | null = null;

  function off(msg: string) {
    on = false;
    servers = [];
    error = msg;
  }

  async function load() {
    try {
      const s = await api.meetlingGet();
      if (!s.url) return off("Du bist nicht bei Meetling angemeldet. Das geht unter Einstellungen → Meetling.");
      const list = await api.meetlingServers();
      if (list.length === 0) return off("Dein Meetling-Konto hat keinen Server für Konferenzen.");
      servers = list;
      server = list[0]!.id;
    } catch (e) {
      off(api.errorText(e));
    }
  }

  function toggle() {
    error = "";
    servers = [];
    ready = on ? load() : null;
  }

  /** Vor dem Speichern: legt die Konferenz an, falls gewünscht. `false`:
   *  gescheitert, der Termin wird nicht gespeichert. */
  export async function ensure(): Promise<boolean> {
    if (!on || exists) return true;
    error = "";
    creating = true;
    try {
      await ready;
      if (!on || !server) return false;
      if (description.length > MAX_NOTE) {
        error = "Die Notiz ist zu lang für die Konferenzdaten. Bitte zuerst kürzen.";
        return false;
      }
      const c = await api.meetlingCreate(server);
      description = description.trim() ? `${description.trimEnd()}\n\n${c.text}` : c.text;
      if (!location.trim()) location = c.location;
      return true;
    } catch (e) {
      off(`${api.errorText(e)} Der Termin ist noch nicht gespeichert.`);
      return false;
    } finally {
      creating = false;
    }
  }
</script>

<div class="meetling" data-testid="meetling">
  {#if exists}
    <p class="hint" data-testid="meetling-vorhanden">Dieser Termin enthält eine Meetling-Konferenz.</p>
  {:else}
    <label class="check">
      <input type="checkbox" bind:checked={on} onchange={toggle} disabled={disabled || creating} aria-describedby={on ? "meetling-hinweis-termin" : undefined} data-testid="meetling-option" />
      Meetling-Konferenz
    </label>
    {#if on && servers.length > 1}
      <label>Meetling-Server
        <select bind:value={server} disabled={disabled || creating} data-testid="meetling-server">
          {#each servers as s (s.id)}<option value={s.id}>{s.name}</option>{/each}
        </select>
      </label>
    {/if}
    {#if on}<p class="hint" id="meetling-hinweis-termin">{creating ? "Konferenz wird erstellt …" : "Beim Speichern wird die Konferenz erstellt. Link und Einwahl kommen in die Notiz."}</p>{/if}
  {/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}
</div>

<style>
  .meetling {
    display: grid;
    gap: var(--sp-1);
  }
  .check {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    color: var(--text);
  }
  .hint,
  .error {
    margin: 0;
  }
</style>
