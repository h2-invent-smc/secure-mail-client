// Suche im Chat: Einstellungen und wie weit der Verlauf auf dem Gerät reicht.
import * as api from "./api";

export const RANGES: [api.ChatSearchRange, string][] = [
  ["6", "6 Monate"],
  ["12", "12 Monate"],
  ["all", "Alle Nachrichten"],
];
export const LIMITS: [api.ChatStorageLimit, string][] = [
  ["1", "1 GB"],
  ["2", "2 GB"],
  ["5", "5 GB"],
  ["10", "10 GB"],
  ["all", "Alle Nachrichten"],
];

const date = (t: number) => new Date(t).toLocaleDateString("de-DE", { day: "numeric", month: "long", year: "numeric" });

export class ChatSearchState {
  view = $state.raw<api.ChatSearchView | null>(null);
  error = $state("");

  follow(): () => void {
    let newer = false;
    const off = api
      .onChatSearch((v) => {
        newer = true;
        this.view = v;
      })
      .catch(() => null);
    void api
      .chatSearchState()
      .then((v) => newer || (this.view = v))
      .catch(() => {});
    return () => void off.then((f) => f?.());
  }

  async set(change: Partial<api.ChatSearchSettings>): Promise<void> {
    if (!this.view) return;
    this.error = "";
    try {
      this.view = await api.chatSearchSet({ ...this.view.settings, ...change });
    } catch (e) {
      this.error = api.errorText(e);
    }
  }

  /** Wie weit die Suche reicht, in Worten. */
  readonly reach = $derived.by(() => {
    const v = this.view;
    if (!v) return "";
    const p = v.progress;
    if (p.complete) return v.settings.range === "all" ? "Durchsucht alles." : "Durchsucht den ganzen Zeitraum.";
    const from = p.since ? `Vollständig ab ${date(p.since)}.` : "Noch nicht vollständig.";
    if (p.full) return `${from} Mehr lässt die Speichergrenze nicht zu.`;
    return `${from} ${v.settings.paused ? "Laden angehalten." : "Älteres wird geladen."}`;
  });
}
