// Spaces und Threads. Nur synthetische Daten.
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
}));

import * as api from "./api";
import Chat from "./Chat.svelte";
import { chat } from "./chatStore.svelte";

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
async function start() {
  render(Chat, { onmode: () => {} });
  await screen.findAllByTestId("chat-space");
  await screen.findAllByTestId("chat-raum");
}
const names = () => screen.queryAllByTestId("chat-raum").map((r) => r.querySelector(".name")!.textContent);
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

describe("Spaces", () => {
  it("zeigt nur die Räume des gewählten Space, auch aus enthaltenen", async () => {
    await start();
    const [verein] = screen.getAllByTestId("chat-space");
    expect(verein!.textContent).toContain("3");
    await fireEvent.click(verein!);
    expect(names()).toEqual(["Garten"]);
    await fireEvent.click(screen.getByText("Alle Chats", { selector: "button" }));
    expect(names()).toEqual(["Nachbarn", "Team", "Garten"]);
  });

  it("bietet Räume an, in denen ich noch nicht bin", async () => {
    await start();
    await fireEvent.click(screen.getAllByTestId("chat-space")[0]!);
    const more = await screen.findByTestId("space-weitere");
    expect(within(more).getAllByRole("listitem")).toHaveLength(1);
    await fireEvent.click(within(more).getByRole("button", { name: "Fest beitreten" }));
    expect(api.chatJoin).toHaveBeenCalledWith(`https://matrix.to/#/${id("fest")}`);
  });

  it("nimmt einen Raum in einen Space auf und nennt eine Ablehnung", async () => {
    await start();
    await fireEvent.click(screen.getByText("Team"));
    await fireEvent.click(await screen.findByTestId("chat-details-knopf"));
    const box = within(await screen.findByTestId("details-spaces"));
    vi.mocked(api.chatSpacePut).mockRejectedValueOnce("Das hat nicht geklappt.");
    await fireEvent.click(box.getByLabelText("Verein"));
    expect(api.chatSpacePut).toHaveBeenCalledWith(VEREIN.id, TEAM.id, true);
    await screen.findByText("Das hat nicht geklappt.");
  });

  it("wählt einen angenommenen Space, statt ihn als Raum zu öffnen", async () => {
    await start();
    await fireEvent.click(screen.getByText("Nachbarn"));
    await screen.findByText(/Ein Space fasst Räume zusammen/);
    await fireEvent.click(screen.getByText("Annehmen"));
    await waitFor(() => expect(api.chatInviteAccept).toHaveBeenCalled());
    onSpaces!([VEREIN, KURSE, space("neu", "Nachbarn", 0, [])]);
    await screen.findByRole("heading", { name: "Nachbarn" });
    expect(api.chatRoomOpen).not.toHaveBeenCalled();
  });

  it("verlässt einen Space erst nach Rückfrage", async () => {
    await start();
    await fireEvent.click(screen.getAllByTestId("chat-space")[0]!);
    await fireEvent.click(screen.getByTestId("space-details-knopf"));
    await fireEvent.click(await screen.findByTestId("details-verlassen"));
    expect(screen.queryByTestId("details-mitteilungen")).toBeNull();
    expect(api.chatLeave).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByTestId("details-ja"));
    expect(api.chatLeave).toHaveBeenCalledWith(VEREIN.id);
    await waitFor(() => expect(screen.queryByTestId("chat-details")).toBeNull());
  });
});

describe("Threads", () => {
  it("öffnet den Thread, sendet dort und führt zurück", async () => {
    await start();
    await fireEvent.click(screen.getByText("Garten"));
    await show(msg("1", "Wer gießt?", { replies: 2 }), msg("2", "Ich", { thread: "$1" }));
    expect(row("1").getByTestId("chat-thread").textContent).toContain("2 Antworten");
    expect(row("2").getByTestId("chat-thread").textContent).toContain("Aus einem Thread");
    await fireEvent.input(screen.getByTestId("chat-eingabe"), { target: { value: "Entwurf" } });
    vi.mocked(api.chatRoomRead).mockClear();
    onItems = undefined;
    await fireEvent.click(row("2").getByTestId("chat-thread"));
    await waitFor(() => expect(api.chatThreadOpen).toHaveBeenCalledWith(GARTEN.id, "$1", expect.any(Function)));
    await show(msg("1", "Wer gießt?", { replies: 2 }), msg("2", "Ich", { thread: "$1" }));
    expect(screen.queryByTestId("chat-thread")).toBeNull();
    const field = screen.getByTestId("chat-eingabe") as HTMLTextAreaElement;
    expect(field.value).toBe("");
    await fireEvent.input(field, { target: { value: "Danke" } });
    await fireEvent.keyDown(field, { key: "Enter" });
    await waitFor(() => expect(api.chatSend).toHaveBeenCalledWith(GARTEN.id, "Danke", null));
    // Gelesen gilt der Raum erst, wenn er selbst zu sehen war.
    expect(api.chatRoomRead).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByTestId("thread-zurueck"));
    await waitFor(() => expect((screen.getByTestId("chat-eingabe") as HTMLTextAreaElement).value).toBe("Entwurf"));
  });

  it("beginnt einen Thread an einer Nachricht", async () => {
    await start();
    await fireEvent.click(screen.getByText("Garten"));
    await show(msg("1", "Wer gießt?"));
    await fireEvent.click(row("1").getByTestId("nachricht-thread"));
    await waitFor(() => expect(api.chatThreadOpen).toHaveBeenCalledWith(GARTEN.id, "$1", expect.any(Function)));
  });
});
