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
  view = $state<api.PhoneView>({ configured: false, registration: { state: "off" }, call: null });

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

/** Text zur Anmeldung beim SIP-Anbieter. */
export function registrationText(r: api.PhoneRegistration): string {
  switch (r.state) {
    case "online":
      return "Angemeldet";
    case "connecting":
      return "Anmeldung läuft …";
    case "failed":
      return r.reason;
    default:
      return "Nicht angemeldet";
  }
}

export const KEYS = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "*", "0", "#"];
