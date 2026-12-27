<script lang="ts">
  // Rückfrage, bevor verschlüsselte Nachrichten in ein anderes Konto gehen:
  // Entschlüsselt wird nur mit den Schlüsseln des Kontos, in dem sie liegen.
  let {
    count,
    target,
    onconfirm,
    oncancel,
  }: {
    /** Zahl der verschlüsselten Nachrichten. */
    count: number;
    /** Name des Zielkontos. */
    target: string;
    onconfirm: () => void;
    oncancel: () => void;
  } = $props();

  let first = $state<HTMLButtonElement | null>(null);
  let last = $state<HTMLButtonElement | null>(null);
  $effect(() => first?.focus());

  function key(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      oncancel();
    } else if (e.key === "Tab") {
      // Zwei Knöpfe: Fokus bleibt im Dialog.
      e.preventDefault();
      (document.activeElement === first ? last : first)?.focus();
    }
  }
</script>

<div class="backdrop" role="presentation">
  <div class="dialog" role="alertdialog" aria-modal="true" aria-labelledby="mv-title" aria-describedby="mv-text" tabindex="-1" onkeydown={key} data-testid="verschieben-rueckfrage">
    <h2 id="mv-title">{count === 1 ? "Verschlüsselte Nachricht verschieben?" : "Verschlüsselte Nachrichten verschieben?"}</h2>
    <p class="hint" id="mv-text">
      {count === 1 ? "Eine Nachricht ist" : `${count} Nachrichten sind`} verschlüsselt. Im Konto „{target}“ ist der Inhalt nur lesbar,
      wenn dort der passende private Schlüssel hinterlegt ist. Zurückverschieben macht ihn wieder lesbar.
    </p>
    <div class="actions">
      <button type="button" bind:this={first} onclick={onconfirm} data-testid="verschieben-bestaetigen">Verschieben</button>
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
    width: min(420px, 92vw);
    padding: var(--sp-5);
    border-radius: var(--radius-l);
    background: var(--bg-content);
    box-shadow: var(--shadow-dialog);
  }
  h2 {
    margin: 0;
    font-size: var(--fs-l);
  }
  .hint {
    margin: 0;
  }
  .actions {
    display: flex;
    gap: var(--sp-2);
  }
</style>
