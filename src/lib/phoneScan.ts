// QR-Code eines Kontakts mit der Kamera lesen. Die Bilder gehen nur an den
// Kern und werden nirgends gespeichert.
import * as api from "./api";

/** Längste Kante des Bilds, das der Kern bekommt (höchstens 1280). */
const EDGE = 960;
const PAUSE = 200;
/** Danach geht die Kamera von selbst aus. */
const LIMIT = 120_000;

function cameraError(e: unknown): string {
  switch ((e as DOMException | undefined)?.name) {
    case "NotAllowedError":
    case "SecurityError":
      return "Der Zugriff auf die Kamera ist nicht erlaubt. Prüfe die Einstellungen des Systems oder füge den Code als Text ein.";
    case "NotFoundError":
    case "OverconstrainedError":
      return "Keine Kamera gefunden. Du kannst den Code auch als Text einfügen.";
    default:
      return "Die Kamera lässt sich nicht starten. Du kannst den Code auch als Text einfügen.";
  }
}

/** Aktuelles Bild in Graustufen; `null`, solange die Kamera noch keins liefert. */
function frame(video: HTMLVideoElement, ctx: CanvasRenderingContext2D) {
  const { videoWidth: vw, videoHeight: vh } = video;
  if (!vw || !vh) return null;
  const f = Math.min(1, EDGE / Math.max(vw, vh));
  const width = Math.round(vw * f);
  const height = Math.round(vh * f);
  ctx.canvas.width = width;
  ctx.canvas.height = height;
  ctx.drawImage(video, 0, 0, width, height);
  const rgba = ctx.getImageData(0, 0, width, height).data;
  const gray = new Uint8Array(width * height);
  for (let i = 0; i < gray.length; i++) gray[i] = (rgba[4 * i]! * 77 + rgba[4 * i + 1]! * 150 + rgba[4 * i + 2]! * 29) >> 8;
  return { width, height, gray };
}

/**
 * Liest, bis ein Code gefunden ist. `null`: abgebrochen. Die Kamera ist danach
 * in jedem Fall aus.
 */
export async function scan(video: HTMLVideoElement, signal: AbortSignal): Promise<string | null> {
  const ctx = document.createElement("canvas").getContext("2d", { willReadFrequently: true });
  if (!navigator.mediaDevices?.getUserMedia || !ctx) throw cameraError(undefined);
  let stream: MediaStream | undefined;
  const end = Date.now() + LIMIT;
  try {
    await api.phoneCamera(true);
    try {
      stream = await navigator.mediaDevices.getUserMedia({ audio: false, video: { width: { ideal: 1280 }, height: { ideal: 720 } } });
      if (signal.aborted) return null;
      video.srcObject = stream;
      await video.play();
    } catch (e) {
      if (signal.aborted) return null;
      throw cameraError(e);
    }
    while (!signal.aborted) {
      if (Date.now() > end) throw "Kein Code gefunden. Halte ihn ruhig und gut beleuchtet vor die Kamera.";
      const f = frame(video, ctx);
      const text = f && (await api.phoneQrRead(f.width, f.height, f.gray));
      if (text && !signal.aborted) return text;
      await new Promise((r) => setTimeout(r, PAUSE));
    }
    return null;
  } finally {
    stream?.getTracks().forEach((t) => t.stop());
    video.srcObject = null;
    void api.phoneCamera(false).catch(() => {});
  }
}
