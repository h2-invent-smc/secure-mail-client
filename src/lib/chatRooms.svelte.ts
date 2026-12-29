// Matrix-Chat: Raumliste, geöffneter Raum und Profilbilder. Der Stand lebt nur,
// solange der Bereich Chat angezeigt wird; eine Sperre verwirft ihn.
import * as api from "./api";

/** Wendet Änderungen aus dem Kern der Reihe nach an. */
export function applyChanges(items: api.ChatItem[], changes: api.ChatChange[]): api.ChatItem[] {
  let out = [...items];
  for (const c of changes) {
    if (c.op === "reset") out = [...c.items];
    else out.splice(c.at, c.remove, ...c.items);
  }
  return out;
}

export class RoomStore {
  list = $state.raw<api.ChatRoom[]>([]);
  /** Geöffneter Raum. */
  id = $state<string | null>(null);
  items = $state.raw<api.ChatItem[]>([]);
  loading = $state(false);
  error = $state("");
  /** Angefangene Nachrichten je Raum. */
  readonly drafts = new Map<string, string>();
  readonly room = $derived(this.list.find((r) => r.id === this.id) ?? null);

  follow(): () => void {
    let newer = false;
    const off = api
      .onChatRooms((l) => {
        newer = true;
        this.show(l);
      })
      .catch(() => null);
    void api
      .chatRooms()
      .then((l) => newer || this.show(l))
      .catch(() => {});
    return () => {
      void off.then((f) => f?.());
      this.close();
    };
  }

  private show(l: api.ChatRoom[]) {
    this.list = l;
    // Verlassen, abgelehnt oder abgemeldet.
    if (this.id && !l.some((r) => r.id === this.id)) this.close();
  }

  reset() {
    this.close();
    this.list = [];
    this.drafts.clear();
    this.pictures.clear();
  }

  close() {
    const id = this.id;
    this.id = null;
    this.items = [];
    if (id) void api.chatRoomClose(id).catch(() => {});
  }

  async open(id: string): Promise<void> {
    if (this.id === id) return;
    this.id = id;
    this.items = [];
    this.error = "";
    // Einladungen haben noch keinen Verlauf.
    if (this.list.find((r) => r.id === id)?.invited) return;
    this.loading = true;
    try {
      await api.chatRoomOpen(id, (c) => {
        if (this.id === id) this.items = applyChanges(this.items, c);
      });
    } catch (e) {
      if (this.id === id) this.error = api.errorText(e);
    } finally {
      if (this.id === id) this.loading = false;
    }
  }

  /** Führt etwas für den geöffneten Raum aus. `false`: fehlgeschlagen. */
  async act(f: (room: string) => Promise<unknown>): Promise<boolean> {
    const id = this.id;
    if (!id) return false;
    this.error = "";
    try {
      await f(id);
      return true;
    } catch (e) {
      if (this.id === id) this.error = api.errorText(e);
      return false;
    }
  }

  async accept(): Promise<void> {
    const id = this.id;
    if (!(await this.act(api.chatInviteAccept)) || !id || this.id !== id) return;
    this.id = null;
    // Die Liste nennt den Raum womöglich noch als Einladung.
    this.list = this.list.map((r) => (r.id === id ? { ...r, invited: false, inviter: null } : r));
    await this.open(id);
  }

  async decline(): Promise<void> {
    if (await this.act(api.chatInviteDecline)) this.close();
  }

  // ---------------------------------------------------------- Profilbilder

  private readonly pictures = new Map<string, Promise<ImageData | null>>();

  picture(uri: string): Promise<ImageData | null> {
    let p = this.pictures.get(uri);
    if (!p) {
      p = api
        .chatAvatar(uri)
        .then((b) => new ImageData(new Uint8ClampedArray(b), 96, 96))
        .catch(() => null);
      this.pictures.set(uri, p);
      // Vielleicht fehlte nur die Verbindung: beim nächsten Anzeigen erneut.
      void p.then((i) => i || this.pictures.delete(uri));
    }
    return p;
  }
}
