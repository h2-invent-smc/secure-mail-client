<script lang="ts">
  // Laufender oder eingehender Anruf über allen Ansichten, auch gesperrt
  // (dort ohne Namen). Nimmt den Fokus bewusst nicht: Wer gerade tippt, soll
  // einen Anruf nicht versehentlich annehmen.
  import * as api from "./api";
  import Icon from "./Icon.svelte";
  import { duration, KEYS, phone } from "./telephony.svelte";

  const call = $derived(phone.view.call);
  const who = $derived(call?.name || call?.number || "Unbekannte Nummer");
  const ringing = $derived(call?.phase === "incoming" || call?.phase === "answering");
  const talking = $derived(call?.phase === "active" || call?.phase === "held");

  let now = $state(Date.now());
  let keypad = $state(false);
  let sent = $state("");
  let error = $state("");

  $effect(() => {
    if (!talking) return;
    now = Date.now();
    const t = setInterval(() => (now = Date.now()), 1000);
    return () => clearInterval(t);
  });
  // Neuer Anruf: alles Alte vergessen.
  $effect(() => {
    void call?.id;
    keypad = false;
    sent = error = "";
  });

  const status = $derived.by(() => {
    switch (call?.phase) {
      case "incoming":
        return "Eingehender Anruf";
      case "answering":
        return "Wird angenommen …";
      case "dialing":
        return "Wird gewählt …";
      case "ringing":
        return "Es klingelt …";
      case "held":
        return "Von der Gegenseite gehalten";
      default:
        return call?.since ? duration(now / 1000 - call.since) : "Verbunden";
    }
  });

  async function run(f: (id: number) => Promise<void>) {
    if (!call) return;
    error = "";
    try {
      await f(call.id);
    } catch (e) {
      error = api.errorText(e);
    }
  }
  const press = (k: string) =>
    run(async (id) => {
      await api.phoneKey(id, k);
      sent = (sent + k).slice(-24);
    });
</script>

