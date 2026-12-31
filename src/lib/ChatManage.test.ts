// Räume anlegen, finden, wechseln und verwalten. Nur synthetische Daten.
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

let onRooms: ((l: api.ChatRoom[]) => void) | undefined;
let onItems: ((c: api.ChatChange[]) => void) | undefined;

vi.mock("./api", async (orig) => ({
  ...(await orig<typeof import("./api")>()),
  chatRooms: vi.fn(async () => [TEAM, INFO]),
  chatSpaces: vi.fn(async () => []),
  onChatSpaces: vi.fn(async () => () => {}),
  onChatRooms: vi.fn(async (cb: (l: api.ChatRoom[]) => void) => {
    onRooms = cb;
    return () => {};
  }),
  onChatChanged: vi.fn(async () => () => {}),
  onChatSearch: vi.fn(async () => () => {}),
  onChatFiles: vi.fn(async () => () => {}),
  onChatTyping: vi.fn(async () => () => {}),
  chatSearchState: vi.fn(async () => null),
  chatRoomOpen: vi.fn(async (_r: string, _a: string | null, cb: (c: api.ChatChange[]) => void) => void (onItems = cb)),
  chatRoomClose: vi.fn(async () => {}),
  chatRoomOlder: vi.fn(async () => true),
  chatRoomRead: vi.fn(async () => {}),
  chatMembers: vi.fn(async () => ({ me: ich.id, people: [erika], everyone: false, redact: true, pin: true })),
  chatDraft: vi.fn(async () => ""),
  chatDraftSet: vi.fn(async () => {}),
  chatDrop: vi.fn(async () => {}),
  chatTyping: vi.fn(async () => {}),
  chatDelete: vi.fn(async () => {}),
  chatContacts: vi.fn(async () => [{ id: "@erika:example.org", name: "Erika Muster" }]),
  chatDetails: vi.fn(async () => details()),
  chatCreate: vi.fn(async () => "!neu:example.org"),
  chatJoin: vi.fn(async () => "!neu:example.org"),
  chatDirect: vi.fn(async () => "!info:example.org"),
  chatPublic: vi.fn(async () => []),
  chatMode: vi.fn(async () => {}),
  chatPin: vi.fn(async () => {}),
  chatName: vi.fn(async () => {}),
  chatTopic: vi.fn(async () => {}),
  chatInvite: vi.fn(async () => {}),
  chatKick: vi.fn(async () => {}),
  chatBan: vi.fn(async () => {}),
  chatRole: vi.fn(async () => {}),
  chatLeave: vi.fn(async () => {}),
  chatAtTime: vi.fn(async () => "$alt"),
}));

import * as api from "./api";
import Chat from "./Chat.svelte";
import { chat } from "./chatStore.svelte";

const erika: api.ChatPerson = { id: "@erika:example.org", name: "Erika Muster", avatar: null };
const ich: api.ChatPerson = { id: "@ich:example.org", name: "Ich", avatar: null };
const room = (id: string, name: string, more: Partial<api.ChatRoom> = {}): api.ChatRoom => ({
  id: `!${id}:example.org`,
  name,
  direct: false,
  encrypted: true,
  avatar: null,
  invited: false,
  inviter: null,
  unread: 0,
  mentioned: false,
  muted: false,
  favourite: false,
  space: false,
  last: null,
  time: 1_700_000_000_000,
  ...more,
});
const TEAM = room("team", "Team");
const INFO = room("info", "Infos", { muted: true });
const member = (p: api.ChatPerson, more: Partial<api.ChatMember> = {}): api.ChatMember => ({
  ...p,
  role: "user",
  invited: false,
  banned: false,
  own: false,
  kick: true,
  ban: true,
  promote: true,
  ...more,
});
const details = (more: Partial<api.ChatDetails> = {}): api.ChatDetails => ({
  id: TEAM.id,
  topic: "Alles zum Team",
  address: "#team:example.org",
  public: false,
  count: 2,
  members: [member(ich, { own: true, role: "admin", kick: false, ban: false, promote: false }), member(erika)],
  can: { invite: true, name: true, topic: true, pin: true },
  mode: "default",
  pinned: [{ event: "$fest", sender: "Erika Muster", text: "Treffen um 10 Uhr" }],
  ...more,
});
const msg: api.ChatMessage = {
  kind: "message",
  key: "1",
  event: "$1",
  sender: erika,
  own: false,
  time: 1_700_000_000_000,
  text: "Hallo",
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
};

async function start() {
  render(Chat, { onmode: () => {} });
  await screen.findAllByTestId("chat-raum");
}
async function open(withDetails = true) {
  await start();
  await fireEvent.click(screen.getAllByTestId("chat-raum")[0]!);
  await waitFor(() => expect(onItems).toBeTruthy());
  onItems!([{ op: "reset", items: [{ kind: "start", key: "s" }, msg] }]);
  await screen.findByText("Hallo");
  if (!withDetails) return;
  await fireEvent.click(screen.getByTestId("chat-details-knopf"));
  await screen.findByTestId("details-mitglieder");
}
const opened = () => vi.mocked(api.chatRoomOpen).mock.calls.map((c) => [c[0], c[1]]);
const fill = (id: string, value: string) => fireEvent.input(screen.getByTestId(id), { target: { value } });

