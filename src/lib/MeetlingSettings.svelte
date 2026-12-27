<script lang="ts">
  // Einstellungen → Meetling: an- und abmelden.
  // Die Anmeldung läuft in einem eigenen Fenster (auch SSO), ersatzweise im
  // Browser mit Einfügen der Antwort. Das Token bleibt im Kern.
  import { onDestroy, onMount, tick } from "svelte";
  import * as api from "./api";

  let {
    onlogin,
    onclose,
  }: {
    /** Im Termin eingebettet: nur die Anmeldung, ohne Überschrift. */
    onlogin?: (s: api.MeetlingStatus) => void;
    onclose?: () => void;
  } = $props();

  let field = $state<HTMLInputElement | null>(null);
  let status = $state<api.MeetlingStatus | null>(null);
  let url = $state("");
  let error = $state("");
  let info = $state("");
  /** Anmeldefenster offen. */
  let waiting = $state(false);
  let busy = $state(false);
  /** Ersatzweg: Antwort aus dem Browser einfügen. */
  let paste = $state(false);
  let answer = $state("");
  let askLogout = $state(false);
  let logoutBox = $state<HTMLDivElement | null>(null);

  onMount(() => {
    api.meetlingGet().then(
      (s) => {
        status = s ?? null;
        url = s?.fixedUrl ?? "";
        if (onlogin) void tick().then(() => field?.focus());
      },
      (e) => (error = api.errorText(e)),
    );
  });
  // Einstellungen geschlossen: kein Anmeldefenster zurücklassen.
  onDestroy(() => {
    if (waiting) void api.meetlingLoginCancel().catch(() => {});
  });

  function done(s: api.MeetlingStatus) {
    status = s;
    if (!s.url) return;
    paste = false;
    answer = "";
    info = "Angemeldet.";
    onlogin?.(s);
  }

  async function login() {
    error = info = "";
    if (!url.trim()) {
      error = "Bitte die Adresse deiner Meetling-Installation eingeben.";
      return;
    }
    waiting = true;
    try {
      const s = await api.meetlingLogin(url);
      done(s);
      if (!s.url) info = "Anmeldung abgebrochen.";
    } catch (e) {
      error = api.errorText(e);
    } finally {
      waiting = false;
    }
  }

  async function run(f: () => Promise<unknown>) {
    error = info = "";
    busy = true;
    try {
      await f();
    } catch (e) {
      error = api.errorText(e);
    } finally {
      busy = false;
    }
  }

  function submit() {
    if (waiting || busy || paste) return;
    if (status?.window) void login();
    else paste = true;
  }
  /** Kein eigenes Formular: Im Termin würde es im Terminformular liegen, und
   *  Enter würde den Termin speichern. */
  function enter(e: KeyboardEvent, f: () => void) {
    if (e.key !== "Enter") return;
    e.preventDefault();
    f();
  }

  const openBrowser = () => run(() => api.meetlingLoginBrowser(url));
  const usePaste = () =>
    run(async () => {
      const text = answer;
      answer = "";
      done(await api.meetlingLoginPaste(url, text));
    });
  const back = () => api.meetlingLoginReturn(url).catch((e) => (error = api.errorText(e)));

  function startLogout() {
    error = info = "";
    askLogout = true;
    void tick().then(() => logoutBox?.querySelector<HTMLButtonElement>("button")?.focus());
  }
  const logout = (everywhere: boolean) =>
    run(async () => {
      const before = status?.url ?? "";
      status = await api.meetlingLogout(everywhere);
      url = status.fixedUrl ?? before;
      askLogout = false;
      info = "Abgemeldet.";
    });
</script>

