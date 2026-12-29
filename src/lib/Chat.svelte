<script lang="ts">
  // Bereich Chat (Matrix). Bisher Konto und Verbindung; Räume und Nachrichten
  // folgen (#215).
  import { chat } from "./chatStore.svelte";
  import ChatStatus from "./ChatStatus.svelte";
  import Icon from "./Icon.svelte";
  import ModeSwitch, { type Mode } from "./ModeSwitch.svelte";

  let {
    onmode,
    onsettings = () => {},
    onlock = () => {},
  }: { onmode: (m: Mode) => void; onsettings?: (tab?: "chat") => void; onlock?: () => void } = $props();
</script>

<div class="chat">
  <aside class="sidebar" aria-label="Chat">
    <div class="titlebar" data-tauri-drag-region></div>
    <ModeSwitch mode="chat" {onmode} />
    <nav aria-label="Chat">
      <button type="button" class="item" aria-disabled="true" title="Räume folgen"><Icon name="chat" /> Räume <span class="soon">folgt</span></button>
      <button type="button" class="item" aria-disabled="true" title="Direktnachrichten folgen"><Icon name="user" /> Direktnachrichten <span class="soon">folgt</span></button>
    </nav>
    <ChatStatus part="reason" />
    <div class="foot">
      <button type="button" class="iconbtn" onclick={onlock} title="Tresor sperren" aria-label="Tresor sperren"><Icon name="lock" /></button>
      <ChatStatus part="line" />
      <button type="button" class="iconbtn" onclick={() => onsettings()} title="Einstellungen öffnen (Strg/⌘ + ,)" aria-label="Einstellungen öffnen">
        <Icon name="gear" />
      </button>
    </div>
  </aside>

  <section class="main" aria-label="Verlauf">
    <div class="head" data-tauri-drag-region></div>
    <div class="empty">
      {#if chat.view.account}
        <h2>Konto angemeldet</h2>
        <p class="hint">Räume und Nachrichten folgen in einer der nächsten Versionen.</p>
      {:else}
        <h2>Noch kein Matrix-Konto</h2>
        <p class="hint">Melde dich mit deinem Matrix-Konto an, um zu chatten.</p>
        <button type="button" onclick={() => onsettings("chat")} data-testid="chat-einrichten">Anmelden …</button>
      {/if}
    </div>
  </section>
</div>

<style>
  .chat {
    display: grid;
    grid-template-columns: var(--col-sidebar) minmax(0, 1fr);
    height: 100%;
  }
  .sidebar {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    background: var(--bg-sidebar);
    border-right: 1px solid var(--line);
  }
  .titlebar,
  .head {
    height: var(--titlebar-h);
    flex: none;
  }
  .head {
    border-bottom: 1px solid var(--line);
    background: var(--bg-toolbar);
  }
  nav {
    flex: 1;
    display: grid;
    align-content: start;
    gap: 2px;
    padding: 0 var(--sp-2);
  }
  .item {
    justify-self: stretch;
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    height: var(--row-sidebar);
    padding: 0 var(--sp-2);
    border: none;
    background: none;
    color: var(--text-2);
    font-weight: 400;
    text-align: left;
    cursor: default;
  }
  .soon {
    margin-left: auto;
    font-size: var(--fs-xs);
  }
  .foot {
    box-sizing: border-box;
    flex: none;
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    min-height: 44px;
    border-top: 1px solid var(--line);
    padding: var(--sp-2) var(--sp-3);
    font-size: var(--fs-s);
    color: var(--text-2);
  }
  .main {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
  }
  .empty {
    flex: 1;
    display: grid;
    align-content: center;
    justify-items: center;
    gap: var(--sp-3);
    padding: var(--sp-5);
    text-align: center;
  }
  h2,
  p {
    margin: 0;
  }
</style>
