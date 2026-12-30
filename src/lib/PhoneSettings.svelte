<script lang="ts">
  // Einstellungen → Telefon: ein- und ausblenden, SIP-Zugang, Tongeräte und Verhalten im
  // gesperrten Zustand. Vom Relay vorgegeben: Zugang nur lesbar.
  import { onMount } from "svelte";
  import * as api from "./api";
  import DefaultMailSettings from "./DefaultMailSettings.svelte";
  import PhoneKeyCode from "./PhoneKeyCode.svelte";
  import PhoneStatus from "./PhoneStatus.svelte";

  let settings = $state<api.PhoneSettings | null>(null);
  let devices = $state<api.PhoneDeviceList | null>(null);
  let server = $state("");
  let port = $state<number | null>(5061);
  let transport = $state<api.SipTransport>("tls");
  let srtp = $state(false);
  let domain = $state("");
  let username = $state("");
  let authUsername = $state("");
  let displayName = $state("");
  let password = $state("");
  let more = $state(false);
  let busy = $state(false);
  let testing = $state(false);
  let askRemove = $state(false);
  let error = $state("");
  let info = $state("");

  function apply(s: api.PhoneSettings) {
    settings = s;
    const a = s.account;
    server = a?.server ?? "";
    port = a?.port ?? 5061;
    transport = a?.transport ?? "tls";
    srtp = a?.srtp ?? false;
    domain = a?.domain ?? "";
    username = a?.username ?? "";
    authUsername = a?.authUsername ?? "";
    displayName = a?.displayName ?? "";
    more = !!(a?.domain || a?.authUsername || a?.displayName);
  }

  const defaultPort = (t: api.SipTransport) => (t === "tls" ? 5061 : 5060);
  function setTransport(t: api.SipTransport) {
    // Nur einen Standardport mitwechseln, nie einen eigenen.
    if (port === defaultPort(transport)) port = defaultPort(t);
    transport = t;
    if (t !== "tls") srtp = false;
  }

  // Das gespeicherte Passwort gilt nur für diese Angaben (Kern prüft es).
  const keepsPassword = $derived.by(() => {
    const a = settings?.account;
    return (
      !!a &&
      a.server === server.trim().toLowerCase() &&
      a.port === port &&
      (a.transport === "tls") === (transport === "tls") &&
      (a.domain ?? "") === domain.trim().toLowerCase() &&
      a.username === username.trim() &&
      (a.authUsername ?? "") === authUsername.trim()
    );
  });

  const protection = $derived.by(() => {
    const secure = settings?.managed ? settings.account : { transport, srtp };
    if (secure?.transport !== "tls") return "Anmeldung und Gespräche sind auf dem Weg dorthin nicht verschlüsselt.";
    return secure.srtp
      ? "Anmeldung, Rufnummern und Gespräche sind bis zum Anbieter verschlüsselt. Unterstützt er kein SRTP, kommt kein Gespräch zustande."
      : "Anmeldung und Rufnummern sind bis zum Anbieter verschlüsselt, das Gespräch nicht. Manche Anbieter verlangen mit TLS auch SRTP.";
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

  onMount(() => {
    void run(async () => {
      apply(await api.phoneSettingsGet());
      devices = await api.phoneDevices();
    });
  });

  const save = () =>
    run(async () => {
      const pw = password;
      password = "";
      apply(
        await api.phoneAccountSave(
          {
            server,
            port: port ?? 0,
            transport,
            srtp,
            domain: domain.trim() || null,
            username,
            authUsername: authUsername.trim() || null,
            displayName: displayName.trim() || null,
          },
          pw || null,
        ),
      );
      info = "Gespeichert.";
    });

  const remove = () =>
    run(async () => {
      askRemove = false;
      apply(await api.phoneAccountRemove());
      info = "Der SIP-Zugang wurde entfernt.";
    });

  const setEnabled = (on: boolean) =>
    run(async () => {
      settings = await api.phoneEnabledSet(on);
    });
  const setLocal = (locked: boolean, d: api.PhoneDeviceChoice) =>
    run(async () => {
      settings = await api.phoneLocalSet(locked, d);
    });
  const choose = (key: keyof api.PhoneDeviceChoice, id: string) =>
    settings && setLocal(settings.locked, { ...settings.devices, [key]: id || null });

  const reload = () =>
    run(async () => {
      devices = await api.phoneDevices();
    });

  async function test() {
    testing = true;
    await run(api.phoneTestSound);
    testing = false;
  }

  const SELECTS = [
    { key: "microphone", label: "Mikrofon", list: "inputs" },
    { key: "speaker", label: "Lautsprecher oder Kopfhörer", list: "outputs" },
    { key: "ringer", label: "Klingelton über", list: "outputs" },
  ] as const;
</script>

<div class="cards">
  {#if settings}
    <section class="card" aria-labelledby="telefon-an-titel">
      <h2 id="telefon-an-titel">Telefon</h2>
      <label class="check">
        <input
          type="checkbox"
          checked={settings.enabled}
          disabled={busy || settings.enabledManaged}
          onchange={(e) => setEnabled(e.currentTarget.checked)}
          aria-describedby="telefon-an-hinweis"
          data-testid="telefon-an"
        />
        Telefon anzeigen
      </label>
      {#if settings.enabledManaged}<p class="managed" data-testid="telefon-an-verwaltet">Vom Relay vorgegeben und hier nicht änderbar.</p>{/if}
      <p class="hint" id="telefon-an-hinweis">Ausgeschaltet fehlt der Bereich Telefon, und es kommen keine Anrufe an. Zugang und Anrufliste bleiben gespeichert.</p>
    </section>
  {/if}
  {#if settings?.enabled}
  <section class="card" aria-labelledby="telefon-titel">
    <h2 id="telefon-titel">SIP-Zugang</h2>
    {#if settings?.account}<PhoneStatus />{/if}
    {#if settings?.managed && settings.account}
      <p class="managed" data-testid="telefon-verwaltet">Vom Relay vorgegeben und hier nicht änderbar.</p>
      <dl>
        <dt>Server</dt><dd>{settings.account.server}:{settings.account.port}</dd>
        <dt>Verbindung</dt><dd data-testid="telefon-verbindung-fest">{settings.account.transport.toUpperCase()}</dd>
        <dt>Gespräche</dt><dd>{settings.account.srtp ? "verschlüsselt (SRTP)" : "nicht verschlüsselt"}</dd>
        {#if settings.account.domain}<dt>Domain</dt><dd>{settings.account.domain}</dd>{/if}
        <dt>Benutzername</dt><dd>{settings.account.username}</dd>
        {#if settings.account.displayName}<dt>Anzeigename</dt><dd>{settings.account.displayName}</dd>{/if}
      </dl>
    {:else if settings}
      <form onsubmit={(e) => { e.preventDefault(); void save(); }}>
        <div class="pair">
          <label>Server
            <input type="text" autocomplete="off" spellcheck="false" maxlength="253" placeholder="sip.example.org" bind:value={server} required data-testid="telefon-server" />
          </label>
          <label>Port
            <input type="number" min="1" max="65535" bind:value={port} required data-testid="telefon-port" />
          </label>
        </div>
        <label>Verbindung
          <select value={transport} onchange={(e) => setTransport(e.currentTarget.value as api.SipTransport)} data-testid="telefon-verbindung">
            <option value="tls">TLS (verschlüsselt)</option>
            <option value="tcp">TCP</option>
            <option value="udp">UDP</option>
          </select>
        </label>
        <label class="check">
          <input type="checkbox" bind:checked={srtp} disabled={transport !== "tls"} data-testid="telefon-srtp" />
          Gespräche verschlüsseln (SRTP){transport === "tls" ? "" : ", nur mit TLS"}
        </label>
        <label>Benutzername oder Rufnummer
          <input type="text" autocomplete="off" spellcheck="false" maxlength="100" bind:value={username} required data-testid="telefon-benutzer" />
        </label>
        <label>Passwort
          <input type="password" autocomplete="off" maxlength="1024" bind:value={password} required={!keepsPassword} placeholder={keepsPassword ? "Unverändert" : settings.account ? "Für die geänderten Angaben neu eingeben" : ""} data-testid="telefon-passwort" />
        </label>
        <details bind:open={more}>
          <summary>Weitere Angaben</summary>
          <div class="more">
            <label>SIP-Domain, falls anders als der Server
              <input type="text" autocomplete="off" spellcheck="false" maxlength="253" bind:value={domain} data-testid="telefon-domain" />
            </label>
            <label>Benutzername für die Anmeldung, falls anders
              <input type="text" autocomplete="off" spellcheck="false" maxlength="100" bind:value={authUsername} />
            </label>
            <label>Anzeigename bei ausgehenden Anrufen
              <input type="text" autocomplete="off" maxlength="100" bind:value={displayName} />
            </label>
          </div>
        </details>
        <div class="actions">
          <button type="submit" disabled={busy} data-testid="telefon-speichern">Speichern</button>
          {#if settings.account}
            {#if askRemove}
              <button type="button" class="danger" disabled={busy} onclick={remove} data-testid="telefon-entfernen-ja">Zugang wirklich entfernen</button>
              <button type="button" class="secondary" onclick={() => (askRemove = false)}>Abbrechen</button>
            {:else}
              <button type="button" class="secondary" disabled={busy} onclick={() => (askRemove = true)} data-testid="telefon-entfernen">Entfernen …</button>
            {/if}
          {/if}
        </div>
      </form>
    {/if}
    <p class="hint">Das Telefon verbindet sich direkt mit dem Anbieter, nie durch den Relay. {protection}</p>
  </section>

  {#if settings}
    <section class="card" aria-labelledby="telefon-ton-titel">
      <h2 id="telefon-ton-titel">Ton</h2>
      <div class="fields">
        {#each SELECTS as s (s.key)}
          {@const list = devices?.[s.list] ?? []}
          {@const current = settings.devices[s.key] ?? ""}
          <label>{s.label}
            <select value={current} disabled={busy} onchange={(e) => choose(s.key, e.currentTarget.value)} data-testid={`telefon-${s.key}`}>
              <option value="">Standard des Systems</option>
              {#each list as d (d.id)}<option value={d.id}>{d.name}</option>{/each}
              {#if current && devices && !list.some((d) => d.id === current)}<option value={current}>Nicht angeschlossen</option>{/if}
            </select>
          </label>
        {/each}
      </div>
      <div class="actions">
        <button type="button" class="secondary" disabled={busy || testing} onclick={test} data-testid="telefon-klingelton">{testing ? "Klingelt …" : "Klingelton testen"}</button>
        <button type="button" class="secondary" disabled={busy} onclick={reload}>Geräte neu suchen</button>
      </div>
      <p class="hint">Ist ein Gerät nicht angeschlossen, gilt der Standard des Systems. Ohne Kopfhörer hört dein Gegenüber sich unter Umständen selbst.</p>
    </section>

    <section class="card" aria-labelledby="telefon-sperre-titel">
      <h2 id="telefon-sperre-titel">Im gesperrten Zustand</h2>
      <label class="check">
        <input
          type="checkbox"
          checked={settings.locked && settings.lockedAvailable}
          disabled={busy || !settings.lockedAvailable}
          onchange={(e) => setLocal(e.currentTarget.checked, settings!.devices)}
          data-testid="telefon-gesperrt"
        />
        Anrufe melden und annehmen
      </label>
      <p class="hint">
        {settings.lockedAvailable
          ? "Gezeigt wird nur die Nummer, nie der Name. Dafür liegen Server und Benutzername außerhalb des Tresors, das Passwort bleibt im Schlüsselbund."
          : "Dafür fehlt der Schlüsselbund des Systems. Beim Sperren meldet sich das Telefon ab."}
      </p>
    </section>
  {/if}
  <section class="card" aria-labelledby="telefon-schluessel-titel">
    <h2 id="telefon-schluessel-titel">Mein Telefon-Schlüssel</h2>
    <PhoneKeyCode />
    <p class="hint">Lass deinen Kontakt diesen Code scannen und scanne seinen, jeweils in der Kontaktansicht unter „Telefon-Schlüssel“. Der Code enthält kein Geheimnis. Der Schlüssel gilt nur für dieses Gerät und ist nicht in der Sicherungsdatei.</p>
  </section>
  <section class="card" aria-labelledby="standard-tel-titel"><DefaultMailSettings kind="tel" /></section>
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
  form,
  .fields {
    display: grid;
    gap: var(--sp-3);
    width: min(100%, 520px);
  }
  .more {
    display: grid;
    gap: var(--sp-3);
    margin-top: var(--sp-2);
  }
  summary {
    cursor: pointer;
    font-size: var(--fs-s);
    color: var(--link);
  }
  .check {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    font-size: var(--fs-base);
    color: var(--text);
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
