<script lang="ts">
  // Profilbild in einem Kreis. Ohne Bild, beim Laden und bei Fehlern stehen die
  // Initialen da. Das Bild ist kein Beleg für die Identität.
  import type { RoomStore } from "./chatRooms.svelte";
  import { initials } from "./format";

  let {
    store,
    id,
    name,
    uri,
    size = "m",
  }: { store: RoomStore; id: string; name: string; uri: string | null; size?: "s" | "m" } = $props();

  let canvas = $state<HTMLCanvasElement | null>(null);
  let shown = $state<string | null>(null);

  /** Gleiche Kennung, gleiche Farbe. */
  const color = $derived([...id].reduce((h, c) => (h * 31 + c.codePointAt(0)!) >>> 0, 7) % 6);

  $effect(() => {
    const want = uri;
    shown = null;
    if (!want || !canvas) return;
    const target = canvas;
    let current = true;
    void store.picture(want).then((img) => {
      if (!current || !img) return;
      target.getContext("2d")?.putImageData(img, 0, 0);
      shown = want;
    });
    return () => (current = false);
  });
</script>

<span class="av {size} c{color}" aria-hidden="true">
  {#if !shown}{initials(name.replace(/^[@#!]/, ""))}{/if}
  {#if uri}<canvas bind:this={canvas} width="96" height="96" hidden={!shown}></canvas>{/if}
</span>

<style>
  .av {
    flex: none;
    display: grid;
    place-items: center;
    overflow: hidden;
    border-radius: 50%;
    font-weight: 600;
    color: var(--text);
    user-select: none;
  }
  .m {
    width: 36px;
    height: 36px;
    font-size: var(--fs-s);
  }
  .s {
    width: 28px;
    height: 28px;
    font-size: var(--fs-xs);
  }
  canvas {
    width: 100%;
    height: 100%;
  }
  .c0 {
    background: color-mix(in srgb, var(--cal-blue) 25%, var(--bg-content));
  }
  .c1 {
    background: color-mix(in srgb, var(--cal-orange) 25%, var(--bg-content));
  }
  .c2 {
    background: color-mix(in srgb, var(--cal-green) 25%, var(--bg-content));
  }
  .c3 {
    background: color-mix(in srgb, var(--cal-purple) 25%, var(--bg-content));
  }
  .c4 {
    background: color-mix(in srgb, var(--cal-red) 25%, var(--bg-content));
  }
  .c5 {
    background: color-mix(in srgb, var(--cal-graphite) 25%, var(--bg-content));
  }
</style>
