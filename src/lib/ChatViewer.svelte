<script lang="ts">
  // Bild oder PDF groß ansehen: blättern, vergrößern, speichern.
  import * as api from "./api";
  import { draw, MAX_EDGE, picture } from "./chatFiles";
  import ChatSave from "./ChatSave.svelte";
  import { focusNow } from "./focus";
  import Icon from "./Icon.svelte";

  let { room, message, onclose }: { room: string; message: api.ChatMessage; onclose: () => void } = $props();

  const ZOOM = [1, 1.5, 2, 3];
  const file = $derived(message.file!);
  let area = $state<HTMLElement | null>(null);
  let canvas = $state<HTMLCanvasElement | null>(null);
  let page = $state(0);
  let pages = $state(1);
  let zoom = $state(0);
  let busy = $state(true);
  let error = $state("");
  /** Anzeigegröße in CSS-Pixeln. */
  let shown = $state({ width: 0, height: 0 });
  let asked = 0;

  $effect(() => {
    if (!area || !canvas) return;
    void show(page, ZOOM[zoom] ?? 1, area, canvas);
  });

  async function show(p: number, z: number, box: HTMLElement, target: HTMLCanvasElement) {
    const n = ++asked;
    busy = true;
    error = "";
    const dense = Math.min(2, window.devicePixelRatio || 1);
    const [w, h] = [Math.max(200, box.clientWidth - 32) * z, Math.max(200, box.clientHeight - 32) * z];
    const edge = (v: number) => Math.min(MAX_EDGE, Math.round(v * dense));
    try {
      const got = picture(await api.chatFileView(room, message.key, p, edge(w), edge(h), false));
      if (n !== asked) return;
      draw(target, got);
      pages = got.pages;
      const [iw, ih] = [got.image.width, got.image.height];
      // Bilder ohne Vergrößerung nie über ihre eigene Größe hinaus.
      const fit = Math.min(w / iw, h / ih, z > 1 || file.kind === "pdf" ? Infinity : 1);
      shown = { width: iw * fit, height: ih * fit };
    } catch (e) {
      if (n === asked) error = api.errorText(e);
    } finally {
      if (n === asked) busy = false;
    }
  }

  const turn = (by: number) => {
    page = Math.min(pages - 1, Math.max(0, page + by));
    area?.scrollTo?.(0, 0);
  };
  function key(e: KeyboardEvent) {
    const act: Record<string, () => void> = {
      Escape: onclose,
      ArrowRight: () => turn(1),
      PageDown: () => turn(1),
      ArrowLeft: () => turn(-1),
      PageUp: () => turn(-1),
      "+": () => (zoom = Math.min(ZOOM.length - 1, zoom + 1)),
      "-": () => (zoom = Math.max(0, zoom - 1)),
    };
    const f = act[e.key];
    if (!f) return;
    e.preventDefault();
    f();
  }
</script>

<div class="modal-backdrop" role="presentation">
  <div class="view" role="dialog" aria-modal="true" aria-label={file.name} tabindex="-1" use:focusNow onkeydown={key} data-testid="chat-ansicht">
    <header>
      <b>{file.name}</b>
      {#if pages > 1}
        <button type="button" class="iconbtn" title="Vorige Seite" aria-label="Vorige Seite" disabled={page === 0} onclick={() => turn(-1)}><Icon name="chevronLeft" /></button>
        <span role="status" data-testid="ansicht-seite">Seite {page + 1} von {pages}</span>
        <button type="button" class="iconbtn" title="Nächste Seite" aria-label="Nächste Seite" disabled={page + 1 >= pages} onclick={() => turn(1)} data-testid="ansicht-weiter"><Icon name="chevronRight" /></button>
      {/if}
      <button type="button" class="iconbtn" title="Verkleinern" aria-label="Verkleinern" disabled={zoom === 0} onclick={() => (zoom -= 1)}><Icon name="minus" /></button>
      <button type="button" class="iconbtn" title="Vergrößern" aria-label="Vergrößern" disabled={zoom === ZOOM.length - 1} onclick={() => (zoom += 1)} data-testid="ansicht-groesser"><Icon name="plus" /></button>
      <ChatSave {room} {message} />
      <button type="button" class="iconbtn" title="Schließen (Esc)" aria-label="Schließen" onclick={onclose} data-testid="ansicht-zu"><Icon name="close" /></button>
    </header>
    <div class="area" bind:this={area} aria-busy={busy}>
      {#if error}<p class="error" role="alert">{error}</p>{:else if busy && !shown.width}<p class="hint" role="status">Wird geladen …</p>{/if}
      <canvas bind:this={canvas} hidden={!!error || !shown.width} style:width="{shown.width}px" style:height="{shown.height}px"></canvas>
    </div>
  </div>
</div>

<style>
  .view {
    display: grid;
    grid-template-rows: auto minmax(0, 1fr);
    width: calc(100vw - 2 * var(--sp-6));
    height: calc(100vh - 2 * var(--sp-6));
    border: 1px solid var(--line);
    border-radius: var(--radius-l);
    background: var(--bg-content);
    overflow: hidden;
  }
  header {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    padding: var(--sp-2) var(--sp-3);
    border-bottom: 1px solid var(--line);
  }
  b {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  header span {
    font-size: var(--fs-s);
    color: var(--text-2);
  }
  .area {
    display: grid;
    padding: var(--sp-4);
    overflow: auto;
    background: var(--bg-subtle);
  }
  .area > * {
    margin: auto;
  }
</style>
