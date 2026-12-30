// Matrix-Chat: Stand der Verbindung für alle Ansichten. Auch gesperrt; er
// nennt weder Server noch Konto.
import * as api from "./api";

const REASON: Record<api.ChatReason, string> = {
  certificate: "Das Zertifikat des Matrix-Servers ist ungültig oder nicht vertrauenswürdig.",
  signedOut: "Der Matrix-Server hat die Sitzung beendet. Bitte melde dich neu an.",
  relay: "Der Chat soll über den Relay laufen, der Relay ist aber nicht nutzbar. Eine direkte Verbindung baut die App dann nicht auf.",
  start: "Der Chat konnte nicht starten. Prüfe, ob auf dem Laufwerk noch Platz ist, und versuche es erneut.",
};

class ChatStore {
  view = $state<api.ChatView>({ enabled: false, account: false, connection: { state: "connecting" } });

  /** Lädt den Stand und folgt Änderungen; Rückgabe beendet das. */
  follow(): () => void {
    void this.refresh();
    const off = api.onChatState((v) => (this.view = v)).catch(() => null);
    return () => void off.then((f) => f?.());
  }

  async refresh(): Promise<void> {
    const v = await api.chatStatus().catch(() => null);
    if (v) this.view = v;
  }

  /** Fehler des letzten „Erneut versuchen“. */
  retryError = $state("");

  async retry(): Promise<void> {
    this.retryError = "";
    try {
      await api.chatRetry();
    } catch (e) {
      this.retryError = api.errorText(e);
    }
  }
}

export const chat = new ChatStore();

export interface ChatState {
  tone: "ok" | "wait" | "bad" | "neutral";
  text: string;
  reason: string | null;
  /** Ein neuer Versuch ist möglich; sonst hilft nur eine neue Anmeldung. */
  retry: boolean;
}

/** Grün nur, wenn der Server die Sitzung bestätigt hat, gelb, solange die App es von selbst versucht. */
export function chatState(v: api.ChatView): ChatState {
  if (!v.account) return { tone: "neutral", text: "Kein Matrix-Konto", reason: null, retry: false };
  switch (v.connection.state) {
    case "online":
      return { tone: "ok", text: "Chat verbunden", reason: null, retry: false };
    case "failed":
      return { tone: "bad", text: "Chat getrennt", reason: REASON[v.connection.reason], retry: v.connection.reason === "certificate" || v.connection.reason === "start" };
    default:
      return { tone: "wait", text: "Chat verbindet …", reason: null, retry: true };
  }
}
