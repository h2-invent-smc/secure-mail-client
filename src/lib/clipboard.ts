// Text in die Zwischenablage. Der ältere Weg zuerst: Er wirkt sofort im
// Klick und geht in allen drei WebViews ohne zusätzliche Rechte.
import { showToast } from "./toast.svelte";

export async function copyText(text: string, what: string): Promise<void> {
  let ok = false;
  const focused = document.activeElement as HTMLElement | null;
  const area = document.createElement("textarea");
  area.value = text;
  area.readOnly = true;
  area.className = "sr-only";
  document.body.append(area);
  try {
    area.focus();
    area.select();
    ok = document.execCommand("copy");
  } catch {
    // Unten folgt der neuere Weg.
  } finally {
    area.remove();
    focused?.focus();
  }
  if (!ok) {
    try {
      await navigator.clipboard.writeText(text);
      ok = true;
    } catch {
      // Beide Wege gesperrt.
    }
  }
  showToast(ok ? `${what} kopiert.` : "Kopieren ist nicht möglich.");
}
