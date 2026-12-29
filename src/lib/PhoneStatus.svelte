<script lang="ts">
  // Zustand der SIP-Anmeldung: in den Einstellungen, auf dem Sperrbildschirm
  // und in der Seitenleiste des Telefons, bei einer Störung mit Grund. In der
  // Seitenleiste zwei Teile: „line“ (Punkt, Text, Kreispfeil) steht in der
  // Fußzeile, „reason“ (Grund) darüber. Gesperrt nur Anzeige: Ein neuer
  // Versuch von Fremden könnte den Zugang beim Anbieter sperren.
  import Icon from "./Icon.svelte";
  import StatusDot from "./StatusDot.svelte";
  import { phone, registrationStatus } from "./telephony.svelte";

  let { part = "all", locked = false }: { part?: "all" | "line" | "reason"; locked?: boolean } = $props();

  const status = $derived(registrationStatus(phone.view, locked));
  const failed = $derived(phone.view.registration.state === "failed");
</script>

{#snippet again()}
  {#if failed && !locked}
    <button type="button" class="iconbtn" onclick={() => phone.retry()} title="Erneut versuchen" aria-label="Erneut versuchen" data-testid="sip-erneut">
      <Icon name="retry" />
    </button>
  {/if}
{/snippet}

{#if part === "line"}
  <div class="line grow">
    <span class="line" role="status" title={status.text} data-testid="sip-status"><StatusDot tone={status.tone} text={status.text} /></span>
    {@render again()}
  </div>
{:else}
  <div class="sip" class:side={part === "reason"} class:locked>
    {#if part === "all"}
      <div class="line">
        <span class="line" role="status" data-testid="sip-status"><StatusDot tone={status.tone} text={status.text} /></span>
        {@render again()}
      </div>
    {/if}
    <span class="reason" role="status" data-testid="sip-grund">{status.reason ?? ""}</span>
    {#if failed && !locked && phone.retryError}<p class="error" role="alert">{phone.retryError}</p>{/if}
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
