<script lang="ts">
  // Einstellungen → Chat: ein- und ausschalten, Matrix-Konto an- und abmelden,
  // Verhalten im gesperrten Zustand. Vorgaben des Relays sind nicht änderbar.
  import { onDestroy, onMount } from "svelte";
  import * as api from "./api";
  import { ChatSearchState, LIMITS, RANGES } from "./searchStore.svelte";
  import { chat } from "./chatStore.svelte";
  import ChatStatus from "./ChatStatus.svelte";
  import ChatTrust from "./ChatTrust.svelte";

  let settings = $state<api.ChatSettings | null>(null);
  let input = $state("");
  let server = $state<api.ChatServer | null>(null);
  let user = $state("");
  let password = $state("");
  let busy = $state(false);
  /** Eine Anmeldung läuft und lässt sich abbrechen. */
  let signingIn = $state(false);
  /** Anmeldung im Browser, obwohl der Server auch Passwörter annimmt. */
  let inBrowser = $state(false);
  let searching = $state(false);
  let askLogout = $state(false);
  let error = $state("");
  let info = $state("");
  /** `null`: noch nicht geladen, z. B. ohne Verbindung. */
  let blocked = $state<string[] | null>(null);
  let words = $state<string[] | null>(null);
  let word = $state("");

  const search = new ChatSearchState();
  onMount(() => search.follow());
  const size = (b: number) => (b < 1e8 ? `${Math.ceil(b / 1e6)} MB` : `${(b / 1e9).toLocaleString("de-DE", { maximumFractionDigits: 1 })} GB`);

  const account = $derived(settings?.account ?? null);
  const expired = $derived(chat.view.connection.state === "failed" && chat.view.connection.reason === "signedOut");
  const showLogin = $derived(!account || expired);

  function apply(s: api.ChatSettings) {
    settings = s;
    if (s.account) input = s.account.homeserver;
    else if (s.homeserver) input = s.homeserver;
  }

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

  onMount(() => void run(async () => apply(await api.chatSettingsGet())));
  onDestroy(() => {
    if (signingIn) void api.chatLoginCancel();
  });

  $effect(() => {
    if (chat.view.connection.state !== "online" || !account) return;
    void api
      .chatBlocked()
      .then((l) => (blocked = l))
      .catch(() => {});
    void api
      .chatKeywords()
      .then((l) => (words = l))
      .catch(() => {});
  });
  const unblock = (id: string) =>
    run(async () => {
      await api.chatBlock(id, false);
      blocked = (blocked ?? []).filter((b) => b !== id);
    });

  const setWord = (w: string, on: boolean) =>
    run(async () => {
      await api.chatKeywordSet(w, on);
      if (on) word = "";
      words = await api.chatKeywords();
    });

  const setEnabled = (on: boolean) => run(async () => apply(await api.chatEnabledSet(on)));
  const setLocked = (on: boolean) => run(async () => apply(await api.chatLockedSet(on)));

  const setRelay = (on: boolean) => run(async () => apply(await api.chatRelaySet(on)));

  async function login(s: api.ChatServer, pw: string | null) {
    signingIn = true;
    try {
      apply(await api.chatLogin(s.homeserver, (pw === null ? s.user : user) || null, pw));
      server = null;
      user = "";
      info = "Angemeldet.";
    } finally {
      signingIn = false;
    }
  }

  // Schritt 1: Server finden. Bietet er nur die Anmeldung im Browser an, geht
  // es dort gleich weiter.
  const find = () =>
    run(async () => {
      searching = true;
      const s = await api.chatFind(input).finally(() => (searching = false));
      server = s;
      user = s.user ?? account?.userId ?? "";
      if (!s.password) await login(s, null);
    });

  const viaBrowser = () =>
    run(async () => {
      password = "";
      inBrowser = true;
      if (server) await login(server, null).finally(() => (inBrowser = false));
    });

  const signIn = () =>
    run(async () => {
      const pw = password;
      password = "";
      if (server) await login(server, pw);
    });

  const back = () => {
    server = null;
    password = "";
    error = "";
  };

  const logout = () =>
    run(async () => {
      askLogout = false;
      const r = await api.chatLogout();
      apply(r.settings);
      input = r.settings.homeserver ?? "";
      info = r.confirmed
        ? "Abgemeldet. Die Chat-Daten auf diesem Gerät sind gelöscht."
        : "Die Chat-Daten auf diesem Gerät sind gelöscht. Der Server hat die Abmeldung nicht bestätigt: Bitte entferne dieses Gerät dort in deinem Konto.";
    });
