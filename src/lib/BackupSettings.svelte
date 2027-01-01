<script lang="ts">
  // Einstellungen → Sicherheit: getrennt verschlüsselte Sicherung mit
  // eigenem Wiederherstellungsgeheimnis (Konzept Abschn. 7). Speicherort und
  // Datei wählt der Kern im Systemdialog; die Oberfläche kennt keine Pfade.
  // Das Geheimnis wird genau einmal angezeigt und nicht in die
  // Zwischenablage kopiert.
  import { onMount } from "svelte";
  import * as api from "./api";
  import { fullDate } from "./format";
  import { prefs } from "./prefs.svelte";

  let status = $state<api.BackupStatus | null>(null);
  let shownSecret = $state("");
  let confirmNew = $state(false);
  let restoreSecret = $state("");
  let busy = $state(false);
  let error = $state("");
  let info = $state("");
  let missing = $state<string[]>([]);
  let accounts = $state<string[]>([]);
  let events = $state(0);
  let drafts = $state(0);

  onMount(load);

  async function load() {
    try {
      status = await api.backupStatus();
    } catch (e) {
      error = api.errorText(e);
    }
  }

  async function run(action: () => Promise<void>) {
    busy = true;
    error = "";
    info = "";
    missing = [];
    accounts = [];
    events = 0;
    drafts = 0;
    try {
      await action();
    } catch (e) {
      error = api.errorText(e);
    } finally {
      busy = false;
    }
  }

  function summary(c: api.BackupContents): string {
    const parts = [
      [c.keys, "Schlüssel"],
      [c.drafts, "Entwürfe"],
      [c.attachments, "Anhänge"],
      [c.outbox, "Sendeaufträge"],
      [c.davItems, "Kalender-/Kontakteinträge"],
      [c.accounts, "Konten"],
      [c.labels, "Labels"],
      [c.rules, "Regeln"],
      [c.macros, "Makros"],
    ] as const;
    const text = parts.filter(([n]) => n > 0).map(([n, l]) => `${n} ${l}`);
    if (c.settings) text.push("Einstellungen und Darstellung");
    return text.join(", ") || "keine neuen Einträge";
  }

  const newSecret = () =>
    run(async () => {
      confirmNew = false;
      shownSecret = await api.backupNewSecret();
      await load();
    });

  const create = () =>
    run(async () => {
      const r = await api.backupCreate();
      if (r.done && r.contents) {
        info = `Sicherung gespeichert: ${summary(r.contents)}.`;
        events = r.contents.localEvents;
        drafts = r.contents.localDrafts;
      }
      await load();
    });

  const restore = () =>
    run(async () => {
      try {
        const r = await api.backupRestore(restoreSecret);
        if (r.done && r.contents) {
          info =
            `Wiederhergestellt: ${summary(r.contents)}.` +
            (r.contents.skipped > 0 ? ` ${r.contents.skipped} schon vorhandene Einträge blieben unverändert.` : "") +
            (r.contents.outbox > 0 ? " Sendeaufträge sind angehalten: bitte im Postausgang prüfen und erst dann erneut senden." : "");
          missing = r.contents.notRestored;
          accounts = r.contents.missingAccounts;
          restoreSecret = "";
          await prefs.load();
          window.dispatchEvent(new Event(api.RESTORED));
        }
      } finally {
        await load();
      }
    });
</script>

