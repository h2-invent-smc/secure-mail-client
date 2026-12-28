<script lang="ts">
  // Standardprogramm für mailto-Links (Einstellungen → Sicherheit) oder
  // tel-Links (→ Telefon). macOS: Anleitung; Windows/Linux: Knopf.
  import { onMount } from "svelte";
  import * as api from "./api";

  let { kind = "mail" }: { kind?: "mail" | "tel" } = $props();
  const tel = $derived(kind === "tel");

  let info = $state<api.DefaultMailInfo | null>(null);
  let busy = $state(false);
  let error = $state("");
  let done = $state("");

  onMount(() => {
    (tel ? api.telStatus() : api.mailtoStatus()).then(
      (i) => (info = i),
      () => (info = null),
    );
  });

  async function register() {
    busy = true;
    error = done = "";
    try {
      await (tel ? api.telRegisterDefault() : api.mailtoRegisterDefault());
      done =
        info?.platform === "windows"
          ? `Angemeldet. Wähle in den geöffneten Standard-Apps unter „${tel ? "TEL" : "E-Mail"}“ den Secure Mailclient.`
          : `Der Secure Mailclient öffnet jetzt ${tel ? "tel" : "mailto"}-Links.`;
      info = await (tel ? api.telStatus() : api.mailtoStatus()).catch(() => info);
    } catch (e) {
      error = api.errorText(e);
    } finally {
      busy = false;
    }
  }
</script>

{#if tel}
  <h2 id="standard-tel-titel">Telefonnummern in anderen Programmen</h2>
  <p class="hint">
    Klicks auf Telefonnummern (tel-Links) in anderen Programmen und auf Webseiten öffnen hier das Wählfeld mit der
    Nummer. Gewählt wird erst, wenn du auf „Anrufen“ klickst.
  </p>
{:else}
  <h2 id="standard-titel">Standard-Mailprogramm</h2>
  <p class="hint">
    Klicks auf E-Mail-Adressen (mailto-Links) in anderen Programmen öffnen hier ein neues Schreibfenster mit Empfänger,
    Betreff und Text aus dem Link. Anhänge aus Links werden nie übernommen, gesendet wird nur auf deinen Klick.
  </p>
{/if}
{#if info?.platform === "macos" && tel}
  <ol class="steps" data-testid="standard-macos">
    <li>Die App „Telefon“ oder „FaceTime“ öffnen.</li>
    <li>Einstellungen → Allgemein.</li>
    <li>Beim Standard für Anrufe den Secure Mailclient wählen. In manchen Versionen von macOS 26 fehlt diese Auswahl.</li>
  </ol>
{:else if info?.platform === "macos"}
  <ol class="steps" data-testid="standard-macos">
    <li>Apple Mail öffnen (dort muss ein Konto eingerichtet sein).</li>
    <li>Mail → Einstellungen → Allgemein.</li>
    <li>Unter „Standard-E-Mail-Programm“ den Secure Mailclient wählen.</li>
  </ol>
{:else if info}
  {#if info.registered}<p class="status" data-testid="standard-status">Als Programm für {tel ? "tel" : "mailto"}-Links angemeldet.</p>{/if}
  <button type="button" disabled={busy} onclick={register} data-testid="standard-festlegen">
    {tel ? "Als Telefonprogramm festlegen" : "Als Standard-Mailprogramm festlegen"}
  </button>
{/if}
{#if done}<p class="info" role="status">{done}</p>{/if}
{#if error}<p class="error" role="alert">{error}</p>{/if}

<style>
  h2 {
    margin: 0 0 var(--sp-2);
  }
  .steps {
    margin: 0;
    padding-left: var(--sp-5);
    color: var(--text);
    font-size: var(--fs-base);
  }
  .status {
    margin: 0 0 var(--sp-2);
    color: var(--text);
  }
</style>