</script>

<div class="cards">
  {#if settings}
    <section class="card" aria-labelledby="chat-an-titel">
      <h2 id="chat-an-titel">Chat</h2>
      <label class="check">
        <input
          type="checkbox"
          checked={settings.enabled}
          disabled={(busy && !signingIn) || settings.enabledManaged}
          onchange={(e) => setEnabled(e.currentTarget.checked)}
          aria-describedby="chat-an-hinweis"
          data-testid="chat-an"
        />
        Chat anzeigen
      </label>
      {#if settings.enabledManaged}<p class="managed" data-testid="chat-an-verwaltet">Vom Relay vorgegeben und hier nicht änderbar.</p>{/if}
      <p class="hint" id="chat-an-hinweis">Chat über Matrix. Ausgeschaltet fehlt der Bereich Chat, und die App verbindet sich nicht mit dem Server. Konto und Nachrichten bleiben gespeichert.</p>
    </section>
  {/if}

  {#if settings?.enabled}
    <section class="card" aria-labelledby="chat-konto-titel">
      <h2 id="chat-konto-titel">Matrix-Konto</h2>
      {#if account}
        <ChatStatus />
        <dl>
          <dt>Konto</dt><dd data-testid="chat-konto">{account.userId}</dd>
          <dt>Server</dt><dd>{account.homeserver}</dd>
          <dt>Gerät</dt><dd>{account.deviceId}</dd>
        </dl>
      {/if}
      {#if showLogin}
        {#if signingIn && server && (inBrowser || !server.password)}
          <p class="hint" role="status" data-testid="chat-im-browser">Bitte melde dich im Browser an. Danach geht es hier weiter.</p>
          <div class="actions"><button type="button" class="secondary" onclick={() => api.chatLoginCancel()} data-testid="chat-abbrechen">Abbrechen</button></div>
        {:else if server?.password}
          <form onsubmit={(e) => { e.preventDefault(); void signIn(); }}>
            <p class="hint">Anmeldung bei <b>{server.homeserver}</b></p>
            {#if server.browser}
              <div class="actions"><button type="button" disabled={busy} onclick={viaBrowser} data-testid="chat-browser">Im Browser anmelden</button></div>
              <p class="hint">Oder mit Benutzername und Passwort des Matrix-Kontos:</p>
            {/if}
            <label>Benutzername oder Matrix-Adresse
              <input type="text" autocomplete="off" spellcheck="false" autocapitalize="off" maxlength="255" bind:value={user} required data-testid="chat-benutzer" />
            </label>
            <label>Passwort
              <input type="password" autocomplete="off" maxlength="1024" bind:value={password} required data-testid="chat-passwort" />
            </label>
            <div class="actions">
              <button type="submit" disabled={busy} data-testid="chat-anmelden">{signingIn ? "Wird angemeldet …" : "Anmelden"}</button>
              <button type="button" class="secondary" disabled={busy} onclick={back}>Zurück</button>
            </div>
          </form>
        {:else}
          <form onsubmit={(e) => { e.preventDefault(); void find(); }}>
            {#if settings.homeserver}
              <p class="managed" data-testid="chat-server-fest">Server vom Relay vorgegeben: {settings.homeserver}</p>
            {:else if !account}
              <label>Matrix-Adresse oder Server
                <input type="text" autocomplete="off" spellcheck="false" autocapitalize="off" maxlength="500" placeholder="@name:example.org" bind:value={input} required data-testid="chat-adresse" />
              </label>
            {/if}
            <div class="actions">
              <button type="submit" disabled={busy} data-testid="chat-weiter">{searching ? "Server wird gesucht …" : account ? "Neu anmelden" : "Weiter"}</button>
            </div>
          </form>
        {/if}
      {/if}
      {#if account}
        <div class="actions">
          {#if askLogout}
            <button type="button" class="danger" disabled={busy} onclick={logout} data-testid="chat-abmelden-ja">Abmelden und Chat-Daten löschen</button>
            <button type="button" class="secondary" onclick={() => (askLogout = false)}>Abbrechen</button>
          {:else}
            <button type="button" class="secondary" disabled={busy} onclick={() => (askLogout = true)} data-testid="chat-abmelden">Abmelden …</button>
          {/if}
        </div>
      {/if}
      <p class="hint">Je nach Server geschieht die Anmeldung im Browser oder mit Passwort; das Passwort wird nicht gespeichert.</p>
    </section>

    {#if account && !expired}<ChatTrust />{/if}

    <section class="card" aria-labelledby="chat-weg-titel">
      <h2 id="chat-weg-titel">Verbindung</h2>
      <label class="check">
        <input
          type="checkbox"
          checked={settings.relay}
          disabled={busy || (!settings.relayAvailable && !settings.relay)}
          onchange={(e) => setRelay(e.currentTarget.checked)}
          aria-describedby="chat-weg-hinweis"
          data-testid="chat-relay"
        />
        Über den Relay verbinden
      </label>
      <p class="hint" id="chat-weg-hinweis">
        {#if settings.relay}
          Der Chat verbindet sich nur über den Relay. Ist er aus oder nicht erreichbar, gibt es keine Verbindung, auch keine direkte. Der Relay muss den Matrix-Server erlauben. Eine Anmeldung im Browser läuft nicht über den Relay.
        {:else if settings.relayAvailable}
          Der Chat verbindet sich direkt mit dem Matrix-Server. Dieser sieht dabei die IP-Adresse deines Geräts.
        {:else}
          Der Chat verbindet sich direkt mit dem Matrix-Server. Für den Weg über den Relay muss unter Einstellungen → Relay einer eingeschaltet sein.
        {/if}
      </p>
    </section>

    <section class="card" aria-labelledby="chat-sperre-titel">
      <h2 id="chat-sperre-titel">Im gesperrten Zustand</h2>
      <label class="check">
        <input
          type="checkbox"
          checked={settings.locked && settings.lockedAvailable}
          disabled={busy || !settings.lockedAvailable}
          onchange={(e) => setLocked(e.currentTarget.checked)}
          data-testid="chat-gesperrt"
        />
        Verbunden bleiben
      </label>
      <p class="hint">
        {settings.lockedAvailable
          ? "Gesperrt zeigt die App nur, ob sie verbunden ist und ob es neue Nachrichten gibt. Dafür liegen Server und Matrix-Adresse außerhalb des Tresors, der Zugang bleibt im Schlüsselbund."
          : "Dafür fehlt der Schlüsselbund des Systems. Nach jedem Sperren ist eine neue Anmeldung nötig."}
      </p>
    </section>
  {/if}
  {#if settings?.enabled && account && search.view}
    {@const s = search.view.settings}
    <section class="card" aria-labelledby="chat-suche-titel">
      <h2 id="chat-suche-titel">Suche und Speicher</h2>
      <label class="line">
        Nachrichten durchsuchen
        <select value={s.range} onchange={(e) => search.set({ range: e.currentTarget.value as api.ChatSearchRange })} data-testid="chat-zeitraum">
          {#each RANGES as [v, label] (v)}<option value={v}>{label}</option>{/each}
        </select>
      </label>
      <p class="hint">Dafür lädt die App den Verlauf aller Räume im Hintergrund. Gesucht wird nur auf diesem Gerät; der Server erfährt den Suchbegriff nicht.</p>
      <p class="hint" role="status" data-testid="chat-suche-stand">{search.reach}</p>
      {#if !search.view.progress.complete && !search.view.progress.full}
        <div class="actions"><button type="button" class="secondary" onclick={() => search.set({ paused: !s.paused })} data-testid="chat-laden-pause">{s.paused ? "Laden fortsetzen" : "Laden anhalten"}</button></div>
      {/if}
      <label class="line">
        Höchstens offline speichern
        <select value={s.limit} onchange={(e) => search.set({ limit: e.currentTarget.value as api.ChatStorageLimit })} data-testid="chat-speicher">
          {#each LIMITS as [v, label] (v)}<option value={v}>{label}</option>{/each}
        </select>
      </label>
      <p class="hint">Belegt: {size(search.view.progress.used)}. Ist die Grenze überschritten, entfernt die App beim Entsperren zuerst Bilder, dann die ältesten Nachrichten von diesem Gerät. Auf dem Server bleiben sie und laden beim Hochscrollen nach.</p>
      {#if search.view.progress.over}<p class="error" role="status" data-testid="chat-speicher-ueber">Der Chat belegt mehr als die Grenze. Beim nächsten Entsperren räumt die App erneut auf. Schlüssel, Raumdaten und das Neueste je Raum bleiben immer; reicht das nicht, hilft nur eine höhere Grenze.</p>
      {:else if search.view.progress.tight}<p class="error" role="status" data-testid="chat-speicher-knapp">Beim Entsperren konnte die App nicht genug Platz freigeben. Schlüssel, Raumdaten und das Neueste je Raum bleiben immer. Bis auf Weiteres lädt sie keinen Verlauf für die Suche nach; eine höhere Grenze hilft.</p>{/if}
      {#if search.error}<p class="error" role="alert">{search.error}</p>{/if}
    </section>
  {/if}

  {#if settings?.enabled && account && words}
    <section class="card" aria-labelledby="chat-stichwort-titel">
      <h2 id="chat-stichwort-titel">Stichwörter</h2>
      <p class="hint">Nachrichten mit einem dieser Wörter melden sich wie eine Erwähnung. Die Wörter liegen unverschlüsselt in deinem Matrix-Konto und gelten auf allen deinen Geräten.</p>
      {#if words.length}
        <ul>
          {#each words as w (w)}
            <li><span>{w}</span><button type="button" class="secondary" disabled={busy} onclick={() => setWord(w, false)} aria-label={`Stichwort ${w} entfernen`}>Entfernen</button></li>
          {/each}
        </ul>
      {/if}
      <form class="line" onsubmit={(e) => (e.preventDefault(), void setWord(word.trim(), true))}>
        <input bind:value={word} maxlength="100" aria-label="Neues Stichwort" data-testid="chat-stichwort" />
        <button type="submit" class="secondary" disabled={busy || !word.trim()}>Hinzufügen</button>
      </form>
    </section>
  {/if}

  {#if settings?.enabled && account && blocked?.length}
    <section class="card" aria-labelledby="chat-blockiert-titel">
      <h2 id="chat-blockiert-titel">Blockierte Personen</h2>
      <ul>
        {#each blocked as id (id)}
          <li><span>{id}</span><button type="button" class="secondary" disabled={busy} onclick={() => unblock(id)} aria-label={`Blockierung von ${id} aufheben`} data-testid="chat-freigeben">Aufheben</button></li>
        {/each}
      </ul>
    </section>
  {/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  {#if info}<p class="hint" role="status">{info}</p>{/if}
</div>

<style>
  .cards {
    display: grid;
    gap: var(--sp-4);
    padding: var(--sp-5) var(--sp-6) var(--sp-6);
  }
  .card {
    display: grid;
    gap: var(--sp-2);
    justify-items: start;
    padding: var(--sp-4);
    border: 1px solid var(--line);
    border-radius: var(--radius-l);
  }
  h2,
  p,
  dl {
    margin: 0;
  }
  form {
    display: grid;
    gap: var(--sp-3);
    width: min(100%, 520px);
  }
  .line {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--sp-2);
    font-size: var(--fs-base);
    color: var(--text);
  }
  .check {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    font-size: var(--fs-base);
    color: var(--text);
  }
  ul {
    display: grid;
    gap: var(--sp-1);
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--sp-3);
    overflow-wrap: anywhere;
  }
  .managed {
    padding: var(--sp-2) var(--sp-3);
    border-radius: var(--radius-m);
    background: var(--bg-subtle);
    font-size: var(--fs-s);
  }
  dl {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: var(--sp-1) var(--sp-4);
  }
  dt {
    color: var(--text-2);
  }
  dd {
    margin: 0;
    overflow-wrap: anywhere;
  }
</style>
