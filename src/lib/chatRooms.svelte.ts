// Matrix-Chat: Raumliste, geöffneter Raum und Profilbilder. Der Stand lebt nur,
// solange der Bereich Chat angezeigt wird; eine Sperre verwirft ihn.
import * as api from "./api";
import { chatReads } from "./chatReads.svelte";

/** So lange nach dem letzten Zeichen speichert die App den Entwurf. */
const DRAFT_DELAY = 600;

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
  private received = $state.raw<api.ChatRoom[]>([]);
  readonly list = $derived(chatReads.apply(this.received));
  /** Geöffneter Raum. */
  id = $state<string | null>(null);
  /** Fundstelle, bei der er geöffnet ist; `null`: am Ende. */
  at = $state<string | null>(null);
  /** Erste Nachricht des geöffneten Threads; `null`: der ganze Raum. */
  thread = $state<string | null>(null);
  spaces = $state.raw<api.ChatSpace[]>([]);
  /** Gewählter Space; `null`: alle Räume. */
  spaceId = $state<string | null>(null);
  readonly space = $derived(this.spaces.find((s) => s.id === this.spaceId) ?? null);
  /** Zählt das Öffnen: Es gilt nur der letzte Verlauf. */
  private opening = 0;
  items = $state.raw<api.ChatItem[]>([]);
  loading = $state(false);
  error = $state("");
  /** Angefangene Nachrichten je Raum; der Kern legt sie in den Tresor. */
  readonly drafts = new Map<string, string>();
  private readonly unsaved = new Map<string, ReturnType<typeof setTimeout>>();
  /** Personen im geöffneten Raum mit neuer Identität. */
  changed = $state.raw<api.ChatChanged["people"]>([]);
  /** Dateien, die mit der nächsten Nachricht hinausgehen. */
  picks = $state.raw<api.ChatPick[]>([]);
  /** Wer im geöffneten Raum gerade schreibt. */
  writers = $state.raw<api.ChatPerson[]>([]);
  /** Namen der Mitglieder, sobald sie gebraucht wurden. */
  members = $state.raw<api.ChatMembers | null>(null);
  private asking = false;
  /** Wovon der Detailbereich erzählt; `null`: Er ist zu. */
  details = $state<"room" | "space" | null>(null);
  /** Zählt eigene Änderungen am Raum, damit der Detailbereich neu lädt. */
  touched = $state(0);
  /** Gerade angelegter oder betretener Raum, der noch nicht in der Liste steht. */
  private awaited: string | null = null;
  readonly room = $derived(this.list.find((r) => r.id === this.id) ?? null);

  follow(): () => void {
    let newer = false;
    const off = api
      .onChatRooms((l) => {
        newer = true;
        this.show(l);
      })
      .catch(() => null);
    const files = api
      .onChatFiles((d) => {
        if (d.room !== this.id) return;
        this.picks = [...this.picks, ...d.picks];
        if (d.error) this.error = d.error;
      })
      .catch(() => null);
    const typing = api.onChatTyping((w) => w.room === this.id && (this.writers = w.people)).catch(() => null);
    const people = api.onChatChanged((c) => c.room === this.id && (this.changed = c.people)).catch(() => null);
    let newerSpaces = false;
    const spaces = api
      .onChatSpaces((l) => {
        newerSpaces = true;
        this.showSpaces(l);
      })
      .catch(() => null);
    void api
      .chatSpaces()
      .then((l) => newerSpaces || this.showSpaces(l))
      .catch(() => {});
    void api
      .chatRooms()
      .then((l) => newer || this.show(l))
      .catch(() => {});
    return () => {
      void off.then((f) => f?.());
      void people.then((f) => f?.());
      void files.then((f) => f?.());
      void typing.then((f) => f?.());
      void spaces.then((f) => f?.());
      this.close();
    };
  }

  private show(l: api.ChatRoom[]) {
    this.received = l;
    // Verlassen, abgelehnt oder abgemeldet.
    if (this.id && !l.some((r) => r.id === this.id)) this.close();
    if (this.awaited) this.enter(this.awaited);
  }

  private showSpaces(l: api.ChatSpace[]) {
    this.spaces = l;
    if (this.awaited) this.enter(this.awaited);
  }

  /** Öffnet einen Raum oder wählt einen Space, sobald er in der Liste steht. */
  enter(id: string) {
    if (this.spaces.some((s) => s.id === id)) {
      this.awaited = null;
      this.spaceId = id;
      return;
    }
    const there = this.list.some((r) => r.id === id && !r.invited);
    this.awaited = there ? null : id;
    if (there) void this.open(id);
  }

  /** Entwurf aus dem Tresor, wenn hier noch keiner steht. */
  async loadDraft(id: string): Promise<string> {
    const known = this.drafts.get(id);
    if (known !== undefined) return known;
    const text = await api.chatDraft(id).catch(() => null);
    if (text === null) return "";
    // Inzwischen kann schon getippt worden sein.
    if (!this.drafts.has(id)) this.drafts.set(id, text);
    return this.drafts.get(id) ?? "";
  }

  setDraft(id: string, text: string) {
    if ((this.drafts.get(id) ?? "") === text) return;
    this.drafts.set(id, text);
    clearTimeout(this.unsaved.get(id));
    this.unsaved.set(id, setTimeout(() => this.saveDraft(id), DRAFT_DELAY));
  }

  /** Speichert sofort, was noch wartet. */
  saveDraft(id: string) {
    const waiting = this.unsaved.get(id);
    if (waiting === undefined) return;
    clearTimeout(waiting);
    this.unsaved.delete(id);
    void api.chatDraftSet(id, this.drafts.get(id) ?? "").catch(() => {});
  }

  reset() {
    this.close();
    this.awaited = null;
    for (const t of this.unsaved.values()) clearTimeout(t);
    this.unsaved.clear();
    this.received = [];
    this.spaces = [];
    this.spaceId = this.details = null;
    this.drafts.clear();
    this.pictures.clear();
  }

  close() {
    const id = this.id;
    this.id = this.at = this.thread = null;
    this.opening++;
    this.items = [];
    this.changed = [];
    this.picks = [];
    this.writers = [];
    this.members = null;
    if (id) void api.chatRoomClose(id).catch(() => {});
  }

  /** `at`: Fundstelle, bei der er beginnt. `thread`: nur dieser Thread. */
  async open(id: string, at: string | null = null, thread: string | null = null): Promise<void> {
    if (this.id === id && this.at === at && this.thread === thread) return;
    const n = ++this.opening;
    this.awaited = null;
    this.id = id;
    this.at = at;
    this.thread = thread;
    this.items = [];
    this.changed = [];
    this.picks = [];
    this.writers = [];
    this.members = null;
    this.error = "";
    // Einladungen haben noch keinen Verlauf.
    if (this.list.find((r) => r.id === id)?.invited) return;
    this.loading = true;
    try {
      const on = (c: api.ChatChange[]) => {
        if (this.opening === n) this.items = applyChanges(this.items, c);
      };
      await (thread ? api.chatThreadOpen(id, thread, on) : api.chatRoomOpen(id, at, on));
    } catch (e) {
      if (this.opening === n) this.error = api.errorText(e);
    } finally {
      if (this.opening === n) this.loading = false;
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

  /** Lädt die Mitglieder des geöffneten Raums einmal. */
  async loadMembers(): Promise<void> {
    const id = this.id;
    if (!id || this.members || this.asking) return;
    this.asking = true;
    const m = await api.chatMembers(id).catch(() => null);
    this.asking = false;
    if (this.id === id) this.members = m;
  }

  /** Auswahl per Dialog oder aus der Zwischenablage. */
  pick(f: (room: string) => Promise<api.ChatPick[]>): Promise<boolean> {
    return this.act(async (r) => {
      const l = await f(r);
      if (this.id === r) this.picks = [...this.picks, ...l];
    });
  }
  unpick(id: number) {
    this.picks = this.picks.filter((p) => p.id !== id);
    void api.chatPickRemove(id).catch(() => {});
  }

  async accept(): Promise<void> {
    const id = this.id;
    const space = this.room?.space;
    if (!(await this.act(api.chatInviteAccept)) || !id || this.id !== id) return;
    if (space) {
      this.close();
      return this.enter(id);
    }
    this.id = null;
    // Die Liste nennt den Raum womöglich noch als Einladung.
    this.received = this.received.map((r) => (r.id === id ? { ...r, invited: false, inviter: null } : r));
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
