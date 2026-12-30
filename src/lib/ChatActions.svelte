<script lang="ts">
  // Knöpfe neben einer Nachricht: reagieren, antworten, bearbeiten, löschen …
  import type * as api from "./api";
  import { messageMarkdown } from "./chatMarkdown";
  import { copyText } from "./clipboard";
  import { focusNow } from "./focus";
  import Icon from "./Icon.svelte";

  let {
    message,
    redact = false,
    pin = false,
    onreact,
    onmore,
    onreply,
    onthread = null,
    onedit,
    ondelete,
    onpin,
    onforward,
    onevent,
    onreport,
  }: {
    message: api.ChatMessage;
    /** Ich darf fremde Nachrichten löschen. */
    redact?: boolean;
    /** Ich darf Nachrichten anheften. */
    pin?: boolean;
    onreact: (key: string) => void;
    /** Alle Emojis zur Auswahl. */
    onmore: () => void;
    onreply: () => void;
    /** `null`: Der Thread ist schon offen. */
    onthread?: (() => void) | null;
    onedit: () => void;
    ondelete: () => void;
    onpin: () => void;
    onforward: () => void;
    /** Termin mit dem Text der Nachricht. */
    onevent: () => void;
    onreport: () => void;
  } = $props();

  const QUICK = ["👍", "❤️", "😂", "🎉", "😮", "👀"];
  let open = $state<"react" | "delete" | null>(null);
  let box = $state<HTMLElement | null>(null);
  /** Erst beim Server angekommene Nachrichten haben eine Kennung. */
  const there = $derived(message.event !== null);
  const run = (f: () => void) => {
    open = null;
    f();
  };
</script>

<svelte:window onpointerdown={(e) => open && !box?.contains(e.target as Node) && (open = null)} />

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="acts" class:open bind:this={box} onkeydown={(e) => open && e.key === "Escape" && (e.stopPropagation(), (open = null))}>
  {#if open === "react"}
    <div class="quick" role="group" aria-label="Reagieren">
      {#each QUICK as e, n (e)}
        {#if n === 0}<button type="button" class="emoji" aria-label={`Mit ${e} reagieren`} use:focusNow onclick={() => run(() => onreact(e))}>{e}</button>
        {:else}<button type="button" class="emoji" aria-label={`Mit ${e} reagieren`} onclick={() => run(() => onreact(e))}>{e}</button>{/if}
      {/each}
      <button type="button" class="iconbtn" title="Weitere Emojis" aria-label="Weitere Emojis" onclick={() => run(onmore)} data-testid="reaktion-mehr"><Icon name="plus" size="s" /></button>
    </div>
  {:else if open === "delete"}
    <div class="ask" role="alertdialog" aria-label="Nachricht löschen">
      <span>Für alle löschen?</span>
      <button type="button" class="small danger" use:focusNow onclick={() => run(ondelete)} data-testid="nachricht-loeschen-ja">Löschen</button>
      <button type="button" class="small secondary" onclick={() => (open = null)}>Abbrechen</button>
    </div>
  {/if}
  <div class="btns" inert={open !== null}>
    {#if there}
      <button type="button" class="iconbtn" title="Reagieren" aria-label="Reagieren" onclick={() => (open = "react")} data-testid="nachricht-reagieren"><Icon name="smile" size="s" /></button>
      <button type="button" class="iconbtn" title="Antworten" aria-label="Antworten" onclick={onreply} data-testid="nachricht-antworten"><Icon name="reply" size="s" /></button>
      {#if onthread}<button type="button" class="iconbtn" title="Im Thread antworten" aria-label="Im Thread antworten" onclick={onthread} data-testid="nachricht-thread"><Icon name="thread" size="s" /></button>{/if}
    {/if}
    {#if message.editable && there}<button type="button" class="iconbtn" title="Bearbeiten" aria-label="Bearbeiten" onclick={onedit} data-testid="nachricht-bearbeiten"><Icon name="edit" size="s" /></button>{/if}
    {#if !message.file || message.text}<button type="button" class="iconbtn" title="Nachricht kopieren" aria-label="Nachricht kopieren" onclick={() => copyText(messageMarkdown(message), "Nachricht")} data-testid="nachricht-kopieren"><Icon name="copy" size="s" /></button>{/if}
    <button type="button" class="iconbtn" title="Weiterleiten" aria-label="Weiterleiten" onclick={onforward} data-testid="nachricht-weiter"><Icon name="forward" size="s" /></button>
    {#if message.text}<button type="button" class="iconbtn" title="Termin anlegen" aria-label="Termin anlegen" onclick={onevent} data-testid="nachricht-termin"><Icon name="calendarPlus" size="s" /></button>{/if}
    {#if pin && there}<button type="button" class="iconbtn" title="Anheften" aria-label="Anheften" onclick={onpin} data-testid="nachricht-anheften"><Icon name="tack" size="s" /></button>{/if}
    {#if (message.own || redact) && there}<button type="button" class="iconbtn" title="Löschen" aria-label="Löschen" onclick={() => (open = "delete")} data-testid="nachricht-loeschen"><Icon name="trash" size="s" /></button>{/if}
    {#if !message.own}<button type="button" class="iconbtn" title="Melden" aria-label="Melden" onclick={onreport} data-testid="nachricht-melden"><Icon name="flag" size="s" /></button>{/if}
  </div>
</div>

<style>
  .acts {
    position: relative;
    align-self: flex-start;
    display: flex;
    opacity: 0;
  }
  :global(.msg.own) > .acts {
    order: -1;
  }
  :global(.msg:hover) > .acts,
  .acts.open,
  .acts:focus-within {
    opacity: 1;
  }
  .btns {
    display: flex;
  }
  /* Über dem Verlauf: Öffnen und Schließen verschiebt keine Nachricht. */
  .btns[inert] {
    visibility: hidden;
  }
  .quick,
  .ask {
    position: absolute;
    top: 0;
    left: 0;
    z-index: 2;
    width: max-content;
    display: flex;
    align-items: center;
    gap: var(--sp-1);
    padding: 2px var(--sp-2);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-pill);
    background: var(--bg-content);
    font-size: var(--fs-s);
  }
  .quick {
    right: 0;
    left: auto;
  }
  :global(.msg.own) .ask,
  :global(.msg.own) .quick {
    right: 0;
    left: auto;
  }
  .emoji {
    min-width: 0;
    min-height: 0;
    padding: var(--sp-1);
    border: none;
    border-radius: var(--radius-s);
    background: none;
    font-size: var(--fs-title);
    line-height: 1;
  }
  .emoji:hover {
    background: var(--bg-hover);
  }
</style>
