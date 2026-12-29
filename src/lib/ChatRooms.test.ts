// Chat: Raumliste, Einladungen, Verlauf, Senden, Emojis und Profilbilder.
// Nur synthetische Daten.
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

let onRooms: ((l: api.ChatRoom[]) => void) | undefined;
let onItems: ((c: api.ChatChange[]) => void) | undefined;

vi.mock("./api", async (orig) => ({
  ...(await orig<typeof import("./api")>()),
  chatRooms: vi.fn(),
  onChatRooms: vi.fn(async (cb: (l: api.ChatRoom[]) => void) => {
    onRooms = cb;
    return () => {};
  }),
  chatRoomOpen: vi.fn(),
  chatRoomClose: vi.fn(async () => {}),
  chatRoomOlder: vi.fn(async () => true),
  chatRoomRead: vi.fn(async () => {}),
  chatSend: vi.fn(async () => {}),
  chatSendRetry: vi.fn(async () => {}),
  chatSendDiscard: vi.fn(async () => {}),
  chatInviteAccept: vi.fn(async () => {}),
  chatInviteDecline: vi.fn(async () => {}),
  chatAvatar: vi.fn(),
}));

import * as api from "./api";
import Chat from "./Chat.svelte";
import { applyChanges } from "./chatRooms.svelte";
import { chat } from "./chatStore.svelte";

const erika: api.ChatPerson = { id: "@erika:example.org", name: "Erika Muster", avatar: null };
const room = (id: string, name: string, more: Partial<api.ChatRoom> = {}): api.ChatRoom => ({
  id,
  name,
  direct: false,
  encrypted: true,
  avatar: null,
  invited: false,
  inviter: null,
  unread: 0,
  mentioned: false,
  last: null,
  time: 1_700_000_000_000,
  ...more,
});
const msg = (key: string, text: string, more: Partial<api.ChatMessage> = {}): api.ChatMessage => ({
  kind: "message",
  key,
  sender: erika,
  own: false,
  time: 1_700_000_000_000,
  text,
  style: "text",
  big: false,
  edited: false,
  reply: null,
  delivery: "sent",
  error: null,
  seen: false,
  warning: null,
  ...more,
});
const TEAM = room("!team:example.org", "Team", { unread: 3, last: { sender: "Erika", own: false, text: "Bis gleich", unsent: false } });
const DIREKT = room("!direkt:example.org", "Erika Muster", { direct: true });
const EINLADUNG = room("!neu:example.org", "Projekt", { invited: true, inviter: erika });

async function open(list = [TEAM, DIREKT, EINLADUNG]) {
  vi.mocked(api.chatRooms).mockResolvedValue(list);
  render(Chat, { onmode: () => {} });
  await screen.findAllByTestId("chat-raum");
}
const click = (name: RegExp) => fireEvent.click(screen.getByRole("button", { name }));
const names = () => screen.getAllByTestId("chat-raum").map((r) => r.querySelector(".name")!.textContent);
const eingabe = () => screen.getByTestId("chat-eingabe") as HTMLTextAreaElement;

async function openTeam(items: api.ChatItem[] = [{ kind: "start", key: "s" }, msg("1", "Hallo")]) {
  await open();
  await click(/Team/);
  await waitFor(() => expect(onItems).toBeTruthy());
  onItems!([{ op: "reset", items }]);
  await tickFor(items);
}
const tickFor = async (items: api.ChatItem[]) => {
  const m = items.find((i) => i.kind === "message");
  if (m) await screen.findByText(m.text);
};

beforeEach(() => {
  vi.clearAllMocks();
  onRooms = onItems = undefined;
  chat.view = { enabled: true, account: true, connection: { state: "online" } };
  vi.mocked(api.chatRoomOpen).mockImplementation(async (_, cb) => void (onItems = cb));
  vi.spyOn(document, "hasFocus").mockReturnValue(true);
});
afterEach(cleanup);

