<script lang="ts">
  // Bereiche Mail / Kalender / Kontakte / Telefon / Chat: als Leiste ganz links
  // (`rail`, Standard) oder untereinander oben in der Seitenleiste (Einstellungen
  // → Darstellung). Tastatur: Pfeiltasten, global Strg/⌘ + 1 bis 5. Ein Punkt
  // zeigt den Zustand der Verbindung (Mail: Relay), eine Zahl Neues.
  import { chat, chatState } from "./chatStore.svelte";
  import Icon from "./Icon.svelte";
  import { countText, navigation, RELAY_LABEL, RELAY_TONE } from "./navigation.svelte";
  import StatusDot from "./StatusDot.svelte";
  import { phone, registrationStatus } from "./telephony.svelte";

  export type Mode = "mail" | "calendar" | "contacts" | "phone" | "chat";

  let { mode, onmode, rail = false }: { mode: Mode; onmode: (m: Mode) => void; rail?: boolean } = $props();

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

  type State = { tone: "ok" | "wait" | "bad" | "neutral"; text: string };
  const states = $derived<Partial<Record<Mode, State>>>({
    ...(navigation.relay !== "off" ? { mail: { tone: RELAY_TONE[navigation.relay], text: RELAY_LABEL[navigation.relay] } } : {}),
    ...(phone.view.account ? { phone: registrationStatus(phone.view) } : {}),
    ...(chat.view.account ? { chat: chatState(chat.view) } : {}),
  });
  const DOT: Partial<Record<Mode, string>> = { mail: "relay-punkt", phone: "sip-punkt", chat: "chat-punkt" };

  const news = $derived<Partial<Record<Mode, { count: number; text: string }>>>({
    mail: { count: navigation.mail, text: "ungelesen" },
    phone: { count: navigation.missed, text: "verpasst" },
    chat: { count: navigation.chat, text: "ungelesen" },
  });

  function key(e: KeyboardEvent) {
    const step = e.key === "ArrowDown" || e.key === "ArrowRight" ? 1 : e.key === "ArrowUp" || e.key === "ArrowLeft" ? -1 : 0;
    if (!step) return;
    e.preventDefault();
    const i = items.findIndex((x) => x.id === mode);
    const n = items[(i + step + items.length) % items.length];
    if (!n) return;
    onmode(n.id);
    (e.currentTarget as HTMLElement).querySelector<HTMLElement>(`[data-mode="${n.id}"]`)?.focus();
  }
</script>

{#snippet dot(id: Mode, state: State)}
  <span class="state" data-testid={DOT[id]}><StatusDot tone={state.tone} /></span>
{/snippet}
{#snippet badge(id: Mode, n: { count: number; text: string })}
  <span class="badge" data-testid={`neu-${id}`}>{countText(n.count)}<span class="sr-only">{` ${n.text}`}</span></span>
{/snippet}

<div class="modes" class:rail role="tablist" aria-label="Bereich" aria-orientation="vertical" tabindex="-1" onkeydown={key} data-tauri-drag-region={rail ? "" : undefined}>
  {#each items as it (it.id)}
    {@const state = states[it.id]}
    {@const n = news[it.id]}
    <button
      type="button"
      role="tab"
      aria-selected={mode === it.id}
      tabindex={mode === it.id ? 0 : -1}
      data-mode={it.id}
      title={`${it.label} (Strg/⌘ + ${it.key})${n?.count ? ` · ${n.count} ${n.text}` : ""}${state ? ` · ${state.text}` : ""}`}
      onclick={() => onmode(it.id)}
    >
      <span class="icon">
        <Icon name={it.icon} size={rail ? "l" : "m"} />
        {#if rail && state}{@render dot(it.id, state)}{/if}
        {#if rail && n?.count}{@render badge(it.id, n)}{/if}
      </span>
      <span class="label">{it.label}</span>
      {#if !rail}
        {#if state}{@render dot(it.id, state)}{/if}
        {#if state?.tone === "bad"}<span class="bad" aria-hidden="true">getrennt</span>{/if}
        {#if n?.count}{@render badge(it.id, n)}{/if}
      {/if}
    </button>
  {/each}
</div>

<style>
  .modes {
    flex: none;
    display: grid;
    gap: 1px;
    margin: 0 var(--sp-2) var(--sp-2);
    padding-bottom: var(--sp-2);
    border-bottom: 1px solid var(--line);
  }
  button {
    all: unset;
    box-sizing: border-box;
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    min-width: 0;
    height: var(--row-sidebar);
    padding: 0 var(--sp-2);
    border-radius: var(--radius-s);
    color: var(--text);
    cursor: pointer;
  }
  button:hover {
    background: var(--bg-hover);
  }
  button[aria-selected="true"] {
    background: var(--bg-content);
    box-shadow: var(--shadow-s);
    font-weight: 600;
  }
  button:focus-visible {
    outline: 2px solid var(--focus);
  }
  .icon {
    position: relative;
    display: inline-flex;
  }
  .state {
    display: flex;
  }
  .bad {
    font-size: var(--fs-s);
    font-weight: 400;
    color: var(--danger);
  }
  .badge {
    box-sizing: border-box;
    min-width: 20px;
    margin-left: auto;
    padding: 0 6px;
    border-radius: var(--radius-pill);
    background: var(--badge-bg);
    color: var(--on-accent);
    font-size: var(--fs-xs);
    font-weight: 600;
    line-height: 18px;
    text-align: center;
  }

  .rail {
    align-content: start;
    gap: var(--sp-1);
    margin: 0;
    padding: var(--titlebar-h) 6px 0;
    border-right: 1px solid var(--line);
    border-bottom: none;
    background: var(--bg-rail);
  }
  .rail button {
    flex-direction: column;
    justify-content: center;
    gap: 3px;
    height: 52px;
    padding: 0;
    border-radius: var(--radius-m);
    font-size: var(--fs-xs);
  }
  .rail .state {
    position: absolute;
    right: 100%;
    bottom: 0;
    margin-right: 2px;
  }
  .rail .badge {
    position: absolute;
    left: 13px;
    top: -6px;
    min-width: 16px;
    padding: 0 4px;
    line-height: 16px;
  }
</style>