beforeEach(() => {
  vi.clearAllMocks();
  onRooms = onItems = undefined;
  chat.view = { enabled: true, account: true, connection: { state: "online" } };
});
afterEach(cleanup);

describe("Neuer Chat", () => {
  it("steht wie bei Mail in der ersten Spalte; ohne Konto fehlt er", async () => {
    await start();
    expect(within(screen.getByRole("complementary", { name: "Chat" })).getByTestId("chat-neu-knopf")).toBeTruthy();
    chat.view = { ...chat.view, account: false };
    await waitFor(() => expect(screen.queryByTestId("chat-neu-knopf")).toBeNull());
  });

  it("legt einen verschlüsselten Raum an und öffnet ihn, sobald er in der Liste steht", async () => {
    await start();
    await fireEvent.click(screen.getByTestId("chat-neu-knopf"));
    await fireEvent.click(screen.getByText("Neuer Raum"));
    expect((screen.getByTestId("neu-ja") as HTMLButtonElement).disabled).toBe(true);
    await fill("neu-name", "Planung");
    await fill("neu-einladen", "@erika:example.org, @max:example.org");
    await fireEvent.click(screen.getByTestId("neu-ja"));
    await waitFor(() => expect(screen.queryByTestId("chat-neu")).toBeNull());
    expect(api.chatCreate).toHaveBeenCalledWith({ name: "Planung", topic: "", public: false, encrypted: true, space: false, invite: ["@erika:example.org", "@max:example.org"] });
    expect(api.chatRoomOpen).not.toHaveBeenCalled();
    onRooms!([TEAM, room("neu", "Planung")]);
    await waitFor(() => expect(opened()).toEqual([["!neu:example.org", null]]));
  });

  it("schlägt bei öffentlichen Räumen keine Verschlüsselung vor und sagt, wer mitliest", async () => {
    await start();
    await fireEvent.click(screen.getByTestId("chat-neu-knopf"));
    await fireEvent.click(screen.getByText("Neuer Raum"));
    await fireEvent.click(screen.getByTestId("neu-oeffentlich"));
    expect(screen.getByText(/Der Homeserver kann alle Nachrichten in diesem Raum lesen/)).toBeTruthy();
  });

  it("öffnet den Direktchat mit einem Kontakt", async () => {
    await start();
    await fireEvent.click(screen.getByTestId("chat-neu-knopf"));
    await fireEvent.click(await screen.findByRole("button", { name: /Erika Muster/ }));
    await waitFor(() => expect(opened()).toEqual([[INFO.id, null]]));
    expect(api.chatDirect).toHaveBeenCalledWith("@erika:example.org");
  });

  it("tritt über eine Adresse direkt bei und zeigt Fehler im Dialog", async () => {
    await start();
    await fireEvent.click(screen.getByTestId("chat-neu-knopf"));
    await fireEvent.click(screen.getByText("Beitreten"));
    await fill("neu-suche", "#team:example.org");
    vi.mocked(api.chatJoin).mockRejectedValueOnce("Der Beitritt ist nicht möglich.");
    await fireEvent.click(screen.getByTestId("neu-ja"));
    expect((await screen.findByRole("alert")).textContent).toContain("Der Beitritt ist nicht möglich.");
    expect(api.chatPublic).not.toHaveBeenCalled();
  });

  it("sucht öffentliche Räume und zeigt fremde Angaben nur als Text", async () => {
    vi.mocked(api.chatPublic).mockResolvedValue([{ address: "#a:example.org", name: "<b>A</b>", topic: "Thema", members: 3, joined: null }]);
    await start();
    await fireEvent.click(screen.getByTestId("chat-neu-knopf"));
    await fireEvent.click(screen.getByText("Beitreten"));
    await fill("neu-suche", "team");
    await fireEvent.click(screen.getByTestId("neu-ja"));
    const list = await screen.findByRole("list", { name: "Öffentliche Räume" });
    expect(within(list).getByText("<b>A</b>")).toBeTruthy();
    await fireEvent.click(within(list).getByRole("button", { name: "Beitreten" }));
    await waitFor(() => expect(api.chatJoin).toHaveBeenCalledWith("#a:example.org"));
  });
});