<div class="sicherung">
  <h2 id="sicherung-titel">Sicherung</h2>
  <p class="hint">
    Sichert für eine Neuinstallation: Regeln, Makros, Labels, Favoriten, Darstellung und weitere Einstellungen,
    private Schlüssel, den Postausgang, das Adressbuch auf diesem Gerät und die Anrufliste.
    Die Datei ist mit einem eigenen Wiederherstellungsgeheimnis verschlüsselt, nicht mit dem Master-Passwort.
  </p>
  <p class="hint" data-testid="sicherung-nicht-enthalten">
    Nicht enthalten: Konten, Kalender, Entwürfe, Relay, Passwörter und die Anmeldungen bei Telefon, Chat und Meetling. Das
    gilt auch für Termine im Kalender auf diesem Gerät und für Änderungen, die noch nicht beim Server sind.
  </p>

  {#if shownSecret}
    <div class="warning" role="alert" data-testid="geheimnis-anzeige">
      <p><strong>Wiederherstellungsgeheimnis – nur jetzt sichtbar.</strong> Notiere es und bewahre es getrennt von der Sicherungsdatei auf. Ohne dieses Geheimnis lässt sich keine Sicherung öffnen.</p>
      <code class="secret" aria-label="Wiederherstellungsgeheimnis">{shownSecret}</code>
      <div class="actions">
        <button type="button" class="small" onclick={() => (shownSecret = "")} data-testid="geheimnis-notiert">Notiert – ausblenden</button>
      </div>
    </div>
  {/if}

  {#if status}
    <p class="state" data-testid="sicherung-status">
      {#if !status.hasSecret}
        Noch kein Wiederherstellungsgeheimnis eingerichtet.
      {:else if status.lastBackup}
        Letzte Sicherung: {fullDate(status.lastBackup)}
      {:else}
        Noch keine Sicherung erstellt.
      {/if}
    </p>
    <div class="actions">
      {#if status.hasSecret}
        <button type="button" disabled={busy} onclick={create} data-testid="sicherung-erstellen">Sicherung erstellen …</button>
        <button type="button" class="secondary" disabled={busy} onclick={() => (confirmNew = true)} data-testid="geheimnis-neu">Neues Geheimnis …</button>
      {:else}
        <button type="button" disabled={busy} onclick={newSecret} data-testid="geheimnis-einrichten">Geheimnis einrichten</button>
      {/if}
    </div>
    {#if confirmNew}
      <div class="warning" role="alertdialog" aria-label="Neues Wiederherstellungsgeheimnis" data-testid="geheimnis-neu-bestaetigen">
        <p>Neue Sicherungen verwenden dann das neue Geheimnis. Ältere Sicherungen lassen sich weiter nur mit dem bisherigen öffnen.</p>
        <div class="actions">
          <button type="button" class="small" disabled={busy} onclick={newSecret}>Neues Geheimnis erzeugen</button>
          <button type="button" class="small secondary" onclick={() => (confirmNew = false)}>Abbrechen</button>
        </div>
      </div>
    {/if}
  {/if}

  <h3>Wiederherstellen</h3>
  <p class="hint">Richte zuerst deine Konten wieder ein, damit Schlüssel und Regeln zugeordnet werden. Vorhandene Daten werden nie überschrieben. Wiederhergestellte Sendeaufträge bleiben angehalten, bis du sie im Postausgang prüfst.</p>
  <form onsubmit={(e) => { e.preventDefault(); restore(); }}>
    <label>Wiederherstellungsgeheimnis
      <input
        type="password"
        autocomplete="off"
        spellcheck="false"
        bind:value={restoreSecret}
        required
        data-testid="geheimnis-eingabe"
      />
    </label>
    <button type="submit" class="secondary" disabled={busy || !restoreSecret.trim()} data-testid="wiederherstellen">Sicherung auswählen und wiederherstellen …</button>
  </form>

  {#if error}<p class="error" role="alert">{error}</p>{/if}
  {#if info}<p class="info" role="status">{info}</p>{/if}
  {#if events > 0}
    <p class="warning" data-testid="termine-fehlen">Nicht gesichert: {events} {events === 1 ? "Termin" : "Termine"} im Kalender auf diesem Gerät. Nach einer Neuinstallation {events === 1 ? "ist er" : "sind sie"} weg.</p>
  {/if}
  {#if drafts > 0}
    <p class="warning" data-testid="entwuerfe-fehlen">Nicht gesichert: {drafts} {drafts === 1 ? "Entwurf" : "Entwürfe"} auf diesem Gerät. Sende oder kopiere, was du noch brauchst, bevor du die App neu installierst.</p>
  {/if}
  {#if accounts.length > 0}
    <div class="warning" data-testid="konten-fehlen">
      <p>Diese Konten fehlen hier noch. Richte sie ein und stelle die Sicherung danach noch einmal wieder her, dann kommen auch ihre Schlüssel und Regeln. Nichts wird doppelt angelegt.</p>
      <ul>{#each accounts as a, i (i)}<li>{a}</li>{/each}</ul>
    </div>
  {/if}
  {#if missing.length > 0}
    <div class="warning" data-testid="nicht-uebernommen">
      <p>Nicht übernommen, weil zum Beispiel ein Konto oder Ordner fehlt:</p>
      <ul>{#each missing as m, i (i)}<li>{m}</li>{/each}</ul>
    </div>
  {/if}
</div>

<style>
  .sicherung {
    display: grid;
    gap: var(--sp-1);
  }
  h2 {
    margin: 0 0 var(--sp-2);
  }
  h3 {
    margin: var(--sp-4) 0 0;
    font-size: var(--fs-base);
  }
  .hint,
  .state {
    margin: 0 0 var(--sp-2);
  }
  .actions {
    display: flex;
    gap: var(--sp-2);
    flex-wrap: wrap;
  }
  .warning p {
    margin: 0 0 var(--sp-2);
  }
  ul {
    margin: 0;
    padding-left: var(--sp-5);
  }
  .secret {
    display: block;
    font-family: var(--font-mono);
    font-size: var(--fs-l);
    letter-spacing: 0.04em;
    padding: var(--sp-2) var(--sp-3);
    margin-bottom: var(--sp-2);
    background: var(--bg-content);
    border-radius: var(--radius-s);
    user-select: all;
    word-break: break-all;
  }
</style>
