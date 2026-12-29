<script lang="ts">
  // Zustand der Verbindung zum Matrix-Server, aufgebaut wie `PhoneStatus`:
  // „line“ (Punkt, Text, Kreispfeil) für die Fußzeile, „reason“ (Grund)
  // darüber. Gesperrt ohne Kreispfeil.
  import { chat, chatState } from "./chatStore.svelte";
  import Icon from "./Icon.svelte";
  import StatusDot from "./StatusDot.svelte";

  let { part = "all", locked = false }: { part?: "all" | "line" | "reason"; locked?: boolean } = $props();

  const status = $derived(chatState(chat.view));
</script>

{#snippet line()}
  <span class="line" role="status" title={status.text} data-testid="chat-status"><StatusDot tone={status.tone} text={status.text} /></span>
  {#if status.retry && !locked}
    <button type="button" class="iconbtn" onclick={() => chat.retry()} title="Erneut versuchen" aria-label="Erneut versuchen" data-testid="chat-erneut">
      <Icon name="retry" />
    </button>
  {/if}
{/snippet}

{#if part === "line"}
  <div class="line grow">{@render line()}</div>
{:else}
  <div class="chat" class:side={part === "reason"} class:locked>
    {#if part === "all"}<div class="line">{@render line()}</div>{/if}
    <span class="reason" role="status" data-testid="chat-grund">{status.reason ?? ""}</span>
    {#if !locked && chat.retryError}<p class="error" role="alert">{chat.retryError}</p>{/if}
  </div>
{/if}

<style>
  .chat {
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
