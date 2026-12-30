<script lang="ts">
  // Vergleich mit einem eigenen Gerät oder einer Person: Beide Seiten sehen
  // dieselben sieben Symbole. Liegt über allen Bereichen, weil Anfragen
  // jederzeit eintreffen.
  import * as api from "./api";
  import { focusNow } from "./focus";

  let { compare }: { compare: api.ChatCompare } = $props();

  const CANCELLED: Record<api.ChatCancelled, string> = {
    here: "Der Vergleich ist abgebrochen.",
    there: "Die andere Seite hat abgebrochen.",
    timeout: "Der Vergleich hat zu lange gedauert. Bitte beginne neu.",
    mismatch: "Die Symbole stimmen nicht überein. Möglicherweise liest jemand mit. Bestätige nichts und versuche es über eine andere Verbindung erneut.",
    elsewhere: "Die Anfrage wurde auf einem anderen Gerät beantwortet.",
    unproven: "Die Symbole wurden verglichen, aber die Bestätigung ist nicht nachgewiesen. Es gilt noch nichts als bestätigt. Prüfe die Verbindung und beginne neu.",
    other: "Der Vergleich ist fehlgeschlagen. Bitte beginne neu.",
  };

  let busy = $state(false);
  let error = $state("");
  const who = $derived(compare.own ? "deinem anderen Gerät" : compare.person.name);
  const ended = $derived(compare.stage === "done" || compare.stage === "cancelled");

  async function run(f: () => Promise<void>) {
    busy = true;
    error = "";
    try {
      await f();
    } catch (e) {
      error = api.errorText(e);
    } finally {
      busy = false;
    }
  }
  const close = () => run(api.chatCompareClose);
  function key(e: KeyboardEvent) {
    if (e.key !== "Escape") return;
    e.preventDefault();
    void close();
  }
</script>

<div class="modal-backdrop" role="presentation">
  <div class="modal" role="dialog" aria-modal="true" aria-labelledby="vergleich-titel" tabindex="-1" use:focusNow onkeydown={key} data-testid="chat-vergleich">
    <h2 id="vergleich-titel">{compare.own ? "Gerät bestätigen" : "Person bestätigen"}</h2>
    {#if !compare.own}<p class="id">{compare.person.name}{compare.person.name.includes(compare.person.id) ? "" : ` (${compare.person.id})`}</p>{/if}
    <div class="stage" aria-live="polite">
      {#if compare.stage === "asked"}
        <p>{compare.own ? "Ein anderes Gerät mit deinem Konto möchte bestätigt werden." : "Diese Person möchte mit dir Symbole vergleichen."}</p>
        <p class="hint">{compare.own ? "Fahre nur fort, wenn du dich gerade selbst dort angemeldet hast." : "Vergleicht am besten persönlich oder am Telefon, nicht in diesem Chat."}</p>
      {:else if compare.stage === "waiting"}
        <p role="status">Warten auf {compare.own ? "dein anderes Gerät" : compare.person.name} …</p>
        {#if !compare.incoming}<p class="hint">{compare.own ? "Öffne dort die Matrix-App und nimm die Anfrage an." : "Die Anfrage steht im gemeinsamen Chat."}</p>{/if}
      {:else if compare.stage === "compare"}
        <p>Zeigt {compare.own ? "das andere Gerät" : `die App von ${compare.person.name}`} dieselben Symbole in derselben Reihenfolge?</p>
        <ol data-testid="vergleich-symbole">
          {#each compare.with as [symbol, name], n (n)}<li><span class="symbol" aria-hidden="true">{symbol}</span>{name}</li>{/each}
        </ol>
        {#if !compare.own}<p class="hint">Vergleicht persönlich oder am Telefon, nicht in diesem Chat.</p>{/if}
      {:else if compare.stage === "matched"}
        <p role="status">Bestätigt. Warten auf {who} …</p>
      {:else if compare.stage === "done"}
        <p role="status">{compare.own ? "Das Gerät ist bestätigt." : `${compare.person.name} ist bestätigt.`}</p>
        {#if !compare.own}<p class="hint">Meldet sich künftig jemand anderes unter dieser Adresse, warnt dich die App.</p>{/if}
      {:else if compare.stage === "cancelled"}
        <p role="alert">{CANCELLED[compare.with]}</p>
      {/if}
    </div>
    {#if error}<p class="error" role="alert">{error}</p>{/if}
    <div class="actions">
      {#if compare.stage === "asked"}
        <button type="button" disabled={busy} onclick={() => run(api.chatCompareAccept)} data-testid="vergleich-annehmen">Vergleichen</button>
      {:else if compare.stage === "compare"}
        <button type="button" disabled={busy} onclick={() => run(() => api.chatCompareAnswer(true))} data-testid="vergleich-gleich">Ja, sie sind gleich</button>
        <button type="button" class="danger" disabled={busy} onclick={() => run(() => api.chatCompareAnswer(false))} data-testid="vergleich-anders">Nein, sie sind anders</button>
      {/if}
      <button type="button" class="secondary" disabled={busy} onclick={close} data-testid="vergleich-schliessen">{ended ? "Schließen" : compare.stage === "asked" ? "Ablehnen" : "Abbrechen"}</button>
    </div>
  </div>
</div>

<style>
  h2,
  p {
    margin: 0;
  }
  .stage {
    display: grid;
    gap: var(--sp-3);
  }
  .id {
    color: var(--text-2);
    overflow-wrap: anywhere;
  }
  ol {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: var(--sp-3) var(--sp-2);
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: grid;
    justify-items: center;
    gap: var(--sp-1);
    font-size: var(--fs-s);
    text-align: center;
    overflow-wrap: anywhere;
  }
  .symbol {
    font-size: 32px;
    line-height: 1.2;
  }
</style>