{#if !onlogin}<h2 id="meetling-titel">Meetling-Konferenzen</h2>{/if}
{#if status?.url}
  <p class="hint">
    Angemeldet als <b data-testid="meetling-name">{status.name}</b> bei {status.url}{status.fixedUrl ? " (vom Relay vorgegeben)" : ""}. Konferenzen fügst du beim Bearbeiten eines Termins hinzu.
  </p>
  {#if askLogout}
    <div class="box" role="group" aria-labelledby="meetling-abmelden-frage" bind:this={logoutBox}>
      <p id="meetling-abmelden-frage">Wo abmelden? „Überall“ gilt auch für das Outlook-Add-in, das dieselbe Anmeldung nutzt.</p>
      <div class="actions">
        <button type="button" disabled={busy} onclick={() => logout(false)} data-testid="meetling-abmelden-hier">Nur auf diesem Gerät</button>
        <button type="button" class="danger" disabled={busy} onclick={() => logout(true)} data-testid="meetling-abmelden-ueberall">Überall</button>
        <button type="button" class="secondary" disabled={busy} onclick={() => (askLogout = false)}>Abbrechen</button>
      </div>
    </div>
  {:else}
    <button type="button" class="secondary" onclick={startLogout} data-testid="meetling-abmelden">Abmelden …</button>
  {/if}
{:else if status}
  <p class="hint" id="meetling-hinweis">Melde dich an, um in Terminen Konferenzen zu erstellen. Mit Relay müssen die Hosts von Meetling und der Anmeldung (SSO) dort freigegeben sein.</p>
  <div class="fields">
    <label>Adresse der Installation
      <input
        type="text"
        inputmode="url"
        autocomplete="off"
        spellcheck="false"
        maxlength="500"
        placeholder="https://meetling.example.org"
        bind:value={url}
        bind:this={field}
        onkeydown={(e) => enter(e, submit)}
        disabled={waiting || busy}
        readonly={!!status.fixedUrl}
        aria-describedby={status.fixedUrl ? "meetling-hinweis meetling-vorgegeben" : "meetling-hinweis"}
        data-testid="meetling-adresse"
      />
    </label>
    {#if status.fixedUrl}<p class="hint" id="meetling-vorgegeben" data-testid="meetling-vorgegeben">Vom Relay vorgegeben. Die Adresse lässt sich nicht ändern.</p>{/if}
    {#if waiting}
      <p class="hint" role="status">Melde dich im geöffneten Fenster an. Kehrt es danach nicht von selbst zurück, hilft „Zurück zu Meetling“.</p>
      <div class="actions">
        <button type="button" class="secondary" onclick={back} data-testid="meetling-zurueck">Zurück zu Meetling</button>
        <button type="button" class="secondary" onclick={() => void api.meetlingLoginCancel()} data-testid="meetling-abbrechen">Abbrechen</button>
      </div>
    {:else if !paste}
      {#if status.window}
        <div class="actions">
          <button type="button" onclick={submit} disabled={busy} data-testid="meetling-anmelden">Anmelden …</button>
          <button type="button" class="secondary" disabled={busy} onclick={() => (paste = true)} data-testid="meetling-ersatzweg">Im Browser anmelden …</button>
          {#if onclose}<button type="button" class="secondary" onclick={onclose} data-testid="meetling-anmeldung-zu">Abbrechen</button>{/if}
        </div>
      {:else}
        <p class="hint">Mit eingeschaltetem Relay geht die Anmeldung unter macOS nur über den Browser. Der Browser nutzt das Relay nicht.</p>
        <button type="button" onclick={submit} disabled={busy} data-testid="meetling-ersatzweg">Im Browser anmelden …</button>
      {/if}
    {/if}
  </div>
  {#if paste && !waiting}
    <div class="box" role="group" aria-label="Anmeldung im Browser">
      <ol>
        <li>Anmeldeseite im Browser öffnen und bei Meetling anmelden.</li>
        <li>Zeigt der Browser eine Zeile mit „token“, den ganzen Text kopieren. Sonst die Seite von hier erneut öffnen.</li>
        <li>Text hier einfügen. Er ist geheim wie ein Passwort.</li>
      </ol>
      <button type="button" class="secondary" disabled={busy || !url.trim()} onclick={openBrowser} data-testid="meetling-browser">Anmeldeseite öffnen</button>
      <label>Kopierter Text
        <input type="password" autocomplete="off" maxlength="4096" bind:value={answer} onkeydown={(e) => enter(e, () => { if (!busy && url.trim() && answer.trim()) void usePaste(); })} disabled={busy} data-testid="meetling-antwort" />
      </label>
      <div class="actions">
        <button type="button" disabled={busy || !url.trim() || !answer.trim()} onclick={usePaste} data-testid="meetling-uebernehmen">Übernehmen</button>
        <button type="button" class="secondary" disabled={busy} onclick={() => { paste = false; answer = ""; }}>Abbrechen</button>
      </div>
    </div>
  {/if}
{/if}
{#if error}<p class="error" role="alert">{error}</p>{/if}
{#if info}<p class="hint" role="status">{info}</p>{/if}

<style>
  h2 {
    margin: 0 0 var(--sp-1);
  }
  .hint {
    margin: 0 0 var(--sp-2);
    color: var(--text-2);
    font-size: var(--fs-s);
    overflow-wrap: anywhere;
  }
  .fields,
  .box {
    display: grid;
    gap: var(--sp-2);
    max-width: 520px;
  }
  .box {
    margin-top: var(--sp-2);
    padding: var(--sp-3);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-m);
    font-size: var(--fs-s);
  }
  .box p {
    margin: 0;
  }
  ol {
    margin: 0;
    padding-left: var(--sp-5);
    display: grid;
    gap: var(--sp-1);
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--sp-2);
  }
  .error {
    margin: var(--sp-2) 0 0;
    color: var(--danger);
    font-size: var(--fs-s);
  }
</style>
