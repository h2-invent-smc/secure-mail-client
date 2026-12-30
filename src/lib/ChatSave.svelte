<script lang="ts">
  // Datei aus dem Chat speichern, wie bei E-Mail erst nach Hinweis.
  import * as api from "./api";
  import Icon from "./Icon.svelte";
  import { showToast } from "./toast.svelte";

  let { room, message, label = false }: { room: string; message: api.ChatMessage; label?: boolean } = $props();

  let asking = $state(false);
  let busy = $state(false);
  let error = $state("");

  async function save() {
    busy = true;
    error = "";
    try {
      const r = await api.chatFileSave(room, message.key);
      asking = false;
      if (r.saved) showToast(`Gespeichert: ${r.path}`);
    } catch (e) {
      error = api.errorText(e);
    } finally {
      busy = false;
    }
  }
</script>

{#if asking}
  <div class="ask" role="alertdialog" aria-label="Datei speichern">
    <p>Diese Datei wurde nicht auf Schadsoftware geprüft. Beim Speichern entsteht eine unverschlüsselte Kopie außerhalb des Tresors.</p>
    {#if error}<p class="error" role="alert">{error}</p>{/if}
    <div class="actions">
      <button type="button" class="small" disabled={busy} onclick={save} data-testid="datei-speichern-ja">{busy ? "Wird geladen …" : "Ungeprüft speichern …"}</button>
      <button type="button" class="small secondary" onclick={() => (asking = false)}>Abbrechen</button>
    </div>
  </div>
{:else}
  <button type="button" class={label ? "secondary" : "iconbtn"} title="Speichern …" aria-label={`${message.file?.name ?? "Datei"} speichern`} onclick={() => (asking = true)} data-testid="datei-speichern">
    <Icon name="download" size={label ? "s" : "m"} />{#if label}&nbsp;Speichern …{/if}
  </button>
{/if}

<style>
  .ask {
    display: grid;
    gap: var(--sp-2);
    max-width: 420px;
    padding: var(--sp-3);
    border: 1px solid var(--line);
    border-radius: var(--radius-m);
    background: var(--bg-content);
    color: var(--text);
    font-size: var(--fs-s);
  }
  p {
    margin: 0;
  }
</style>