describe("Schneller Wechsel", () => {
  it("Strg+K findet einen Raum, Enter öffnet ihn", async () => {
    await start();
    await fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const field = screen.getByRole("combobox");
    await fireEvent.input(field, { target: { value: "inf" } });
    expect(screen.getAllByRole("option")).toHaveLength(1);
    await fireEvent.keyDown(field, { key: "Enter" });
    await waitFor(() => expect(opened()).toEqual([[INFO.id, null]]));
    expect(screen.queryByTestId("chat-wechsel")).toBeNull();
  });

  it("öffnet nicht über einem anderen Dialog", async () => {
    await start();
    await fireEvent.click(screen.getByTestId("chat-neu-knopf"));
    await fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    expect(screen.queryByTestId("chat-wechsel")).toBeNull();
  });
});

describe("Details", () => {
  it("zeigt Thema, Mitglieder und stellt die Mitteilungen um", async () => {
    await open();
    expect(screen.getByText("Alles zum Team")).toBeTruthy();
    expect(screen.getByText("2 Mitglieder")).toBeTruthy();
    await fireEvent.change(screen.getByTestId("details-mitteilungen"), { target: { value: "mute" } });
    expect(api.chatMode).toHaveBeenCalledWith(TEAM.id, "mute");
    expect(screen.getAllByTitle("Stumm")).toHaveLength(1);
  });

  it("springt zur angehefteten Nachricht und zu einem Datum", async () => {
    await open();
    await fireEvent.click(screen.getByTitle("Zur Nachricht"));
    await waitFor(() => expect(opened().at(-1)).toEqual([TEAM.id, "$fest"]));
    await fill("details-datum", "2026-12-24");
    await fireEvent.click(screen.getByText("Zeigen"));
    await waitFor(() => expect(opened().at(-1)).toEqual([TEAM.id, "$alt"]));
    expect(api.chatAtTime).toHaveBeenCalledWith(TEAM.id, new Date(2026, 11, 24).getTime());
  });

  it("fragt vor Admin, Ausschluss und Verlassen nach", async () => {
    await open();
    await fireEvent.click(screen.getByTestId("mitglied-verwalten"));
    await fireEvent.change(screen.getByTestId("mitglied-rolle"), { target: { value: "admin" } });
    expect(api.chatRole).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByTestId("details-ja"));
    expect(api.chatRole).toHaveBeenCalledWith(TEAM.id, erika.id, "admin");
    await waitFor(() => expect((screen.getByTestId("details-verlassen") as HTMLButtonElement).disabled).toBe(false));
    await fireEvent.click(screen.getByText("Ausschließen …"));
    expect(api.chatBan).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByTestId("details-ja"));
    expect(api.chatBan).toHaveBeenCalledWith(TEAM.id, erika.id, true);
    await waitFor(() => expect((screen.getByTestId("details-verlassen") as HTMLButtonElement).disabled).toBe(false));
    await fireEvent.click(screen.getByTestId("details-verlassen"));
    expect(screen.getByTestId("details-rueckfrage").textContent).toContain("nur mit einer neuen Einladung");
    expect(api.chatLeave).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByTestId("details-ja"));
    expect(api.chatLeave).toHaveBeenCalledWith(TEAM.id);
  });

  it("bietet ohne Rechte nichts zum Verwalten an", async () => {
    const plain = { kick: false, ban: false, promote: false };
    vi.mocked(api.chatDetails).mockResolvedValue(details({ can: { invite: false, name: false, topic: false, pin: false }, members: [member(ich, { own: true, ...plain }), member(erika, plain)] }));
    await open();
    for (const id of ["mitglied-verwalten", "details-einladen", "details-bearbeiten"]) expect(screen.queryByTestId(id)).toBeNull();
    expect(screen.queryByTitle("Lösen")).toBeNull();
  });

  it("nennt einen Fehler und behält die Eingabe", async () => {
    vi.mocked(api.chatDetails).mockResolvedValue(details());
    await open();
    vi.mocked(api.chatInvite).mockRejectedValueOnce("Die Einladung ist fehlgeschlagen.");
    await fill("details-einladen", "@max:example.org");
    await fireEvent.click(screen.getByText("Einladen"));
    await screen.findByText("Die Einladung ist fehlgeschlagen.");
    expect((screen.getByTestId("details-einladen") as HTMLInputElement).value).toBe("@max:example.org");
  });
});

describe("Nachrichten verwalten", () => {
  it("heftet an und löscht fremde Nachrichten nur mit dem Recht dazu", async () => {
    await open(false);
    expect(screen.queryByTestId("nachricht-anheften")).toBeNull();
    expect(screen.queryByTestId("nachricht-loeschen")).toBeNull();
    await fireEvent.focusIn(screen.getByTestId("chat-verlauf"));
    await fireEvent.click(await screen.findByTestId("nachricht-anheften"));
    expect(api.chatPin).toHaveBeenCalledWith(TEAM.id, "$1", true);
    await fireEvent.click(screen.getByTestId("nachricht-loeschen"));
    await fireEvent.click(screen.getByTestId("nachricht-loeschen-ja"));
    expect(api.chatDelete).toHaveBeenCalledWith(TEAM.id, "1");
  });
});
