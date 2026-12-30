<script lang="ts">
  // Datei im Verlauf: Bilder und die erste PDF-Seite direkt, alles andere als
  // Karte. Die Oberfläche erhält nur Bildpunkte aus dem Kern.
  import { untrack } from "svelte";
  import * as api from "./api";
  import { automatic, box, draw, picture, viewable } from "./chatFiles";
  import ChatSave from "./ChatSave.svelte";
  import { size } from "./format";
  import Icon from "./Icon.svelte";

  let { room, message, onopen }: { room: string; message: api.ChatMessage; onopen: () => void } = $props();

  const file = $derived(message.file!);
  // Neue Angaben, z. B. nach dem Senden, laden das Bild nicht neu.
  const first = untrack(() => message.file!);
  /** Allgemeine Dateien ordnet der Kern nach dem Inhalt ein. */
  const unsure = first.kind === "other" || first.kind === "pdf";
  let kind = $state(first.kind);
  let sorted = $state(!unsure);
  const known = $derived({ ...first, kind });
  const place = $derived(box(known));
  const auto = $derived(automatic(known));
  let holder = $state<HTMLElement | null>(null);
  let canvas = $state<HTMLCanvasElement | null>(null);
  let near = $state(false);
  const wanted = $derived(near && sorted && auto);
  let phase = $state<"wait" | "ready" | "bad">("wait");
  let error = $state("");

  // Erst laden, was in die Nähe des Fensters kommt.
  $effect(() => {
    if (!holder || !(unsure || automatic(first))) return;
    if (typeof IntersectionObserver === "undefined") {
      near = true;
      return;
    }
    const seen = new IntersectionObserver(
      (l) => {
        if (!l.some((e) => e.isIntersecting)) return;
        near = true;
        seen.disconnect();
      },
      { rootMargin: "400px" },
    );
    seen.observe(holder);
    return () => seen.disconnect();
  });
  $effect(() => {
    if (near && unsure) void untrack(sort);
  });
  $effect(() => {
    if (wanted) void untrack(load);
  });

  async function sort() {
    // Ohne Verbindung bleibt es bei der Angabe des Absenders; angezeigt wird
    // auch dann nur, was der Kern am Inhalt erkennt.
    kind = await api.chatFileKind(room, message.key).catch(() => first.kind);
    sorted = true;
  }

  async function load() {
    phase = "wait";
    try {
      const scale = Math.min(2, window.devicePixelRatio || 1);
      const b = await api.chatFileView(room, message.key, 0, Math.round(place.width * scale), Math.round(place.height * scale), true);
      if (!canvas) return;
      draw(canvas, picture(b));
      phase = "ready";
    } catch (e) {
      error = api.errorText(e);
      phase = "bad";
    }
  }

  const icon = $derived(kind === "video" ? "video" : kind === "image" ? "eye" : "note");
</script>

<div class="file" bind:this={holder} data-testid="chat-datei">
  {#if viewable(known) && phase !== "bad"}
    <button type="button" class="shot" style:width="{place.width}px" style:height="{place.height}px" title={file.name} aria-label={`${file.name} anzeigen`} onclick={onopen} data-testid="datei-anzeigen">
      <canvas bind:this={canvas} hidden={phase !== "ready"}></canvas>
      {#if phase !== "ready"}<span class="wait">{wanted ? "Wird geladen …" : auto ? "" : "Anzeigen"}</span>{/if}
    </button>
  {/if}
  {#if kind !== "image" || phase === "bad"}
    <div class="card">
      <Icon name={icon} />
      <span class="t"><b>{file.name}</b><span>{file.size === null ? "Größe unbekannt" : size(file.size)}{phase === "bad" ? ` · ${error}` : ""}</span></span>
      <ChatSave {room} {message} />
    </div>
  {/if}
</div>

<style>
  .file {
    display: grid;
    gap: var(--sp-1);
    justify-items: start;
    max-width: 100%;
  }
  .shot {
    all: unset;
    box-sizing: border-box;
    display: grid;
    place-items: center;
    max-width: 100%;
    overflow: hidden;
    border: 1px solid var(--line);
    border-radius: var(--radius-m);
    background: var(--bg-subtle);
    color: var(--text-2);
    cursor: pointer;
  }
  .shot:focus-visible {
    outline: 2px solid var(--focus);
  }
  canvas {
    width: 100%;
    height: 100%;
    object-fit: contain;
  }
  .wait {
    font-size: var(--fs-s);
  }
  .card {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--sp-2);
    max-width: 320px;
    padding: var(--sp-2) var(--sp-3);
    border: 1px solid var(--line);
    border-radius: var(--radius-m);
    background: var(--bg-content);
    color: var(--text);
  }
  .t {
    flex: 1;
    display: grid;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .t span {
    font-size: var(--fs-s);
    color: var(--text-2);
  }
</style>
