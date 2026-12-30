<script lang="ts">
  // Eigener Telefon-Schlüssel als QR-Code. Er enthält nur den öffentlichen
  // Teil und darf jedem gezeigt werden.
  import { onMount } from "svelte";
  import * as api from "./api";

  let code = $state<api.PhoneKeyCode | null>(null);
  let error = $state("");
  let copied = $state(false);

  const path = $derived.by(() => {
    if (!code) return "";
    const w = code.width;
    let d = "";
    for (let i = 0; i < code.cells.length; i++) if (code.cells[i] === "1") d += `M${(i % w) + 4} ${Math.floor(i / w) + 4}h1v1h-1z`;
    return d;
  });

  onMount(async () => {
    try {
      code = await api.phoneKeyOwn();
    } catch (e) {
      error = api.errorText(e);
    }
  });

  async function copy() {
    if (!code) return;
    error = "";
    try {
      await navigator.clipboard.writeText(code.text);
      copied = true;
      setTimeout(() => (copied = false), 2000);
    } catch {
      error = "Kopieren ist nicht möglich.";
    }
  }
</script>

{#if code}
  <div class="own" data-testid="telefon-schluessel-eigen">
    <!-- Immer dunkel auf hell: Umgekehrt lesen ihn viele Geräte nicht. -->
    <svg viewBox={`0 0 ${code.width + 8} ${code.width + 8}`} role="img" aria-label="QR-Code mit deinem Telefon-Schlüssel" shape-rendering="crispEdges">
      <rect width="100%" height="100%" fill="#fff" />
      <path d={path} fill="#000" />
    </svg>
    <button type="button" class="small secondary" onclick={copy} data-testid="telefon-schluessel-kopieren">{copied ? "Kopiert" : "Als Text kopieren"}</button>
  </div>
{/if}
{#if error}<p class="error" role="alert">{error}</p>{/if}

<style>
  .own {
    display: grid;
    gap: var(--sp-2);
    justify-items: start;
  }
  svg {
    width: 220px;
    max-width: 100%;
    border: 1px solid var(--line);
    border-radius: var(--radius-m);
  }
</style>
