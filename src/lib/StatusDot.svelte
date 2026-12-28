<script lang="ts">
  // Verbindungszustand: grüner oder roter Punkt mit Text (nie nur Farbe).
  // Ohne `text` nennt die Umgebung den Zustand, etwa als Titel.
  // Grau, solange der Zustand offen ist oder nichts eingerichtet ist.
  let { tone, text = "" }: { tone: "ok" | "bad" | "neutral"; text?: string } = $props();
</script>

<span class="dot {tone}" aria-hidden="true"></span>
{#if text}<span class="text" class:bad={tone === "bad"}>{text}</span>{/if}

<style>
  .text {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .text.bad {
    color: var(--danger);
  }
  .dot {
    flex: none;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--text-2);
  }
  .dot.ok {
    background: var(--ok);
  }
  .dot.bad {
    background: var(--danger);
  }
</style>
