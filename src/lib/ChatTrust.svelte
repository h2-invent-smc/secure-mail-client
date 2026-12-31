<script lang="ts">
  // Einstellungen → Chat → Sicherheit: dieses Gerät bestätigen, Nachrichten
  // wiederherstellen, Geräte des Kontos.
  import { onDestroy } from "svelte";
  import * as api from "./api";
  import { copyText } from "./clipboard";
  import Icon from "./Icon.svelte";
  import { trust } from "./trustStore.svelte";

  const view = $derived(trust.view);
  const open = $derived(view.device === "unconfirmed" || view.recovery === "incomplete");

  type Step = "enter" | "replace" | "reset" | "password" | "browser";
  let step = $state<Step | null>(null);
  let entered = $state("");
  let password = $state("");
  /** Nur bis „Fertig“; nirgends gespeichert. */
  let created = $state("");
  let busy = $state(false);
  let error = $state("");
  let info = $state("");
  let devices = $state<api.ChatDevice[] | null>(null);

  // Nach dem Bestätigen ändert sich die Liste.
  $effect(() => {
    if (view.device === "unknown") return;
    void view.compare?.stage;
    void api
      .chatDevices()
      .then((l) => (devices = l))
      .catch(() => {});
  });
  onDestroy(() => {
    if (step === "password" || step === "browser") void api.chatResetCancel();
  });

  async function run(f: () => Promise<void>) {
    busy = true;
    error = info = "";
    try {
      await f();
    } catch (e) {
      error = api.errorText(e);
    } finally {
      busy = false;
    }
  }
  const go = (s: Step | null) => {
    step = s;
    error = info = "";
  };

  const create = (replace: boolean) =>
    run(async () => {
      created = await api.chatRecoveryCreate(replace);
      step = null;
    });
  const recover = () =>
    run(async () => {
      await api.chatRecover(entered);
      entered = "";
      step = null;
      info = "Das Gerät ist bestätigt. Ältere Nachrichten werden lesbar, sobald ihre Schlüssel geladen sind.";
    });
  const fresh = "Du hast eine neue Identität. Richte jetzt die Wiederherstellung neu ein.";
  const reset = () =>
    run(async () => {
      const next = await api.chatReset();
      if (next === "done") {
        step = null;
        info = fresh;
        return;
      }
      step = next;
      if (next === "browser") await finish(null);
    });
  async function finish(pw: string | null) {
    await api.chatResetFinish(pw);
    step = null;
    info = fresh;
  }
  const withPassword = () =>
    run(async () => {
      const pw = password;
      password = "";
      await finish(pw);
    });
  const cancelReset = () => {
    void api.chatResetCancel();
    go(null);
  };
  const seen = (t: number) => new Date(t).toLocaleDateString("de-DE", { day: "numeric", month: "long", year: "numeric" });
</script>

