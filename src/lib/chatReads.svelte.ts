// Eben gelesene Räume: Der Server hat die Lesemarke angenommen, meldet den
// Zähler aber erst mit dem nächsten Abgleich. Bis dahin gilt der Raum hier als
// gelesen, in der Raumliste und in der Navigation zugleich.
import type { ChatRoom } from "./api";

class ChatReads {
  /** Raum und Zeit der letzten Nachricht, bis zu der gelesen ist. */
  private at = $state.raw(new Map<string, number | null>());

  add(room: string, time: number | null): void {
    this.at = new Map(this.at).set(room, time);
  }

  /** Was der Server inzwischen selbst als gelesen meldet, braucht es nicht mehr. */
  settle(list: ChatRoom[]): void {
    const done = list.filter((r) => this.at.has(r.id) && (r.time !== this.at.get(r.id) || !(r.unread || r.mentioned)));
    if (!done.length) return;
    const next = new Map(this.at);
    for (const r of done) next.delete(r.id);
    this.at = next;
  }

  /** Neuere Nachrichten zählen wieder. */
  apply(list: ChatRoom[]): ChatRoom[] {
    if (!this.at.size) return list;
    return list.map((r) => (this.at.has(r.id) && this.at.get(r.id) === r.time ? { ...r, unread: 0, mentioned: false } : r));
  }

  clear(): void {
    this.at = new Map();
  }
}

export const chatReads = new ChatReads();
