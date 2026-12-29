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
  chatForward: vi.fn(async () => {}),
  chatOpenLink: vi.fn(async () => {}),
  chatContacts: vi.fn(async () => []),
  davListCollections: vi.fn(async () => [{ id: 7, kind: "addressbook", name: "Privat", enabled: true, readonly: false }]),
  davContacts: vi.fn(async () => []),
  davSaveContact: vi.fn(async () => ({ id: 1, outcome: "saved" })),
}));

import * as api from "./api";
import Chat from "./Chat.svelte";
import { messageMarkdown } from "./chatMarkdown";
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
  content: null,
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

describe("Formatierte Nachrichten", () => {
  const code = 'fn main() {\n    println!("`");\n}';
  const content: api.ChatNode[] = [
    { t: "p", c: ["Ein ", { t: "strong", c: ["fetter"] }, " Satz mit ", { t: "a", href: "https://example.org/x", n: 1, c: ["Link"] }] },
    { t: "pre", code, lang: "rust" },
    { t: "ul", c: [{ t: "li", c: ["eins", { t: "ol", start: 3, c: [{ t: "li", c: ["drei"] }] }] }, { t: "li", c: [{ t: "p", c: ["zwei"] }] }] },
  ];
  const markdown = "Ein **fetter** Satz mit [Link](https://example.org/x)\n\n```rust\n" + code + "\n```\n\n- eins\n  3. drei\n- zwei";
  let copied = "";

  beforeEach(() => {
    copied = "";
    document.execCommand = vi.fn(() => {
      copied = (document.activeElement as HTMLTextAreaElement).value;
      return true;
    });
  });
  const show = async () => {
    await open();
    await click(/Team/);
    await waitFor(() => expect(onItems).toBeTruthy());
    onItems!([{ op: "reset", items: [{ kind: "start", key: "s" }, msg("1", "roh", { content })] }]);
    await screen.findByText("fetter");
  };

  it("kopiert die Nachricht als Markdown und den Code unverändert", async () => {
    await show();
    expect(screen.getByTestId("chat-verlauf").querySelector("strong")!.textContent).toBe("fetter");
    await fireEvent.click(screen.getByTestId("nachricht-kopieren"));
    expect(copied).toBe(markdown);
    await fireEvent.click(screen.getByTestId("code-kopieren"));
    expect(copied).toBe(code);
  });

  it("Markdown für Zitat, Tabelle und Code mit Backticks", () => {
    const md = (c: api.ChatNode[]) => messageMarkdown({ text: "", content: c });
    expect(md([{ t: "blockquote", c: [{ t: "p", c: ["a", { t: "br" }, "b"] }] }, "c"])).toBe("> a\n> b\n\nc");
    const cell = (t: "th" | "td", x: string): api.ChatNode => ({ t, c: [x] });
    expect(
      md([{ t: "table", c: [{ t: "thead", c: [{ t: "tr", c: [cell("th", "A"), cell("th", "B")] }] }, { t: "tbody", c: [{ t: "tr", c: [cell("td", "1|2"), { t: "td" }] }] }] }]),
    ).toBe("| A | B |\n| --- | --- |\n| 1\\|2 |  |");
    // Ein Schrägstrich vor | darf die Maskierung nicht aufheben; andere bleiben.
    expect(md([{ t: "table", c: [{ t: "tr", c: [cell("td", "C:\\x\\|y")] }] }])).toBe("| C:\\x\\\\\\|y |\n| --- |");
    // Lange Folgen kosten nur lineare Zeit.
    const long = "\\".repeat(60_000);
    const start = performance.now();
    expect(md([{ t: "table", c: [{ t: "tr", c: [cell("td", long)] }] }])).toBe(`| ${long} |\n| --- |`);
    expect(performance.now() - start).toBeLessThan(500);
    expect(md([{ t: "code", c: ["a`b"] }, " ", { t: "a", href: "https://example.org/", n: 1, c: ["https://example.org"] }])).toBe("``a`b`` https://example.org");
    expect(md([{ t: "pre", code: "```" }])).toBe("````\n```\n````");
    expect(messageMarkdown({ text: "a  b\n", content: null })).toBe("a  b\n");
  });

  it("Link öffnet erst nach der Bestätigung mit sichtbarem Ziel", async () => {
    await show();
    await fireEvent.click(screen.getByTestId("chat-link"));
    expect(api.chatOpenLink).not.toHaveBeenCalled();
    expect(screen.getByText("https://example.org/x")).toBeTruthy();
    await click(/^Abbrechen/);
    expect(screen.queryByTestId("chat-link-ja")).toBeNull();
    await fireEvent.click(screen.getByTestId("chat-link"));
    await fireEvent.click(screen.getByTestId("chat-link-ja"));
    expect(api.chatOpenLink).toHaveBeenCalledWith(TEAM.id, "1", 1);
    expect(api.chatOpenLink).toHaveBeenCalledTimes(1);
  });
});

describe("Weiterleiten und Kontakte", () => {
  it("an Chat und Kontakt; warnt vor unverschlüsselten Zielen; Fehler bleiben ausgewählt", async () => {
    vi.mocked(api.chatContacts).mockResolvedValue([{ id: "@max:example.org", name: "Max Muster" }]);
    vi.mocked(api.chatForward).mockImplementation(async (_r, _k, to) => {
      if (to.startsWith("@")) throw "Der Chat mit dieser Person lässt sich nicht anlegen.";
    });
    await open([TEAM, room("!offen:example.org", "Offen", { encrypted: false }), EINLADUNG]);
    await click(/Team/);
    await waitFor(() => expect(onItems).toBeTruthy());
    onItems!([{ op: "reset", items: [msg("1", "Hallo")] }]);
    await fireEvent.click(await screen.findByTestId("nachricht-weiter"));
    const d = within(screen.getByTestId("weiterleiten"));
    expect(d.queryByText("Projekt")).toBeNull();
    expect(d.queryByText("Team")).toBeNull();
    await fireEvent.click(await d.findByRole("checkbox", { name: /Max Muster/ }));
    expect(d.queryByRole("status")).toBeNull();
    await fireEvent.click(d.getByRole("checkbox", { name: /Offen/ }));
    expect(d.getByRole("status").textContent).toContain("nicht verschlüsselt");
    await fireEvent.click(d.getByTestId("weiterleiten-ja"));
    expect((await d.findByRole("alert")).textContent).toContain("Max Muster");
    expect(vi.mocked(api.chatForward).mock.calls.map((c) => c[2])).toEqual(["!offen:example.org", "@max:example.org"]);
    expect((d.getByRole("checkbox", { name: /Offen/ }) as HTMLInputElement).checked).toBe(false);
  });

  it("speichert die Matrix-Adresse einer Person im Adressbuch", async () => {
    await openTeam();
    await fireEvent.click(screen.getByTestId("chat-absender"));
    expect(screen.getByTestId("chat-person").textContent).toContain(erika.id);
    await fireEvent.click(screen.getByTestId("person-speichern"));
    expect(((await screen.findByTestId("kontakt-matrix")) as HTMLInputElement).value).toBe(erika.id);
    await fireEvent.click(screen.getByTestId("kontakt-anlegen"));
    expect(api.davSaveContact).toHaveBeenCalledWith(7, null, expect.objectContaining({ given: "Erika", family: "Muster", chats: [erika.id] }));
  });
});
