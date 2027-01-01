// Navigation: Zahlen (ungelesene Mails, verpasste Anrufe, ungelesene
// Chat-Nachrichten) und Zustand des Relays für alle Bereiche. Nur entsperrt
// und nur im Arbeitsspeicher; eine Sperre setzt alles zurück.
import * as api from "./api";
import { chatReads } from "./chatReads.svelte";

export const RELAY_LABEL: Record<api.RelayState, string> = {
  off: "Ohne Relay",
  unknown: "Relay wird geprüft",
  connected: "Relay verbunden",
  disconnected: "Relay getrennt",
};
export const RELAY_TONE = { off: "neutral", unknown: "neutral", connected: "ok", disconnected: "bad" } as const;

/** Zahl in der Navigation und in Listen. */
export const countText = (n: number): string => (n > 99 ? "99+" : String(n));

/** Ungelesene Nachrichten in den Posteingängen. */
export const inboxUnread = (folders: api.Folder[]): number =>
  folders.filter((f) => f.specialUse === "inbox").reduce((n, f) => n + f.unread, 0);

/** Ungelesene Nachrichten in beigetretenen Räumen. */
export const chatUnread = (rooms: api.ChatRoom[]): number => rooms.filter((r) => !r.invited).reduce((n, r) => n + r.unread, 0);

class NavigationStore {
  mail = $state(0);
  missed = $state(0);
  private rooms = $state.raw<api.ChatRoom[]>([]);
  readonly chat = $derived(chatUnread(chatReads.apply(this.rooms)));
  relay = $state<api.RelayState>("off");
  /** Zählt die Abfragen: Es gilt nur die letzte. */
  private asked = 0;

  /** Lädt den Stand und folgt Änderungen; Rückgabe beendet das und leert alles. */
  follow(): () => void {
    let gone = false;
    let rooms = false;
    let relay = false;
    const offs = [
      api.onSync((e) => e.state === "done" && void this.loadMail()),
      api.onPhoneHistory(() => void this.loadMissed()),
      api.onChatRooms((l) => {
        rooms = true;
        chatReads.settle(l);
        this.rooms = l;
      }),
      api.onRelayStatus((s) => {
        relay = true;
        this.relay = s.state;
      }),
    ].map((p) => p.catch(() => null));
    const accounts = () => void this.loadMail();
    window.addEventListener(api.ACCOUNTS_CHANGED, accounts);
    void this.loadMail();
    void this.loadMissed();
    void api
      .chatRooms()
      .then((l) => gone || rooms || (this.rooms = l))
      .catch(() => {});
    void api
      .relayStatus()
      .then((s) => gone || relay || (this.relay = s.state))
      .catch(() => {});
    return () => {
      gone = true;
      window.removeEventListener(api.ACCOUNTS_CHANGED, accounts);
      for (const o of offs) void o.then((f) => f?.());
      this.asked++;
      this.mail = this.missed = 0;
      this.rooms = [];
      chatReads.clear();
      this.relay = "off";
    };
  }

  /** Im Bereich Mail meldet dieser jede Änderung selbst (`setMail`). */
  private async loadMail(): Promise<void> {
    const n = ++this.asked;
    try {
      const accounts = await api.listAccounts();
      const all = await Promise.all(accounts.map((a) => api.listFolders(a.id)));
      if (this.asked === n) this.mail = inboxUnread(all.flat());
    } catch {
      // Der nächste Abgleich versucht es erneut.
    }
  }

  setMail(n: number): void {
    this.asked++;
    this.mail = n;
  }

  private async loadMissed(): Promise<void> {
    const n = await api.phoneMissed().catch(() => null);
    if (n !== null) this.missed = n;
  }

  /** Die Anrufliste ist zu sehen: Verpasste Anrufe gelten als gesehen. */
  async seenCalls(): Promise<void> {
    await api.phoneMissedSeen().catch(() => {});
    await this.loadMissed();
  }
}

export const navigation = new NavigationStore();
