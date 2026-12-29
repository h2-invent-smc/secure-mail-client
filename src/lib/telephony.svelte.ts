// Telefon: Stand von Anmeldung und Gespräch für alle Ansichten. Nur im
// Arbeitsspeicher; gesperrt liefert der Kern keine Namen.
import * as api from "./api";
import { showToast } from "./toast.svelte";

const ENDED: Partial<Record<api.CallOutcome, string>> = {
  busy: "Besetzt.",
  declined: "Anruf abgelehnt.",
  noAnswer: "Niemand hat abgehoben.",
  notFound: "Diese Nummer gibt es nicht.",
  failed: "Der Anruf ist fehlgeschlagen.",
};

class PhoneStore {
  view = $state<api.PhoneView>({ enabled: true, configured: false, account: false, registration: { state: "off" }, call: null });

  /** Lädt den Stand und folgt Änderungen; Rückgabe beendet das. */
  follow(): () => void {
    void this.refresh();
    const offs = [
      api.onPhoneState((v) => (this.view = v)).catch(() => null),
      api
        .onPhoneEnded((e) => {
          const t = e.incoming ? undefined : ENDED[e.outcome];
          if (t) showToast(t, 5000);
        })
        .catch(() => null),
    ];
    return () => offs.forEach((o) => void o.then((f) => f?.()));
  }

  async refresh(): Promise<void> {
    const v = await api.phoneStatus().catch(() => null);
    if (v) this.view = v;
  }

  /** Sofort bei der Sperre: Namen entfernen, dann den Stand neu holen. */
  locked(): void {
    const c = this.view.call;
    if (c) this.view = { ...this.view, call: { ...c, name: null, remoteName: null } };
    void this.refresh();
  }

  /** Fehler des letzten „Erneut versuchen“. */
  retryError = $state("");

  async retry(): Promise<void> {
    this.retryError = "";
    try {
      await api.phoneRetry();
    } catch (e) {
      this.retryError = api.errorText(e);
    }
  }

  async dial(number: string): Promise<void> {
    try {
      await api.phoneDial(number);
    } catch (e) {
      showToast(api.errorText(e), 6000);
    }
  }
}

export const phone = new PhoneStore();

/** Dauer als m:ss bzw. h:mm:ss. */
export function duration(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  const two = (n: number) => String(n).padStart(2, "0");
  const h = Math.floor(s / 3600);
  return h > 0 ? `${h}:${two(Math.floor(s / 60) % 60)}:${two(s % 60)}` : `${Math.floor(s / 60)}:${two(s % 60)}`;
}

/** Anzeige der Anmeldung beim SIP-Anbieter: grün nur, wenn sie bestätigt ist, gelb, solange sie läuft. */
export function registrationStatus(v: api.PhoneView, locked = false): { tone: "ok" | "wait" | "bad" | "neutral"; text: string; reason: string | null } {
  const r = v.registration;
  if (!v.account) return { tone: "neutral", text: "Kein SIP-Zugang", reason: null };
  if (!v.configured && locked) return { tone: "bad", text: "SIP getrennt", reason: "Im gesperrten Zustand ist das Telefon nicht angemeldet." };
  if (!v.configured) return { tone: "bad", text: "SIP getrennt", reason: "Das SIP-Passwort fehlt. Bitte gib es erneut ein." };
  switch (r.state) {
    case "online":
      return { tone: "ok", text: "SIP verbunden", reason: null };
    case "connecting":
      return { tone: "wait", text: "SIP verbindet …", reason: null };
    case "failed":
      return { tone: "bad", text: "SIP getrennt", reason: r.reason };
    default:
      return { tone: "bad", text: "SIP getrennt", reason: "Das Telefon ist nicht angemeldet." };
  }
}

export const KEYS = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "*", "0", "#"];
