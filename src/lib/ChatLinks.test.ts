// Verbindung von Chat, Kontakten, Kalender und Meetling. Nur synthetische Daten.
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

let onSpaces: ((l: api.ChatSpace[]) => void) | undefined;
let onItems: ((c: api.ChatChange[]) => void) | undefined;

vi.mock("./api", async (orig) => ({
  ...(await orig<typeof import("./api")>()),
  chatRooms: vi.fn(async () => [TEAM, GARTEN, EINLADUNG]),
  onChatRooms: vi.fn(async () => () => {}),
  chatSpaces: vi.fn(async () => [VEREIN, KURSE]),
  onChatSpaces: vi.fn(async (cb: (l: api.ChatSpace[]) => void) => {
    onSpaces = cb;
    return () => {};
  }),
  chatSpaceRooms: vi.fn(async () => [child("garten", "Garten", true), child("fest", "Fest", false), child("kurse", "Kurse", true, true)]),
  chatSpacePut: vi.fn(async () => {}),
  chatJoin: vi.fn(async () => "!fest:example.org"),
  chatLeave: vi.fn(async () => {}),
  chatInviteAccept: vi.fn(async () => {}),
  chatDetails: vi.fn(async (id: string) => ({ id, topic: "", address: null, public: false, count: 1, members: [], can: { invite: false, name: false, topic: false, pin: false }, mode: "default", pinned: [] })),
  onChatChanged: vi.fn(async () => () => {}),
  onChatSearch: vi.fn(async () => () => {}),
  onChatFiles: vi.fn(async () => () => {}),
  onChatTyping: vi.fn(async () => () => {}),
  chatSearchState: vi.fn(async () => null),
  chatRoomOpen: vi.fn(async (_r: string, _a: string | null, cb: (c: api.ChatChange[]) => void) => void (onItems = cb)),
  chatThreadOpen: vi.fn(async (_r: string, _t: string, cb: (c: api.ChatChange[]) => void) => void (onItems = cb)),
  chatRoomClose: vi.fn(async () => {}),
  chatRoomOlder: vi.fn(async () => true),
  chatRoomRead: vi.fn(async () => {}),
  chatMembers: vi.fn(async () => ({ me: "@ich:example.org", people: [], everyone: false, redact: false, pin: false })),
  chatDraft: vi.fn(async () => ""),
  chatDraftSet: vi.fn(async () => {}),
  chatDrop: vi.fn(async () => {}),
  chatTyping: vi.fn(async () => {}),
  chatSend: vi.fn(async () => {}),
  chatDirect: vi.fn(async () => "!team:example.org"),
  meetlingGet: vi.fn(async () => ({ url: "https://meet.example.org/", name: "Erika", window: true })),
  meetlingServers: vi.fn(async () => [{ id: "1", name: "Haupt" }]),
  meetlingCreate: vi.fn(async () => ({ url: "https://meet.example.org/r/1", editUrl: "https://meet.example.org/edit", text: "Teilnehmen und bearbeiten: https://meet.example.org/edit", invite: "Teilnehmen: https://meet.example.org/r/1", location: "Meetling" })),
  davListAccounts: vi.fn(async () => []),
  davListCollections: vi.fn(async () => [KALENDER]),
  davEvents: vi.fn(async () => []),
  onDavSync: vi.fn(async () => () => {}),
}));

import * as api from "./api";
import Calendar from "./Calendar.svelte";
import Chat from "./Chat.svelte";
import { chat } from "./chatStore.svelte";

const KALENDER: api.DavCollection = { id: 1, accountId: "d1", kind: "calendar", name: "Privat", color: null, enabled: true, count: 0, local: false, readonly: false };
const id = (s: string) => `!${s}:example.org`;
const room = (s: string, name: string, more: Partial<api.ChatRoom> = {}): api.ChatRoom => ({
  id: id(s),
  name,
  direct: false,
  encrypted: true,
  avatar: null,
  invited: false,
  space: false,
  inviter: null,
  unread: 0,
  mentioned: false,
  muted: false,
  favourite: false,
  last: null,
  time: 1_700_000_000_000,
  ...more,
});
const TEAM = room("team", "Team");
const GARTEN = room("garten", "Garten", { unread: 3 });
const EINLADUNG = room("neu", "Nachbarn", { invited: true, space: true });
const space = (s: string, name: string, depth: number, children: string[], rooms = children): api.ChatSpace => ({ id: id(s), name, avatar: null, depth, children: children.map(id), rooms: rooms.map(id), edit: true });
const VEREIN = space("verein", "Verein", 0, ["kurse"], ["kurse", "garten"]);
const KURSE = space("kurse", "Kurse", 1, ["garten"]);
const child = (s: string, name: string, joined: boolean, isSpace = false): api.ChatSpaceRoom => ({ id: id(s), address: `https://matrix.to/#/${id(s)}`, name, topic: "", members: 2, joined, space: isSpace });
const msg = (key: string, text: string, more: Partial<api.ChatMessage> = {}): api.ChatMessage => ({
  kind: "message",
  key,
  event: `$${key}`,
  sender: { id: "@erika:example.org", name: "Erika Muster", avatar: null },
  own: false,
  time: 1_700_000_000_000,
  text,
  content: null,
  file: null,
  style: "text",
  big: false,
  edited: false,
  reply: null,
  thread: null,
  replies: null,
  reactions: [],
  editable: false,
  delivery: "sent",
  error: null,
  seen: false,
  mentioned: false,
  warning: null,
  ...more,
});
async function start(more = {}) {
  render(Chat, { onmode: () => {}, ...more });
  await screen.findAllByTestId("chat-space");
  await screen.findAllByTestId("chat-raum");
}
const show = async (...items: api.ChatMessage[]) => {
  await waitFor(() => expect(onItems).toBeTruthy());
  onItems!([{ op: "reset", items }]);
  await screen.findByText(items[0]!.text);
};
const row = (key: string) => within(document.querySelector<HTMLElement>(`[data-key="${key}"]`)!);

