<script lang="ts">
  // Zustand der SIP-Anmeldung wie „Relay verbunden“: in der
  // Fußzeile des Telefons (einzeilig), in den Einstellungen und auf dem
  // Sperrbildschirm, bei einer Störung mit Grund. Gesperrt nur Anzeige: Ein
  // neuer Versuch von Fremden könnte den Zugang beim Anbieter sperren.
  import * as api from "./api";
  import StatusDot from "./StatusDot.svelte";
  import { phone, registrationStatus } from "./telephony.svelte";

  let { footer = false, locked = false }: { footer?: boolean; locked?: boolean } = $props();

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

<div class="sip" class:footer class:locked>
  <div class="sip" class:footer class:locked role="status" data-testid="sip-status">
    <span class="line"><StatusDot tone={status.tone} text={status.text} /></span>
    {#if status.reason}<span class="reason" title={status.reason}>{status.reason}</span>{/if}
  </div>
  {#if !locked && phone.view.registration.state === "failed"}
    <button type="button" class="small secondary" onclick={retry} data-testid="sip-erneut">Erneut versuchen</button>
  {/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}
</div>

<style>
  .sip {
    display: grid;
    gap: var(--sp-1);
    justify-items: start;
    min-width: 0;
    font-size: var(--fs-s);
    color: var(--text-2);
  }
  .footer {
    display: flex;
    align-items: center;
    gap: var(--sp-3);
  }
  .footer .line {
    flex: none;
  }
  .footer .reason {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .footer button {
    flex: none;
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
