<script lang="ts">
  // Termin bearbeiten: Knopf „Meetling-Konferenz“, standardmäßig aus. Nur
  // wenn sie an ist, legt das Speichern des Termins eine Konferenz an
  // (`ensure`) und trägt sie in Notiz und Ort ein. An Meetling geht nur die
  // Wahl des Servers, kein Termininhalt.
  // Das Anlegen lässt sich nicht zurücknehmen und nicht gefahrlos
  // wiederholen: Nach einem Fehler ist die Option wieder aus, ein weiteres
  // Speichern legt also nie unbemerkt eine zweite Konferenz an.
  import { tick } from "svelte";
  import * as api from "./api";
  import Icon from "./Icon.svelte";
  import MeetlingSettings from "./MeetlingSettings.svelte";

  let {
    description = $bindable(),
    location = $bindable(),
    creating = $bindable(false),
    url = $bindable(),
    disabled = false,
  }: { description: string; location: string; creating?: boolean; url: string | null | undefined; disabled?: boolean } = $props();

  // `url`: Installation, bei der der Nutzer angemeldet ist; `null`: nicht
  // angemeldet, `undefined`: noch unbekannt.

  /** Platz für den Konferenztext (die Notiz fasst 10.000 Zeichen). */
  const MAX_NOTE = 8000;
  const exists = $derived(/Meetling-Konferenz\s+Teilnehmen:/.test(description));

  let on = $state(false);
  let signingIn = $state(false);
  let button = $state<HTMLButtonElement | null>(null);
  let servers = $state<api.MeetlingServer[]>([]);
  let server = $state("");
  let error = $state("");
  /** Laufende Abfrage der Server; das Speichern wartet darauf. */
  let ready: Promise<void> | null = null;

  function off(msg: string) {
    on = false;
    servers = [];
    error = msg;
    // Abgelaufene Anmeldung: Der Kern hat sie entfernt, hier neu anbieten.
    void api.meetlingGet().then(
      (s) => (url = s.url),
      () => {},
    );
  }

  function signedIn(s: api.MeetlingStatus) {
    url = s.url;
    signingIn = false;
    void tick().then(() => button?.focus());
  }

  async function load() {
    try {
      const list = await api.meetlingServers();
      if (list.length === 0) return off("Dein Meetling-Konto hat keinen Server für Konferenzen.");
      servers = list;
      // Bei mehreren wählt der Mensch, nie die Reihenfolge der Liste.
      server = list.length === 1 ? list[0]!.id : "";
    } catch (e) {
      off(api.errorText(e));
    }
  }

  function toggle() {
    on = !on;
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
      if (!on) return false;
      if (!server) {
        error = "Bitte einen Meetling-Server wählen. Der Termin ist noch nicht gespeichert.";
        return false;
      }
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
  {:else if url === null}
    {#if signingIn}
      <div class="login" role="group" aria-label="Bei Meetling anmelden" data-testid="meetling-anmeldung">
        <MeetlingSettings onlogin={signedIn} onclose={() => (signingIn = false)} />
      </div>
    {:else}
      <button type="button" class="secondary add" {disabled} onclick={() => { error = ""; signingIn = true; }} data-testid="meetling-termin-anmelden">
        <Icon name="video" size="s" /> Bei Meetling anmelden
      </button>
    {/if}
  {:else if url}
    <button
      type="button"
      class="add"
      class:secondary={!on}
      aria-pressed={on}
      bind:this={button}
      onclick={toggle}
      disabled={disabled || creating}
      aria-describedby={on ? "meetling-hinweis-termin" : undefined}
      data-testid="meetling-option"
    >
      <Icon name={on ? "check" : "video"} size="s" /> Meetling-Konferenz
    </button>
    {#if on && servers.length}
      <label>Meetling-Server
        <select bind:value={server} disabled={disabled || creating} data-testid="meetling-server">
          {#if servers.length > 1}<option value="" disabled>Bitte wählen</option>{/if}
          {#each servers as s (s.id)}<option value={s.id}>{s.name}</option>{/each}
        </select>
      </label>
    {/if}
    {#if on}<p class="hint" id="meetling-hinweis-termin">{creating ? "Konferenz wird erstellt …" : "Beim Speichern wird die Konferenz erstellt. Link und Einwahl kommen in die Notiz. Erneut klicken schaltet sie wieder aus."}</p>{/if}
  {/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}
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
  .login {
    padding: var(--sp-3);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-m);
  }
  .hint,
  .error {
    margin: 0;
  }
</style>
