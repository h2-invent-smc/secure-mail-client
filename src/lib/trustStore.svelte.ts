// Matrix-Chat: bestätigte Geräte, Wiederherstellung und der laufende
// Vergleich, für alle Ansichten nach dem Entsperren.
import * as api from "./api";

const EMPTY: api.ChatTrust = { device: "unknown", recovery: "unknown", backup: false, others: false, compare: null };

class TrustStore {
  view = $state.raw<api.ChatTrust>(EMPTY);

  follow(): () => void {
    let newer = false;
    const off = api
      .onChatTrust((v) => {
        newer = true;
        this.view = v;
      })
      .catch(() => null);
    void api
      .chatTrust()
      .then((v) => newer || (this.view = v))
      .catch(() => {});
    return () => {
      void off.then((f) => f?.());
      this.view = EMPTY;
    };
  }
}

export const trust = new TrustStore();