it("Änderungen gelten der Reihe nach", () => {
  const [a, b, c] = [msg("a", "a"), msg("b", "b"), msg("c", "c")] as const;
  expect(
    applyChanges([a], [
      { op: "splice", at: 1, remove: 0, items: [c] },
      { op: "splice", at: 1, remove: 0, items: [b] },
      { op: "splice", at: 0, remove: 1, items: [] },
    ]),
  ).toEqual([b, c]);
  expect(applyChanges([a], [{ op: "reset", items: [b] }])).toEqual([b]);
});

describe("Raumliste", () => {
  it("zeigt Vorschau, Schloss und Zähler; Filter nach Art und Namen", async () => {
    await open();
    const team = screen.getByRole("button", { name: /Team/ });
    expect(team.textContent).toContain("Bis gleich");
    expect(within(team).getByText("verschlüsselt")).toBeTruthy();
    expect(team.querySelector(".badge")!.textContent).toContain("3");
    expect(names()).toEqual(["Projekt", "Team", "Erika Muster"]);
    await click(/^Gruppen/);
    expect(names()).toEqual(["Projekt", "Team"]);
    await click(/^Ungelesen/);
    expect(names()).toEqual(["Projekt", "Team"]);
    await click(/^Alle$/);
    await fireEvent.input(screen.getByPlaceholderText("Raum"), { target: { value: "erika" } });
    expect(names()).toEqual(["Erika Muster"]);
  });

  it("Einladung: erst nach dem Annehmen öffnet sich der Verlauf", async () => {
    await open();
    await click(/Projekt/);
    expect(screen.getByText(/lädt dich ein/).textContent).toContain("Erika Muster");
    expect(screen.getByText(/lädt dich ein/).textContent).toContain(erika.id);
    expect(api.chatRoomOpen).not.toHaveBeenCalled();
    await click(/^Annehmen/);
    await waitFor(() => expect(api.chatRoomOpen).toHaveBeenCalledWith(EINLADUNG.id, expect.any(Function)));
    expect(api.chatInviteAccept).toHaveBeenCalledWith(EINLADUNG.id);
  });

  it("Einladung ablehnen; ein Fehler bleibt sichtbar", async () => {
    vi.mocked(api.chatInviteDecline).mockRejectedValueOnce("Der Matrix-Server ist nicht erreichbar.");
    await open();
    await click(/Projekt/);
    await click(/^Ablehnen/);
    expect((await screen.findByRole("alert")).textContent).toContain("nicht erreichbar");
    await click(/^Ablehnen/);
    expect(await screen.findByText("Wähle links einen Raum.")).toBeTruthy();
  });

  it("verschwindet der Raum, schließt sich der Verlauf", async () => {
    await openTeam();
    onRooms!([DIREKT]);
    expect(await screen.findByText("Wähle links einen Raum.")).toBeTruthy();
    expect(screen.queryByText("Hallo")).toBeNull();
    expect(api.chatRoomClose).toHaveBeenCalledWith(TEAM.id);
  });
});

describe("Verlauf", () => {
  it("fremder Text bleibt Text", async () => {
    const html = "<img src=x onerror=alert(1)><b>fett</b>";
    await openTeam([{ kind: "start", key: "s" }, msg("1", html)]);
    const log = screen.getByTestId("chat-verlauf");
    expect(log.textContent).toContain(html);
    expect(log.querySelector("img, b")).toBeNull();
  });

  it("lädt Älteres, bis der Anfang erreicht ist", async () => {
    vi.mocked(api.chatRoomOlder).mockResolvedValueOnce(false);
    await openTeam([msg("1", "Hallo")]);
    await waitFor(() => expect(api.chatRoomOlder).toHaveBeenCalledTimes(2));
    await new Promise((r) => setTimeout(r, 20));
    expect(api.chatRoomOlder).toHaveBeenCalledTimes(2);
  });

  it("gelesen nur mit Fenster im Vordergrund", async () => {
    vi.mocked(document.hasFocus).mockReturnValue(false);
    await openTeam();
    expect(api.chatRoomRead).not.toHaveBeenCalled();
    vi.mocked(document.hasFocus).mockReturnValue(true);
    await fireEvent.focus(window);
    expect(api.chatRoomRead).toHaveBeenCalledWith(TEAM.id);
  });

  it("nicht gesendet: Grund, erneut senden oder verwerfen", async () => {
    await openTeam([{ kind: "start", key: "s" }, msg("1", "Eilt", { own: true, delivery: "failed", error: "Dieses Gerät ist noch nicht bestätigt." })]);
    expect(screen.getByRole("alert").textContent).toContain("noch nicht bestätigt");
    await click(/Erneut senden/);
    expect(api.chatSendRetry).toHaveBeenCalledWith(TEAM.id, "1");
    await click(/Verwerfen/);
    expect(api.chatSendDiscard).toHaveBeenCalledWith(TEAM.id, "1");
  });
});

