<script lang="ts">
  // Telefon-Schlüssel eines Kontakts: scannen oder einfügen, einmal je Gerät.
  // Danach erkennt die App ihn im verschlüsselten Gespräch von selbst.
  import { onDestroy, tick } from "svelte";
  import * as api from "./api";
  import PhoneKeyCode from "./PhoneKeyCode.svelte";
  import { scan } from "./phoneScan";

  let { contact }: { contact: number } = $props();

  let keys = $state<api.PhoneDeviceKey[]>([]);
  let mode = $state<"" | "scan" | "text" | "own">("");
  let text = $state("");
  let error = $state("");
  let info = $state("");
  let asking = $state("");
  let video = $state<HTMLVideoElement>();
  let running: AbortController | undefined;

  function stop() {
    running?.abort();
    running = undefined;
  }
  onDestroy(stop);

  $effect(() => {
    const id = contact;
    stop();
    keys = [];
    mode = "";
    text = error = info = asking = "";
    api.phoneContactKeys(id).then(
      (k) => id === contact && (keys = k),
      (e) => id === contact && (error = api.errorText(e)),
    );
  });

  function show(m: typeof mode) {
    stop();
    error = info = "";
    mode = mode === m ? "" : m;
    if (mode === "scan") void read();
  }

  async function read() {
    const id = contact;
    const c = (running = new AbortController());
    await tick();
    if (!video) return;
    try {
      const found = await scan(video, c.signal);
      if (found && !c.signal.aborted) await add(id, found);
    } catch (e) {
      if (!c.signal.aborted) error = api.errorText(e);
    } finally {
      if (running === c) {
        running = undefined;
        mode = "";
      }
    }
  }

  async function add(id: number, value: string) {
    error = info = "";
    try {
      const k = await api.phoneContactKeyAdd(id, value);
      if (id !== contact) return;
      keys = k;
      text = mode = "";
      info = "Gespeichert. Der Kontakt muss auch deinen Code scannen.";
    } catch (e) {
      if (id === contact) error = api.errorText(e);
    }
  }

  async function remove(key: string) {
    const id = contact;
    error = info = asking = "";
    try {
      const k = await api.phoneContactKeyRemove(id, key);
      if (id === contact) keys = k;
    } catch (e) {
      if (id === contact) error = api.errorText(e);
    }
  }

  const date = (t: number) => new Date(t * 1000).toLocaleDateString("de-DE", { day: "2-digit", month: "2-digit", year: "numeric" });
</script>

<section class="phonekeys" aria-labelledby="telefon-geraete" data-testid="kontakt-telefon-schluessel">
  <h2 id="telefon-geraete">Telefon-Schlüssel</h2>
  {#if keys.length}
    <ul>
      {#each keys as k (k.key)}
        <li>
          <span>Gerät <code>{k.key.slice(-8)}</code>, gespeichert am {date(k.added)}</span>
          {#if asking === k.key}
            <button type="button" class="small danger" onclick={() => remove(k.key)} data-testid="telefon-schluessel-entfernen-ja">Wirklich entfernen</button>
            <button type="button" class="small secondary" onclick={() => (asking = "")}>Abbrechen</button>
          {:else}
            <button type="button" class="small secondary" onclick={() => (asking = k.key)} data-testid="telefon-schluessel-entfernen">Entfernen …</button>
          {/if}
        </li>
      {/each}
    </ul>
  {:else}
    <p class="hint">Scannt einmal gegenseitig euren QR-Code. Danach erkennt die App den Kontakt im verschlüsselten Gespräch von selbst, ohne Codevergleich.</p>
  {/if}
  <div class="row">
    <button type="button" class="small secondary" aria-pressed={mode === "scan"} onclick={() => show("scan")} data-testid="telefon-schluessel-scannen">QR-Code scannen</button>
    <button type="button" class="small secondary" aria-pressed={mode === "text"} onclick={() => show("text")} data-testid="telefon-schluessel-text">Als Text einfügen</button>
    <button type="button" class="small secondary" aria-pressed={mode === "own"} onclick={() => show("own")} data-testid="telefon-schluessel-zeigen">Meinen Code zeigen</button>
  </div>
  {#if mode === "scan"}
    <!-- svelte-ignore a11y_media_has_caption -->
    <video bind:this={video} muted playsinline aria-label="Bild der Kamera" data-testid="telefon-schluessel-kamera"></video>
    <p class="hint" role="status">Halte den Code vor die Kamera. Das Bild wird nicht gespeichert.</p>
    <button type="button" class="small secondary" onclick={() => show("scan")}>Abbrechen</button>
  {:else if mode === "text"}
    <form onsubmit={(e) => { e.preventDefault(); void add(contact, text); }}>
      <label>Schlüssel des Kontakts
        <input type="text" autocomplete="off" spellcheck="false" maxlength="100" placeholder="smc-telefon:1:…" bind:value={text} required data-testid="telefon-schluessel-eingabe" />
      </label>
      <p class="hint">Nur einfügen, was dich über einen sicheren Weg erreicht hat, etwa eine signierte E-Mail. Sonst könnte es der Schlüssel eines Fremden sein.</p>
      <button type="submit" class="small" data-testid="telefon-schluessel-speichern">Speichern</button>
    </form>
  {:else if mode === "own"}
    <PhoneKeyCode />
  {/if}
  {#if info}<p class="hint" role="status">{info}</p>{/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}
</section>

<style>
  .phonekeys,
  form {
    display: grid;
    gap: var(--sp-2);
    justify-items: start;
  }
  .phonekeys {
    margin-top: var(--sp-3);
  }
  h2 {
    margin: 0;
    font-size: var(--fs-s);
    font-weight: 600;
    color: var(--text-2);
  }
  p {
    margin: 0;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: var(--sp-2);
  }
  li,
  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--sp-2);
  }
  form {
    width: min(100%, 520px);
  }
  label {
    width: 100%;
  }
  video {
    width: min(100%, 360px);
    aspect-ratio: 4 / 3;
    object-fit: cover;
    border-radius: var(--radius-m);
    background: var(--bg-subtle);
  }
</style>
