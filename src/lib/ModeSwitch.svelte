<script lang="ts">
  // Umschalter Mail / Kalender / Kontakte / Telefon / Chat oben in der
  // Seitenleiste. Tastatur: Pfeiltasten im Umschalter, global Strg/⌘ + 1 bis 5.
  // An Telefon und Chat zeigt ein Punkt den Zustand der Verbindung.
  import { chat, chatState } from "./chatStore.svelte";
  import Icon from "./Icon.svelte";
  import StatusDot from "./StatusDot.svelte";
  import { phone, registrationStatus } from "./telephony.svelte";

  export type Mode = "mail" | "calendar" | "contacts" | "phone" | "chat";

  let { mode, onmode }: { mode: Mode; onmode: (m: Mode) => void } = $props();

  const ALL: { id: Mode; label: string; icon: string }[] = [
    { id: "mail", label: "Mail", icon: "mail" },
    { id: "calendar", label: "Kalender", icon: "calendar" },
    { id: "contacts", label: "Kontakte", icon: "contacts" },
    { id: "phone", label: "Telefon", icon: "phone" },
    { id: "chat", label: "Chat", icon: "chat" },
  ];

  // Ausgeschaltete Bereiche fehlen (Einstellungen → Telefon, Chat). Die Ziffer
  // des Kürzels bleibt dabei gleich.
  const items = $derived(
    ALL.map((x, i) => ({ ...x, key: i + 1 })).filter((x) => (x.id !== "phone" || phone.view.enabled) && (x.id !== "chat" || chat.view.enabled)),
  );
  // Fünf Beschriftungen passen nicht nebeneinander: dann nur die gewählte.
  const compact = $derived(items.length > 4);

  const states = $derived<Partial<Record<Mode, { tone: "ok" | "wait" | "bad" | "neutral"; text: string }>>>({
    ...(phone.view.account ? { phone: registrationStatus(phone.view) } : {}),
    ...(chat.view.account ? { chat: chatState(chat.view) } : {}),
  });

  function key(e: KeyboardEvent) {
    if (e.key !== "ArrowRight" && e.key !== "ArrowLeft") return;
    e.preventDefault();
    const i = items.findIndex((x) => x.id === mode);
    const n = items[(i + (e.key === "ArrowRight" ? 1 : items.length - 1)) % items.length];
    if (!n) return;
    onmode(n.id);
    (e.currentTarget as HTMLElement).querySelector<HTMLElement>(`[data-mode="${n.id}"]`)?.focus();
  }
</script>

<div class="modes" role="tablist" aria-label="Bereich" tabindex="-1" onkeydown={key}>
  {#each items as it (it.id)}
    {@const state = states[it.id]}
    <button
      type="button"
      role="tab"
      aria-selected={mode === it.id}
      tabindex={mode === it.id ? 0 : -1}
      data-mode={it.id}
      aria-label={compact ? it.label : undefined}
      title={`${it.label} (Strg/⌘ + ${it.key})${state ? ` · ${state.text}` : ""}`}
      onclick={() => onmode(it.id)}
    >
      <span class="icon">
        <Icon name={it.icon} size="s" />
        {#if state}<span class="state" data-testid={it.id === "phone" ? "sip-punkt" : "chat-punkt"}><StatusDot tone={state.tone} /></span>{/if}
      </span>
      {#if !compact || mode === it.id}<span>{it.label}</span>{/if}
    </button>
  {/each}
</div>

<style>
  .modes {
    display: flex;
    gap: 2px;
    padding: 2px;
    margin: 0 var(--sp-2) var(--sp-2);
    border-radius: var(--radius-m);
    background: var(--bg-subtle);
    flex: none;
  }
  button {
    all: unset;
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 1px;
    min-height: 36px;
    border-radius: calc(var(--radius-m) - 2px);
    font-size: var(--fs-xs);
    color: var(--text);
    cursor: pointer;
  }
  .icon {
    display: inline-flex;
    position: relative;
  }
  .state {
    position: absolute;
    left: 100%;
    top: -2px;
    display: flex;
    margin-left: 2px;
  }
  button[aria-selected="true"] {
    background: var(--bg-content);
    box-shadow: var(--shadow-s);
    font-weight: 600;
  }
  button:focus-visible {
    outline: 2px solid var(--focus);
  }
</style>
