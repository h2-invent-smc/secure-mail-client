<script lang="ts">
  // Rückfrage vor einem Makro, das Mails verschickt (nicht rückgängig zu
  // machen) oder verschlüsselte Nachrichten in ein anderes Konto verschiebt.
  import type * as api from "./api";
  import { mailsPerMessage } from "./macros";

  let {
    macro,
    count,
    encrypted = 0,
    target = "",
    onconfirm,
    oncancel,
  }: {
    macro: api.Macro;
    /** Zahl der Nachrichten. */
    count: number;
    /** Davon verschlüsselt und auf dem Weg in ein anderes Konto. */
    encrypted?: number;
    /** Name des Zielkontos. */
    target?: string;
    onconfirm: () => void;
    oncancel: () => void;
  } = $props();

  let first = $state<HTMLButtonElement | null>(null);
  let last = $state<HTMLButtonElement | null>(null);
  $effect(() => first?.focus());

  const mails = $derived(mailsPerMessage(macro) * count);
  const reply = $derived(macro.steps.find((s) => s.kind === "reply"));
  const forward = $derived(macro.steps.find((s) => s.kind === "forward"));

  function key(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      oncancel();
    } else if (e.repeat && (e.key === "Enter" || e.key === " ")) {
      // Noch gehaltene Taste aus dem Menü: nicht ungelesen bestätigen.
      e.preventDefault();
    } else if (e.key === "Tab") {
      // Zwei Knöpfe: Fokus bleibt im Dialog.
      e.preventDefault();
      (document.activeElement === first ? last : first)?.focus();
    }
  }
</script>

<div class="backdrop" role="presentation">
  <div class="dialog" role="alertdialog" aria-modal="true" aria-labelledby="mk-title" aria-describedby="mk-text" tabindex="-1" onkeydown={key} data-testid="makro-rueckfrage">
    <h2 id="mk-title">„{macro.name}“ auf {count === 1 ? "diese Nachricht" : `${count} Nachrichten`} anwenden?</h2>
    <div id="mk-text">
      {#if mails > 0}
        <p>Es {mails === 1 ? "wird 1 E-Mail" : `werden ${mails} E-Mails`} gesendet:</p>
        <ul>
          {#if reply}<li>Antwort an {count === 1 ? "den Absender" : "jeden Absender"}<blockquote>{reply.text}</blockquote></li>{/if}
          {#if forward}<li>Weiterleitung an {forward.to.join(", ")}</li>{/if}
        </ul>
      {/if}
      {#if encrypted > 0}
        <p class="hint">
          {encrypted === 1 ? "Eine Nachricht ist" : `${encrypted} Nachrichten sind`} verschlüsselt. Im Konto „{target}“ ist der
          Inhalt nur lesbar, wenn dort der passende private Schlüssel hinterlegt ist.
        </p>
      {/if}
    </div>
    <div class="actions">
      <button type="button" bind:this={first} onclick={onconfirm} data-testid="makro-bestaetigen">{mails > 0 ? "Senden und anwenden" : "Anwenden"}</button>
      <button type="button" class="secondary" bind:this={last} onclick={oncancel}>Abbrechen</button>
    </div>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    background: var(--bg-overlay);
    z-index: 30;
  }
  .dialog {
    display: grid;
    gap: var(--sp-3);
    width: min(440px, 92vw);
    padding: var(--sp-5);
    border-radius: var(--radius-l);
    background: var(--bg-content);
    box-shadow: var(--shadow-dialog);
  }
  h2 {
    margin: 0;
    font-size: var(--fs-l);
    overflow-wrap: anywhere;
  }
  #mk-text {
    display: grid;
    gap: var(--sp-2);
  }
  p,
  ul {
    margin: 0;
  }
  ul {
    padding-left: var(--sp-5);
    overflow-wrap: anywhere;
  }
  blockquote {
    margin: var(--sp-1) 0;
    padding-left: var(--sp-3);
    border-left: 2px solid var(--line-strong);
    max-height: 120px;
    overflow-y: auto;
    white-space: pre-wrap;
    color: var(--text-2);
  }
  .actions {
    display: flex;
    gap: var(--sp-2);
  }
</style>