{#if call}
  <section class="call" class:ringing aria-label="Anruf" data-testid="anruf">
    <div class="who">
      <span class="av" aria-hidden="true"><Icon name="phone" size="l" /></span>
      <div class="txt">
        <p class="sr-only" role={ringing ? "alert" : "status"}>{ringing ? `Eingehender Anruf: ${who}` : ""}</p>
        <p class="name" data-testid="anruf-wer">{who}</p>
        <p class="sub">
          {#if call.name && call.number}{call.number}&nbsp;·&nbsp;{/if}{#if !call.name && call.remoteName}laut Netz „{call.remoteName}“&nbsp;·&nbsp;{/if}<span data-testid="anruf-status">{status}</span>{#if call.muted}&nbsp;· Mikrofon aus{/if}{#if talking && call.encrypted && call.e2e.state !== "active"}<span data-testid="anruf-verschluesselt">&nbsp;· bis zum Anbieter verschlüsselt</span>{/if}
        </p>
      </div>
    </div>
    {#if talking && call.e2e.state !== "off"}
      <div class="e2e" class:ok={call.e2e.state === "active"} class:bad={call.e2e.state === "broken" || call.e2e.state === "failed"} role="status" data-testid="anruf-e2e">
        {#if call.e2e.state === "pending"}
          <p>Ende-zu-Ende-Verschlüsselung wird aufgebaut …</p>
        {:else if call.e2e.state === "active"}
          <p class="head"><Icon name="lock" size="s" /> Ende-zu-Ende verschlüsselt</p>
          <p class="code" data-testid="anruf-code">{call.e2e.code}</p>
          <p class="sub">Lest euch den Code vor. Nur wenn er auf beiden Seiten gleich ist, hört niemand mit.</p>
        {:else if call.e2e.state === "broken"}
          <p class="head">Verschlüsselung gestört</p>
          <p class="sub">Es kommt kein gültiger Ton an. Dein Ton geht weiter nur verschlüsselt hinaus. Kommt die Verbindung nicht zurück, leg auf und ruf erneut an.</p>
        {:else}
          <p class="head">Nicht Ende-zu-Ende verschlüsselt</p>
          <p class="sub">
            Die Gegenseite kann es nicht, oder der Anbieter wandelt den Ton um.
            {call.e2e.waiting ? "Dein Mikrofon ist aus, bis du entscheidest." : "Das Gespräch läuft ohne weiter."}
          </p>
          <div class="actions">
            {#if call.e2e.waiting}
              <button type="button" class="small danger" onclick={() => run(api.phoneUnsecured)} data-testid="anruf-e2e-ohne">Ohne Ende-zu-Ende sprechen</button>
            {/if}
            <button type="button" class="small secondary" onclick={() => run(api.phoneSecure)} data-testid="anruf-e2e-erneut">Erneut versuchen</button>
          </div>
        {/if}
      </div>
    {/if}
    <div class="actions">
      {#if ringing}
        <button type="button" disabled={call.phase === "answering"} onclick={() => run(api.phoneAnswer)} data-testid="anruf-annehmen">
          <Icon name="phone" /> Annehmen
        </button>
        <button type="button" class="danger" onclick={() => run(api.phoneHangup)} data-testid="anruf-ablehnen">
          <Icon name="hangup" /> Ablehnen
        </button>
      {:else}
        {#if talking}
          <button type="button" class="secondary" aria-pressed={call.muted} onclick={() => run((id) => api.phoneMute(id, !call.muted))} data-testid="anruf-stumm">
            <Icon name={call.muted ? "micOff" : "mic"} /> {call.muted ? "Mikrofon einschalten" : "Stummschalten"}
          </button>
          <button type="button" class="secondary" aria-expanded={keypad} onclick={() => (keypad = !keypad)} data-testid="anruf-tasten">
            <Icon name="keypad" /> Tasten
          </button>
          {#if call.e2e.state === "off"}
            <button type="button" class="secondary" title="Die Gegenseite braucht ebenfalls den Secure Mail Client" onclick={() => run(api.phoneSecure)} data-testid="anruf-e2e-an">
              <Icon name="lock" /> Ende-zu-Ende verschlüsseln
            </button>
          {/if}
        {/if}
        <button type="button" class="danger" onclick={() => run(api.phoneHangup)} data-testid="anruf-auflegen">
          <Icon name="hangup" /> Auflegen
        </button>
      {/if}
    </div>
    {#if keypad && talking}
      <div class="pad" role="group" aria-label="Tastenwahl">
        <p class="sent" aria-live="polite">{sent || "\u00a0"}</p>
        {#each KEYS as k (k)}
          <button type="button" class="secondary" disabled={call.phase !== "active"} onclick={() => press(k)}>{k}</button>
        {/each}
      </div>
    {/if}
    {#if error}<p class="error" role="alert">{error}</p>{/if}
  </section>
{/if}

<style>
  .call {
    position: fixed;
    top: calc(var(--titlebar-h) + var(--sp-2));
    left: 50%;
    transform: translateX(-50%);
    /* Über Dialogen (30) und Einstellungen: Ein Anruf ist immer bedienbar. */
    z-index: 60;
    width: min(440px, calc(100% - 2 * var(--sp-4)));
    display: grid;
    gap: var(--sp-3);
    padding: var(--sp-4);
    border-radius: var(--radius-l);
    background: var(--bg-content);
    box-shadow: var(--shadow-dialog);
  }
  .ringing {
    outline: 2px solid var(--accent);
  }
  .who {
    display: flex;
    align-items: center;
    gap: var(--sp-3);
    min-width: 0;
  }
  .av {
    width: 40px;
    height: 40px;
    flex: none;
    display: grid;
    place-items: center;
    border-radius: 50%;
    background: var(--accent-soft);
    color: var(--accent);
  }
  .txt {
    min-width: 0;
  }
  p {
    margin: 0;
  }
  .name {
    font-size: var(--fs-l);
    font-weight: 600;
    overflow-wrap: anywhere;
  }
  .sub {
    font-size: var(--fs-s);
    color: var(--text-2);
    font-variant-numeric: tabular-nums;
    overflow-wrap: anywhere;
  }
  .e2e {
    display: grid;
    gap: var(--sp-1);
    padding: var(--sp-2) var(--sp-3);
    border-radius: var(--radius-m);
    background: var(--bg-subtle);
  }
  .e2e.ok {
    background: var(--ok-bg);
  }
  .e2e .head {
    display: flex;
    align-items: center;
    gap: var(--sp-1);
    font-weight: 600;
  }
  .e2e.ok .head {
    color: var(--ok);
  }
  .e2e.bad .head {
    color: var(--danger);
  }
  .code {
    font-family: var(--font-mono);
    font-size: var(--fs-title);
    letter-spacing: 0.04em;
    user-select: text;
  }
  .actions button {
    display: inline-flex;
    align-items: center;
    gap: var(--sp-1);
  }
  .pad {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: var(--sp-2);
  }
  .pad button {
    justify-self: stretch;
    min-height: 36px;
    font-size: var(--fs-l);
  }
  .sent {
    grid-column: 1 / -1;
    text-align: center;
    font-family: var(--font-mono);
  }
</style>
