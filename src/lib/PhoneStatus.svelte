<script lang="ts">
  // Zustand der SIP-Anmeldung wie „Relay verbunden“: unter den Wähltasten
  // und in den Einstellungen. Bei einer Störung steht der Grund darunter.
  import * as api from "./api";
  import StatusDot from "./StatusDot.svelte";
  import { phone, registrationStatus } from "./telephony.svelte";

  let { center = false }: { center?: boolean } = $props();

  const status = $derived(registrationStatus(phone.view));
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

<div class="sip" class:center>
  <div class="sip" class:center role="status" data-testid="sip-status">
    <span class="line"><StatusDot tone={status.tone} text={status.text} /></span>
    {#if status.reason}<span class="reason">{status.reason}</span>{/if}
  </div>
  {#if phone.view.registration.state === "failed"}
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
  .center {
    justify-items: center;
    text-align: center;
  }
  .center button {
    justify-self: center;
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