describe("Eingabe", () => {
  it("Enter sendet, Umschalt + Enter und Zeichenauswahl nicht", async () => {
    await openTeam();
    await fireEvent.input(eingabe(), { target: { value: "Guten Tag" } });
    await fireEvent.keyDown(eingabe(), { key: "Enter", shiftKey: true });
    await fireEvent.keyDown(eingabe(), { key: "Enter", isComposing: true });
    expect(api.chatSend).not.toHaveBeenCalled();
    await fireEvent.keyDown(eingabe(), { key: "Enter" });
    expect(api.chatSend).toHaveBeenCalledWith(TEAM.id, "Guten Tag");
    await waitFor(() => expect(eingabe().value).toBe(""));
  });

  it("schlägt das Senden fehl, bleibt der Text; je Raum ein Entwurf", async () => {
    vi.mocked(api.chatSend).mockRejectedValueOnce("Der Tresor ist gesperrt.");
    await openTeam();
    await fireEvent.input(eingabe(), { target: { value: "Entwurf" } });
    await fireEvent.keyDown(eingabe(), { key: "Enter" });
    expect((await screen.findByRole("alert")).textContent).toContain("gesperrt");
    expect(eingabe().value).toBe("Entwurf");
    await fireEvent.click(screen.getAllByTestId("chat-raum").find((r) => r.textContent!.includes("Erika Muster") && !r.textContent!.includes("Projekt"))!);
    await waitFor(() => expect(eingabe().value).toBe(""));
    await fireEvent.click(screen.getAllByTestId("chat-raum").find((r) => r.textContent!.includes("Team"))!);
    await waitFor(() => expect(eingabe().value).toBe("Entwurf"));
  });

  it("Emoji mit deutschem Namen suchen und an der Schreibmarke einfügen", async () => {
    await openTeam();
    await fireEvent.input(eingabe(), { target: { value: "Hallo Welt" } });
    eingabe().setSelectionRange(5, 5);
    await fireEvent.click(screen.getByTestId("emoji"));
    const suche = await screen.findByPlaceholderText("Emoji suchen");
    await screen.findByRole("button", { name: "Smileys und Emotionen" });
    await fireEvent.input(suche, { target: { value: "daumen hoch" } });
    await fireEvent.click(await screen.findByRole("button", { name: "Daumen hoch" }));
    expect(eingabe().value).toBe("Hallo👍 Welt");
    expect(screen.queryByTestId("emoji-auswahl")).toBeNull();
    await fireEvent.click(screen.getByTestId("emoji"));
    await fireEvent.keyDown(screen.getByTestId("emoji-auswahl"), { key: "Escape" });
    expect(screen.queryByTestId("emoji-auswahl")).toBeNull();
  });
});

describe("Profilbild", () => {
  it("wird je Bild einmal geladen; ohne Bild stehen Initialen da", async () => {
    vi.mocked(api.chatAvatar).mockRejectedValue("Bild nicht lesbar");
    const avatar = "mxc://example.org/a";
    await open([{ ...TEAM, avatar }, { ...DIREKT, avatar }]);
    await waitFor(() => expect(api.chatAvatar).toHaveBeenCalledWith(avatar));
    expect(api.chatAvatar).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("button", { name: /Erika Muster/ }).querySelector(".av")!.textContent).toContain("EM");
  });
});
