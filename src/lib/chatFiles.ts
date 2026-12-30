// Dateien im Chat: Bildpunkte aus dem Kern und Größen für die Anzeige.
import type * as api from "./api";

/** Größte Kante, die der Kern liefert. */
export const MAX_EDGE = 2400;
/** Größere Dateien lädt der Verlauf erst auf Klick; der Kern erzwingt es. */
const AUTO = 20_000_000;

export interface Picture {
  image: ImageData;
  pages: number;
  /** Nach dem Inhalt, nicht nach dem Namen. */
  pdf: boolean;
}

/** Maße, Seitenzahl und PDF ja oder nein (je vier Bytes), dann RGBA. */
export function picture(b: ArrayBuffer): Picture {
  const head = new DataView(b, 0, 16);
  const [w, h, pages] = [head.getUint32(0, true), head.getUint32(4, true), head.getUint32(8, true)];
  return { image: new ImageData(new Uint8ClampedArray(b, 16), w, h), pages, pdf: head.getUint32(12, true) === 1 };
}

export function draw(canvas: HTMLCanvasElement, p: Picture) {
  canvas.width = p.image.width;
  canvas.height = p.image.height;
  canvas.getContext("2d")?.putImageData(p.image, 0, 0);
}

export const viewable = (f: api.ChatFile) => f.kind === "image" || f.kind === "pdf";

/** Lädt ohne Klick. Ohne Angabe der Größe nie. */
export const automatic = (f: api.ChatFile) => viewable(f) && f.size !== null && f.size <= AUTO;

/** Platz im Verlauf, bevor das Bild da ist; danach springt nichts. */
export function box(f: api.ChatFile, maxW = 320, maxH = 240): { width: number; height: number } {
  const [w, h] = f.width && f.height ? [f.width, f.height] : f.kind === "pdf" ? [210, 297] : [4, 3];
  const scale = Math.min(maxW / w, maxH / h, f.width ? 1 : Infinity);
  return { width: Math.max(48, Math.round(w * scale)), height: Math.max(48, Math.round(h * scale)) };
}