beforeEach(() => {
  vi.clearAllMocks();
  onSpaces = onItems = undefined;
  chat.view = { enabled: true, account: true, connection: { state: "online" } };
});
afterEach(cleanup);

describe("Meetling-Konferenz", () => {
  const open = async () => {
    await start();
    await fireEvent.click(screen.getByText("Team"));
    await fireEvent.click(await screen.findByTestId("chat-konferenz"));
    const yes = await screen.findByTestId("konferenz-ja");
    await waitFor(() => expect((yes as HTMLButtonElement).disabled).toBe(false));
    return yes;
  };

  it("schickt die Einladung ohne Bearbeitungslink in den Raum", async () => {
    const yes = await open();
    expect(api.meetlingCreate).not.toHaveBeenCalled();
    await fireEvent.click(yes);
    await waitFor(() => expect(screen.queryByTestId("konferenz")).toBeNull());
    expect(api.meetlingCreate).toHaveBeenCalledWith("1");
    expect(vi.mocked(api.chatSend).mock.calls).toEqual([[TEAM.id, "Teilnehmen: https://meet.example.org/r/1"]]);
  });

  it("legt nach einem Fehler beim Senden keine zweite an", async () => {
    vi.mocked(api.chatSend).mockRejectedValueOnce("Nicht gesendet.");
    const yes = await open();
    await fireEvent.click(yes);
    expect(await screen.findByText(/Die Konferenz ist angelegt/)).toBeTruthy();
    await fireEvent.click(yes);
    await waitFor(() => expect(screen.queryByTestId("konferenz")).toBeNull());
    expect(api.meetlingCreate).toHaveBeenCalledTimes(1);
    expect(api.chatSend).toHaveBeenCalledTimes(2);
  });

  it("fragt bei mehreren Servern, welcher es sein soll", async () => {
    vi.mocked(api.meetlingServers).mockResolvedValueOnce([
      { id: "1", name: "Haupt" },
      { id: "2", name: "Zweit" },
    ]);
    await start();
    await fireEvent.click(screen.getByText("Team"));
    await fireEvent.click(await screen.findByTestId("chat-konferenz"));
    const wahl = (await screen.findByTestId("konferenz-server")) as HTMLSelectElement;
    const yes = screen.getByTestId("konferenz-ja") as HTMLButtonElement;
    expect(wahl.selectedOptions[0]!.textContent).toBe("Bitte wählen");
    expect(yes.disabled).toBe(true);
    await fireEvent.change(wahl, { target: { value: "2" } });
    await waitFor(() => expect(yes.disabled).toBe(false));
    await fireEvent.click(yes);
    await waitFor(() => expect(api.meetlingCreate).toHaveBeenCalledExactlyOnceWith("2"));
  });

  it("fehlt ohne Anmeldung bei Meetling", async () => {
    vi.mocked(api.meetlingGet).mockResolvedValueOnce({ url: null, name: null, window: true });
    await start();
    await fireEvent.click(screen.getByText("Team"));
    await screen.findByTestId("chat-details-knopf");
    expect(screen.queryByTestId("chat-konferenz")).toBeNull();
  });
});

describe("Termin aus einer Nachricht", () => {
  it("übergibt erste Zeile und Text", async () => {
    const onevent = vi.fn();
    await start({ onevent });
    await fireEvent.click(screen.getByText("Team"));
    await show(msg("b", "Hallo"), msg("a", "Probe am Freitag\nBitte alle kommen"));
    await fireEvent.click(row("a").getByTestId("nachricht-termin"));
    const d = onevent.mock.calls[0]![0];
    expect(d.title).toBe("Probe am Freitag");
    expect(d.note).toMatch(/^Probe am Freitag\nBitte alle kommen\n\nAus dem Chat: Erika Muster, Team, /);
  });

  it("füllt den neuen Termin aus, speichert aber nicht", async () => {
    render(Calendar, { onmode: () => {}, draft: { title: "Probe", note: "Bitte alle kommen" } });
    const box = await screen.findByRole("dialog");
    await waitFor(() => expect(within(box).getByDisplayValue("Probe")).toBeTruthy());
    expect(within(box).getByDisplayValue("Bitte alle kommen")).toBeTruthy();
  });

  it("nennt einen fehlenden Kalender", async () => {
    vi.mocked(api.davListCollections).mockResolvedValueOnce([{ ...KALENDER, readonly: true }]);
    render(Calendar, { onmode: () => {}, draft: { title: "Probe", note: "" } });
    expect(await screen.findByText(/keinen Kalender/)).toBeTruthy();
    expect(screen.queryByRole("dialog")).toBeNull();
  });
});

describe("Direktchat aus einem Kontakt", () => {
  it("öffnet den Raum", async () => {
    await start({ direct: { address: "@erika:example.org" } });
    expect(api.chatDirect).toHaveBeenCalledWith("@erika:example.org");
    await waitFor(() => expect(api.chatRoomOpen).toHaveBeenCalledWith(TEAM.id, null, expect.anything()));
  });
});
