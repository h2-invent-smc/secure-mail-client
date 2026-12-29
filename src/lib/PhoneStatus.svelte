<script lang="ts">
  // Zustand der SIP-Anmeldung: in den Einstellungen, auf dem Sperrbildschirm
  // und in der Seitenleiste des Telefons, bei einer Störung mit Grund. In der
  // Seitenleiste zwei Teile: „line“ (Punkt und Text) steht in der Fußzeile,
  // „reason“ (Grund und Knopf) darüber. Gesperrt nur Anzeige: Ein
  // neuer Versuch von Fremden könnte den Zugang beim Anbieter sperren.
  import * as api from "./api";
  import StatusDot from "./StatusDot.svelte";
  import { phone, registrationStatus } from "./telephony.svelte";

  let { part = "all", locked = false }: { part?: "all" | "line" | "reason"; locked?: boolean } = $props();

  const status = $derived(registrationStatus(phone.view, locked));
  let error = $state("");

  async function retry() {
    error = "";
    try {
      await api.phoneRetry();
    } catch (e) {
      error = api.errorText(e);
    }
  }
</script>

{#if part === "line"}
  <span class="line grow" role="status" title={status.text} data-testid="sip-status"><StatusDot tone={status.tone} text={status.text} /></span>
{:else}
  <div class="sip" class:side={part === "reason"} class:locked>
    <div class="sip" class:locked role="status" data-testid={part === "reason" ? "sip-grund" : "sip-status"}>
      {#if part === "all"}<span class="line"><StatusDot tone={status.tone} text={status.text} /></span>{/if}
      {#if status.reason}<span class="reason">{status.reason}</span>{/if}
    </div>
    {#if !locked && phone.view.registration.state === "failed"}
      <button type="button" class="small secondary" onclick={retry} data-testid="sip-erneut">Erneut versuchen</button>
    {/if}
    {#if error && phone.view.registration.state === "failed"}<p class="error" role="alert">{error}</p>{/if}
  </div>
{/if}

<style>
  .sip {
    display: grid;
    gap: var(--sp-1);
    justify-items: start;
    min-width: 0;
    font-size: var(--fs-s);
    color: var(--text-2);
  }
  .side {
    flex: none;
    gap: var(--sp-2);
    margin: var(--sp-2) var(--sp-3);
  }
  .reason,
  .error {
    max-width: 100%;
    overflow-wrap: anywhere;
  }
  .grow {
    flex: 1;
  }
  .locked {
    justify-items: center;
    text-align: center;
  }
  .line {
    display: inline-flex;
    align-items: center;
    gap: var(--sp-2);
    min-width: 0;
    max-width: 100%;
  }
  p {
    margin: 0;
  }
</style>