{#if view.device !== "unknown"}
  <section class="card" aria-labelledby="chat-sicher-titel" data-testid="chat-sicherheit">
    <h2 id="chat-sicher-titel">Sicherheit</h2>
    {#if view.device === "confirmed"}
      <p class="line ok"><Icon name="check" size="s" /> Dieses Gerät ist bestätigt.</p>
      {#if view.recovery === "incomplete"}
        <p class="line warn"><Icon name="warning" size="s" /> Der Zugriff auf die Sicherung der Schlüssel fehlt noch.</p>
        <p class="hint">Ältere Nachrichten werden erst lesbar, wenn du den Wiederherstellungsschlüssel eingibst oder mit einem anderen Gerät vergleichst.</p>
      {/if}
    {:else}
      <p class="line warn"><Icon name="warning" size="s" /> Dieses Gerät ist noch nicht bestätigt.</p>
      <p class="hint">Bis dahin kann es in verschlüsselten Räumen nicht senden und ältere Nachrichten nicht lesen.</p>
    {/if}

    {#if created}
      <div class="key">
        <p><strong>Dein Wiederherstellungsschlüssel</strong></p>
        <code data-testid="chat-schluessel">{created}</code>
        <p class="hint">Bewahre ihn außerhalb dieses Geräts auf, z. B. in einem Passwortmanager. Die App zeigt ihn nur jetzt. Wer ihn hat und sich bei deinem Konto anmeldet, kann deine Nachrichten lesen.</p>
        <div class="actions">
          <button type="button" onclick={() => copyText(created, "Schlüssel")}>Kopieren</button>
          <button type="button" class="secondary" onclick={() => (created = "")} data-testid="chat-schluessel-fertig">Ich habe ihn gesichert</button>
        </div>
      </div>
    {:else if step === "enter"}
      <form onsubmit={(e) => { e.preventDefault(); void recover(); }}>
        <label>Wiederherstellungsschlüssel
          <input type="password" autocomplete="off" spellcheck="false" maxlength="200" bind:value={entered} required data-testid="chat-schluessel-eingabe" />
        </label>
        <div class="actions">
          <button type="submit" disabled={busy || !entered.trim()}>{busy ? "Wird geprüft …" : "Bestätigen"}</button>
          <button type="button" class="secondary" disabled={busy} onclick={() => { entered = ""; go(null); }}>Abbrechen</button>
        </div>
      </form>
    {:else if step === "replace"}
      <p>Danach gilt der bisherige Wiederherstellungsschlüssel nicht mehr.</p>
      <div class="actions">
        <button type="button" disabled={busy} onclick={() => create(true)} data-testid="chat-schluessel-neu-ja">Neuen Schlüssel erstellen</button>
        <button type="button" class="secondary" disabled={busy} onclick={() => go(null)}>Abbrechen</button>
      </div>
    {:else if step === "reset"}
      <p>Nur nötig, wenn du weder ein bestätigtes Gerät noch den Wiederherstellungsschlüssel hast.</p>
      <ul class="points">
        <li>Ältere verschlüsselte Nachrichten, deren Schlüssel nur in der Sicherung liegen, bleiben unlesbar.</li>
        <li>Deine anderen Geräte müssen neu bestätigt werden.</li>
        <li>Deine Kontakte sehen einen Hinweis auf deine neue Identität.</li>
      </ul>
      <div class="actions">
        <button type="button" class="danger" disabled={busy} onclick={reset} data-testid="chat-neu-ja">Identität zurücksetzen</button>
        <button type="button" class="secondary" disabled={busy} onclick={() => go(null)}>Abbrechen</button>
      </div>
    {:else if step === "password"}
      <form onsubmit={(e) => { e.preventDefault(); void withPassword(); }}>
        <label>Passwort des Matrix-Kontos
          <input type="password" autocomplete="off" maxlength="1024" bind:value={password} required data-testid="chat-neu-passwort" />
        </label>
        <div class="actions">
          <button type="submit" class="danger" disabled={busy}>{busy ? "Wird zurückgesetzt …" : "Identität zurücksetzen"}</button>
          <button type="button" class="secondary" disabled={busy} onclick={cancelReset}>Abbrechen</button>
        </div>
      </form>
    {:else if step === "browser"}
      <p role="status">{busy ? "Bitte stimme im Browser zu. Danach geht es hier weiter." : "Im Browser fehlt noch die Zustimmung."}</p>
      <div class="actions">
        {#if !busy}<button type="button" onclick={() => run(() => finish(null))}>Weiter warten</button>{/if}
        <button type="button" class="secondary" onclick={cancelReset}>Abbrechen</button>
      </div>
    {:else if open}
      <div class="actions">
        {#if view.others}<button type="button" disabled={busy} onclick={() => run(() => api.chatCompareStart(null))} data-testid="chat-geraet-vergleichen">Mit anderem Gerät vergleichen</button>{/if}
        {#if view.recovery !== "off"}<button type="button" class:secondary={view.others} onclick={() => go("enter")} data-testid="chat-schluessel-eingeben">Schlüssel eingeben …</button>{/if}
        <button type="button" class="secondary" onclick={() => go("reset")} data-testid="chat-neu">Beides fehlt …</button>
      </div>
    {:else if view.recovery === "off"}
      <p>Ohne Wiederherstellung verlierst du verschlüsselte Nachrichten, wenn du alle Geräte abmeldest oder verlierst.</p>
      <div class="actions"><button type="button" disabled={busy} onclick={() => create(false)} data-testid="chat-wiederherstellung">{busy ? "Wird eingerichtet …" : "Wiederherstellung einrichten"}</button></div>
    {:else if view.recovery === "on"}
      <p class="line ok"><Icon name="check" size="s" /> Die Wiederherstellung ist eingerichtet.</p>
      <p class="hint">Die Schlüssel deiner Nachrichten liegen verschlüsselt auf dem Matrix-Server. Er kann sie nicht lesen.</p>
      <div class="actions"><button type="button" class="secondary" onclick={() => go("replace")} data-testid="chat-schluessel-neu">Neuer Schlüssel …</button></div>
    {/if}
    {#if error}<p class="error" role="alert">{error}</p>{/if}
    {#if info}<p class="hint" role="status">{info}</p>{/if}

    {#if devices?.length}
      <h3>Geräte mit deinem Konto</h3>
      <ul class="devices" data-testid="chat-geraete">
        {#each devices as d (d.id)}
          <li>
            <span><strong>{d.name || d.id}</strong>{d.this ? " (dieses Gerät)" : ""}<br /><span class="hint">{d.id}{d.seen ? ` · zuletzt ${seen(d.seen)}` : ""}</span></span>
            <span class="line" class:ok={d.confirmed} class:warn={!d.confirmed}><Icon name={d.confirmed ? "check" : "warning"} size="s" /> {d.confirmed ? "bestätigt" : "nicht bestätigt"}</span>
          </li>
        {/each}
      </ul>
      <p class="hint">Ein Gerät, das du nicht kennst, meldest du in den Kontoeinstellungen deines Matrix-Servers ab. Ändere dort auch dein Passwort.</p>
    {/if}
  </section>
{/if}

<style>
  .card,
  form,
  .key {
    display: grid;
    gap: var(--sp-2);
    justify-items: start;
  }
  .card {
    padding: var(--sp-4);
    border: 1px solid var(--line);
    border-radius: var(--radius-l);
  }
  form {
    width: min(100%, 520px);
  }
  h2,
  h3,
  p,
  ul {
    margin: 0;
  }
  h3 {
    margin-top: var(--sp-2);
    font-size: var(--fs-base);
  }
  .line {
    display: flex;
    align-items: center;
    gap: var(--sp-1);
    white-space: nowrap;
  }
  .ok {
    color: var(--ok);
  }
  .warn {
    color: var(--warn);
  }
  .key {
    padding: var(--sp-3);
    border-radius: var(--radius-m);
    background: var(--bg-subtle);
  }
  code {
    font-size: var(--fs-m);
    overflow-wrap: anywhere;
    user-select: all;
  }
  .points {
    padding-left: var(--sp-5);
  }
  .devices {
    display: grid;
    gap: var(--sp-2);
    justify-self: stretch;
    padding: 0;
    list-style: none;
  }
  .devices li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--sp-3);
    overflow-wrap: anywhere;
  }
</style>
