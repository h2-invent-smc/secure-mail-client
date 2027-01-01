// Chat: Raumliste, Einladungen, Verlauf, Senden, Emojis und Profilbilder.
// Nur synthetische Daten.
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { tick } from "svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

let onRooms: ((l: api.ChatRoom[]) => void) | undefined;
let onItems: ((c: api.ChatChange[]) => void) | undefined;

let onChanged: ((v: api.ChatChanged) => void) | undefined;
let onSearch: ((v: api.ChatSearchView) => void) | undefined;
const view = (more: Partial<api.ChatSearchView["progress"]> = {}): api.ChatSearchView => ({
  settings: { range: "6", limit: "2", paused: false },
  progress: { since: Date.UTC(2026, 9, 5, 12), complete: false, full: false, over: false, tight: false, used: 5e6, unreadable: 0, ...more },
});

vi.mock("./api", async (orig) => ({
  ...(await orig<typeof import("./api")>()),
  chatRooms: vi.fn(),
  chatSpaces: vi.fn(async () => []),
  onChatSpaces: vi.fn(async () => () => {}),
  onChatRooms: vi.fn(async (cb: (l: api.ChatRoom[]) => void) => {
    onRooms = cb;
    return () => {};
  }),
  onChatChanged: vi.fn(async (cb: (v: api.ChatChanged) => void) => {
    onChanged = cb;
    return () => {};
  }),
  chatKnown: vi.fn(async () => "seen"),
  chatKnownAccept: vi.fn(async () => {}),
  chatCompareStart: vi.fn(async () => {}),
  chatRoomOpen: vi.fn(),
  chatRoomClose: vi.fn(async () => {}),
  chatRoomOlder: vi.fn(async () => true),
  chatRoomNewer: vi.fn(async () => true),
  chatSearch: vi.fn(async () => []),
  chatSearchState: vi.fn(async () => view()),
  chatSearchSet: vi.fn(async (settings: api.ChatSearchSettings) => ({ ...view(), settings })),
  onChatSearch: vi.fn(async (cb: (v: api.ChatSearchView) => void) => {
    onSearch = cb;
    return () => {};
  }),
  chatRoomRead: vi.fn(async () => {}),
  chatFavourite: vi.fn(async () => {}),
  chatSend: vi.fn(async () => {}),
  chatSendRetry: vi.fn(async () => {}),
  chatSendDiscard: vi.fn(async () => {}),
  chatInviteAccept: vi.fn(async () => {}),
  chatInviteDecline: vi.fn(async () => {}),
  chatAvatar: vi.fn(),
  chatForward: vi.fn(async () => {}),
  chatOpenLink: vi.fn(async () => {}),
  chatContacts: vi.fn(async () => []),
  chatMembers: vi.fn(async () => ({ me: "@ich:example.org", people: [], everyone: false, redact: false, pin: false })),
  onChatTyping: vi.fn(async () => () => {}),
  chatTyping: vi.fn(async () => {}),
  chatDrop: vi.fn(async () => {}),
  onChatFiles: vi.fn(async () => () => {}),
  chatDraft: vi.fn(async () => ""),
  chatDraftSet: vi.fn(async () => {}),
  chatReport: vi.fn(async () => {}),
  chatBlocked: vi.fn(async () => []),
  chatBlock: vi.fn(async () => {}),
  davListCollections: vi.fn(async () => [{ id: 7, kind: "addressbook", name: "Privat", enabled: true, readonly: false }]),
  davContacts: vi.fn(async () => []),
  davSaveContact: vi.fn(async () => ({ id: 1, outcome: "saved" })),
}));

import * as api from "./api";
import { chatReads } from "./chatReads.svelte";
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
  muted: false,
  favourite: false,
  space: false,
  last: null,
  time: 1_700_000_000_000,
  ...more,
});
const msg = (key: string, text: string, more: Partial<api.ChatMessage> = {}): api.ChatMessage => ({
  kind: "message",
  key,
  event: `$${key}`,
  sender: erika,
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
  chatReads.clear();
  vi.clearAllMocks();
  onRooms = onItems = undefined;
  chat.view = { enabled: true, account: true, connection: { state: "online" } };
  vi.mocked(api.chatRoomOpen).mockImplementation(async (_, _at, cb) => void (onItems = cb));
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
    await fireEvent.input(screen.getByPlaceholderText("Suchen"), { target: { value: "erika" } });
    expect(names()).toEqual(["Erika Muster"]);
  });

  it("Einladung: erst nach dem Annehmen öffnet sich der Verlauf", async () => {
    await open();
    await click(/Projekt/);
    expect(screen.getByText(/lädt dich ein/).textContent).toContain("Erika Muster");
    expect(screen.getByText(/lädt dich ein/).textContent).toContain(erika.id);
    expect(api.chatRoomOpen).not.toHaveBeenCalled();
    await click(/^Annehmen/);
    await waitFor(() => expect(api.chatRoomOpen).toHaveBeenCalledWith(EINLADUNG.id, null, expect.any(Function)));
    expect(api.chatInviteAccept).toHaveBeenCalledWith(EINLADUNG.id);
  });

  it("Einladung ablehnen; ein Fehler bleibt sichtbar", async () => {
    vi.mocked(api.chatInviteDecline).mockRejectedValueOnce("Der Matrix-Server ist nicht erreichbar.");
    await open();
    await click(/Projekt/);
    await click(/^Ablehnen$/);
    expect((await screen.findByRole("alert")).textContent).toContain("nicht erreichbar");
    await click(/^Ablehnen$/);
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

  it("lädt Älteres auch, wenn der Verlauf vor dem Ende des Öffnens da ist", async () => {
    let opened!: () => void;
    vi.mocked(api.chatRoomOpen).mockImplementation((_, _at, cb) => ((onItems = cb), new Promise<void>((r) => (opened = r))));
    await openTeam([msg("1", "Hallo")]);
    await new Promise((r) => setTimeout(r, 20));
    expect(api.chatRoomOlder).not.toHaveBeenCalled();
    opened();
    await waitFor(() => expect(api.chatRoomOlder).toHaveBeenCalledTimes(1));
  });

  it("lädt nach einer Lücke wieder Älteres", async () => {
    await openTeam([msg("1", "Hallo")]);
    await waitFor(() => expect(api.chatRoomOlder).toHaveBeenCalledTimes(1));
    onItems!([{ op: "reset", items: [{ kind: "start", key: "s" }, msg("1", "Hallo")] }]);
    await new Promise((r) => setTimeout(r, 20));
    expect(api.chatRoomOlder).toHaveBeenCalledTimes(1);
    onItems!([{ op: "reset", items: [msg("9", "Nach der Lücke")] }]);
    await waitFor(() => expect(api.chatRoomOlder).toHaveBeenCalledTimes(2));
  });

  it("gelesen nur mit Fenster im Vordergrund", async () => {
    vi.mocked(document.hasFocus).mockReturnValue(false);
    await openTeam();
    expect(api.chatRoomRead).not.toHaveBeenCalled();
    vi.mocked(document.hasFocus).mockReturnValue(true);
    await fireEvent.focus(window);
    expect(api.chatRoomRead).toHaveBeenCalledWith(TEAM.id);
    // Die Raumliste wartet nicht auf den nächsten Abgleich.
    await waitFor(() => expect(screen.getByRole("list", { name: "Räume" }).querySelector(".badge")).toBeNull());
  });

  it("Lesemarke abgelehnt: der Raum bleibt ungelesen", async () => {
    vi.mocked(api.chatRoomRead).mockRejectedValueOnce("Der Matrix-Server ist nicht erreichbar.");
    await openTeam();
    await waitFor(() => expect(api.chatRoomRead).toHaveBeenCalled());
    await new Promise((r) => setTimeout(r, 20));
    expect(screen.getByRole("list", { name: "Räume" }).querySelector(".badge")?.textContent).toContain("3");
    expect(api.chatRoomRead).toHaveBeenCalledTimes(1);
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
    expect(api.chatSend).toHaveBeenCalledWith(TEAM.id, "Guten Tag", null);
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

describe("Favoriten", () => {
  it("zeigt Räume und Direktchats mit Stern unter einem eigenen Punkt", async () => {
    await open([{ ...TEAM, favourite: true }, { ...DIREKT, favourite: true }, room("!info:example.org", "Infos"), EINLADUNG]);
    const item = screen.getByTestId("chat-favoriten");
    expect(item.previousElementSibling!.textContent).toContain("Alle Chats");
    expect(item.querySelector(".n")!.textContent).toBe("3");
    await fireEvent.click(item);
    expect(names()).toEqual(["Team", "Erika Muster"]);
    expect(item.getAttribute("aria-current")).toBe("true");
    expect(screen.getByRole("heading", { name: "Favoriten" })).toBeTruthy();
    expect(screen.getByText("2 Räume")).toBeTruthy();
  });

  it("erklärt ohne Favoriten, wie man sie anlegt", async () => {
    await open([TEAM]);
    await fireEvent.click(screen.getByTestId("chat-favoriten"));
    expect(screen.getByText(/Noch keine Favoriten/)).toBeTruthy();
  });

  it("nimmt den geöffneten Raum auf und wieder heraus", async () => {
    await openTeam();
    await click(/Zu Favoriten hinzufügen/);
    expect(api.chatFavourite).toHaveBeenLastCalledWith(TEAM.id, true);
    onRooms!([{ ...TEAM, favourite: true }]);
    await fireEvent.click(await screen.findByRole("button", { name: "Aus Favoriten entfernen" }));
    expect(api.chatFavourite).toHaveBeenLastCalledWith(TEAM.id, false);
  });
});

describe("Scrollen", () => {
  it("zieht nach wenigen Pixeln nach oben nicht wieder ans Ende", async () => {
    await openTeam();
    const el = screen.getByTestId("chat-verlauf");
    let top = 900;
    let height = 1000;
    Object.defineProperties(el, {
      clientHeight: { get: () => 100 },
      scrollHeight: { get: () => height },
      scrollTop: { get: () => top, set: (v: number) => (top = Math.min(v, height - 100)) },
    });
    const change = async (n: number) => {
      height += 10;
      onItems!([{ op: "splice", at: 1, remove: 1, items: [msg("1", `Stand ${n}`)] }]);
      await screen.findByText(`Stand ${n}`);
      await tick();
    };
    await fireEvent.scroll(el);
    await change(1);
    expect(top).toBe(910);

    top = 890;
    await fireEvent.scroll(el);
    await change(2);
    expect(top).toBe(890);
    // Auch wenn die Änderung vor dem Scroll-Ereignis kommt.
    top = 880;
    await change(3);
    expect(top).toBe(880);

    // Wieder ganz unten folgt der Verlauf neuen Nachrichten.
    top = height - 100;
    await fireEvent.scroll(el);
    await change(4);
    expect(top).toBe(940);
  });
});

describe("Erwähnungen und Entwürfe", () => {
  const max = { id: "@max:example.org", name: "Max Muster", avatar: null };
  const zwei = { id: "@max2:example.org", name: "Max (@max2:example.org)", avatar: null };
  async function type(value: string) {
    const f = eingabe();
    f.value = value;
    f.setSelectionRange(value.length, value.length);
    await fireEvent.input(f);
  }

  it("schlägt Personen vor; mehrdeutige Namen fügen die Adresse ein", async () => {
    vi.mocked(api.chatMembers).mockResolvedValue({ me: "@ich:example.org", people: [max, zwei], everyone: true, redact: false, pin: false });
    await openTeam();
    await type("a@ma");
    expect(api.chatMembers).not.toHaveBeenCalled();
    await type("Hallo @ma");
    const list = await screen.findByRole("listbox");
    expect(within(list).getAllByRole("option")).toHaveLength(2);
    expect(eingabe().getAttribute("aria-activedescendant")).toBe("erwaehnung-0");
    await fireEvent.keyDown(eingabe(), { key: "Enter" });
    expect(eingabe().value).toBe("Hallo @Max Muster ");
    expect(api.chatSend).not.toHaveBeenCalled();
    await waitFor(() => expect(screen.queryByRole("listbox")).toBeNull());

    await type("@max");
    await screen.findByRole("listbox");
    await fireEvent.keyDown(eingabe(), { key: "ArrowDown" });
    await fireEvent.keyDown(eingabe(), { key: "Tab" });
    expect(eingabe().value).toBe("@max2:example.org ");

    // Esc schließt nur die Vorschläge; danach sendet Enter wieder.
    await type("@roo");
    expect((await screen.findByRole("option")).textContent).toContain("alle im Raum");
    await fireEvent.keyDown(eingabe(), { key: "Escape" });
    expect(screen.queryByRole("listbox")).toBeNull();
    await fireEvent.keyDown(eingabe(), { key: "Enter" });
    expect(api.chatSend).toHaveBeenCalledWith(TEAM.id, "@roo", null);
  });

  it("Erwähnung im Verlauf ist kein Link; Filter zeigt Räume mit Erwähnung", async () => {
    await openTeam([{ kind: "start", key: "s" }]);
    onItems!([{ op: "splice", at: 1, remove: 0, items: [msg("1", "x", { mentioned: true, content: [{ t: "mention", id: "@ich:example.org", c: ["Ich"] }, " schau"] })] }]);
    const m = await screen.findByTitle("@ich:example.org");
    expect(m.textContent).toBe("Ich");
    expect(screen.queryByTestId("chat-link")).toBeNull();
    expect(screen.getByText("Du wurdest erwähnt")).toBeTruthy();
    onRooms!([TEAM, room("!a:example.org", "Andere"), room("!e:example.org", "Erwähnt", { mentioned: true })]);
    await fireEvent.click(screen.getByTestId("chat-erwaehnungen"));
    expect(names()).toEqual(["Team", "Erwähnt"]);
  });

  it("Entwurf kommt aus dem Tresor und wird beim Verlassen sofort gespeichert", async () => {
    vi.mocked(api.chatDraft).mockResolvedValueOnce("halb fert");
    await openTeam();
    await waitFor(() => expect(eingabe().value).toBe("halb fert"));
    expect(api.chatDraftSet).not.toHaveBeenCalled();
    await type("halb fertig");
    await fireEvent.click(screen.getAllByTestId("chat-raum")[2]!);
    await waitFor(() => expect(api.chatDraftSet).toHaveBeenCalledWith(TEAM.id, "halb fertig"));
    expect(api.chatDraftSet).toHaveBeenCalledTimes(1);
  });

  it("Senden löscht den Entwurf", async () => {
    await openTeam();
    await type("weg damit");
    await fireEvent.keyDown(eingabe(), { key: "Enter" });
    await waitFor(() => expect(eingabe().value).toBe(""));
    await fireEvent.click(screen.getAllByTestId("chat-raum")[2]!);
    await waitFor(() => expect(api.chatDraftSet).toHaveBeenLastCalledWith(TEAM.id, ""));
  });
});

describe("Ungelesen, melden, blockieren", () => {
  it("Sprung lädt nach, bis die Marke da ist", async () => {
    let pages = 0;
    vi.mocked(api.chatRoomOlder).mockImplementation(async () => {
      if (++pages === 3) onItems!([{ op: "splice", at: 0, remove: 0, items: [msg("0", "Alt"), { kind: "unread", key: "u" }] }]);
      // Ohne Layout steht der Verlauf hier immer oben und lädt bis zum Anfang.
      return pages > 4;
    });
    await openTeam([msg("1", "Hallo")]);
    await fireEvent.click(await screen.findByTestId("chat-sprung"));
    await waitFor(() => expect(screen.queryByTestId("chat-sprung")).toBeNull());
    expect(screen.getByText("Neu")).toBeTruthy();
  });

  it("meldet eine Nachricht nur einmal, auch wenn das Blockieren scheitert", async () => {
    vi.mocked(api.chatBlock).mockRejectedValueOnce("Keine Verbindung.");
    await openTeam();
    await fireEvent.click(screen.getByTestId("nachricht-melden"));
    const d = within(screen.getByTestId("melden"));
    // Esc wirkt nur mit dem Fokus im Dialog.
    expect(document.activeElement).toBe(d.getByRole("textbox"));
    await fireEvent.input(d.getByRole("textbox"), { target: { value: "Spam" } });
    await fireEvent.click(d.getByRole("checkbox"));
    await fireEvent.click(d.getByTestId("melden-ja"));
    expect((await d.findByRole("alert")).textContent).toContain("Gemeldet, aber nicht blockiert");
    await fireEvent.click(d.getByTestId("melden-ja"));
    await waitFor(() => expect(screen.queryByTestId("melden")).toBeNull());
    expect(api.chatReport).toHaveBeenCalledTimes(1);
    expect(api.chatReport).toHaveBeenCalledWith(TEAM.id, "1", "Spam");
    expect(api.chatBlock).toHaveBeenLastCalledWith(erika.id, true);
  });

  it("blockiert erst nach Rückfrage und hebt es wieder auf", async () => {
    await openTeam();
    await fireEvent.click(screen.getByTestId("chat-absender"));
    await fireEvent.click(await screen.findByTestId("person-blockieren"));
    expect(api.chatBlock).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByTestId("person-blockieren-ja"));
    await fireEvent.click(await screen.findByTestId("person-freigeben"));
    expect(vi.mocked(api.chatBlock).mock.calls).toEqual([[erika.id, true], [erika.id, false]]);
  });

  it("nennt, ob die Person bestätigt ist, und startet den Vergleich", async () => {
    await openTeam();
    await fireEvent.click(screen.getByTestId("chat-absender"));
    await waitFor(() => expect(screen.getByTestId("person-vertrauen").textContent).toContain("Nicht bestätigt"));
    await fireEvent.click(screen.getByTestId("person-vergleichen"));
    await waitFor(() => expect(screen.queryByTestId("chat-person")).toBeNull());
    expect(api.chatCompareStart).toHaveBeenCalledWith(erika.id);
  });

  it("warnt im Raum vor einer neuen Identität, bis sie geklärt ist", async () => {
    await openTeam();
    onChanged!({ room: "!anderer:example.org", people: [[erika, "broken"]] });
    expect(screen.queryByTestId("chat-identitaet")).toBeNull();
    onChanged!({ room: TEAM.id, people: [[erika, "broken"]] });
    const w = await screen.findByTestId("chat-identitaet");
    expect(w.textContent).toContain("Erika Muster");
    await fireEvent.click(screen.getByTestId("identitaet-vergleichen"));
    expect(api.chatCompareStart).toHaveBeenCalledWith(erika.id);
    await fireEvent.click(screen.getByTestId("identitaet-annehmen"));
    expect(api.chatKnownAccept).toHaveBeenCalledWith(erika.id);
    onChanged!({ room: TEAM.id, people: [] });
    await waitFor(() => expect(screen.queryByTestId("chat-identitaet")).toBeNull());
  });

  it("Einladung ablehnen und blockieren", async () => {
    await open();
    await click(/Projekt/);
    await click(/^Ablehnen und blockieren/);
    await waitFor(() => expect(api.chatInviteDecline).toHaveBeenCalledWith(EINLADUNG.id));
    expect(api.chatBlock).toHaveBeenCalledWith(erika.id, true);
  });
});

describe("Suche in Nachrichten", () => {
  const ben: api.ChatPerson = { id: "@ben:example.org", name: "Ben Beispiel", avatar: null };
  const hit = (event: string, sender = erika): api.ChatHit => ({
    event,
    room: TEAM.id,
    sender,
    time: 1_700_000_000_000,
    parts: [
      ["Der ", false],
      ["Entwurf", true],
      [" <b>liegt</b> bereit", false],
    ],
  });
  async function suche(text = "entwurf") {
    vi.mocked(api.chatSearch).mockResolvedValue([hit("$2"), hit("$1", ben)]);
    await open();
    await fireEvent.input(screen.getByTestId("chat-suchfeld"), { target: { value: text } });
  }

  it("erst ab zwei Zeichen; Treffer als Text mit markierter Fundstelle", async () => {
    await suche("e");
    expect(screen.queryByTestId("chat-suche")).toBeNull();
    await fireEvent.input(screen.getByTestId("chat-suchfeld"), { target: { value: "entwurf" } });
    const [first] = await screen.findAllByTestId("chat-treffer");
    expect(api.chatSearch).toHaveBeenLastCalledWith("entwurf", null, null);
    expect(first!.textContent).toContain("Der Entwurf <b>liegt</b> bereit");
    expect(first!.textContent).toContain("in Team");
    expect(first!.querySelector("mark")!.textContent).toBe("Entwurf");
    expect(first!.querySelector("b")).toBeNull();
  });

  it("nennt den Stand und unlesbare Nachrichten; der Zeitraum ist die Einstellung", async () => {
    await suche();
    const stand = await screen.findByTestId("chat-suche-stand");
    await waitFor(() => expect(stand.textContent).toContain("Vollständig ab 5. Oktober 2026. Älteres wird geladen."));
    onSearch!(view({ full: true, unreadable: 3 }));
    await waitFor(() => expect(stand.textContent).toContain("Speichergrenze"));
    expect(stand.textContent).toContain("3 Nachrichten sind nicht lesbar");
    onSearch!(view({ complete: true }));
    await waitFor(() => expect(stand.textContent).toContain("Durchsucht den ganzen Zeitraum."));
    await fireEvent.change(screen.getByTestId("chat-suche-zeitraum"), { target: { value: "all" } });
    expect(api.chatSearchSet).toHaveBeenCalledWith({ range: "all", limit: "2", paused: false });
    await waitFor(() => expect(stand.textContent).toContain("Vollständig ab"));
  });

  it("filtert nach Absender und geöffnetem Raum", async () => {
    await suche();
    await fireEvent.change(await screen.findByTestId("chat-suche-person"), { target: { value: ben.id } });
    await waitFor(() => expect(api.chatSearch).toHaveBeenLastCalledWith("entwurf", null, ben.id));
    await fireEvent.click((await screen.findAllByTestId("chat-treffer"))[0]!);
    await fireEvent.change(await screen.findByTestId("chat-suche-raum"), { target: { value: "here" } });
    await waitFor(() => expect(api.chatSearch).toHaveBeenLastCalledWith("entwurf", TEAM.id, ben.id));
  });

  it("springt zur Fundstelle, lädt bis zum Ende nach und kehrt zurück", async () => {
    vi.mocked(api.chatRoomNewer).mockResolvedValueOnce(false).mockResolvedValue(true);
    await suche();
    await fireEvent.click((await screen.findAllByTestId("chat-treffer"))[1]!);
    expect(api.chatRoomOpen).toHaveBeenLastCalledWith(TEAM.id, "$1", expect.any(Function));
    onItems!([{ op: "reset", items: [msg("0", "Davor"), msg("1", "Der Entwurf")] }]);
    const verlauf = await screen.findByTestId("chat-verlauf");
    await waitFor(() => expect(verlauf.querySelector(".hit")?.textContent).toContain("Der Entwurf"));
    await waitFor(() => expect(api.chatRoomNewer).toHaveBeenCalledTimes(2));
    // Beim Lesen einer alten Stelle gilt der Raum nicht als gelesen.
    expect(api.chatRoomRead).not.toHaveBeenCalled();
    expect(screen.queryByTestId("chat-sprung")).toBeNull();
    await fireEvent.click(screen.getByTestId("chat-ende"));
    expect(api.chatRoomOpen).toHaveBeenLastCalledWith(TEAM.id, null, expect.any(Function));
  });

  it("Fehler bleibt sichtbar", async () => {
    vi.mocked(api.chatRoomOpen).mockRejectedValueOnce("Diese Stelle lässt sich gerade nicht laden.");
    await suche();
    await fireEvent.click((await screen.findAllByTestId("chat-treffer"))[0]!);
    expect((await screen.findByRole("alert")).textContent).toContain("nicht laden");
    vi.mocked(api.chatSearch).mockRejectedValue("Der Tresor ist gesperrt.");
    await fireEvent.input(screen.getByTestId("chat-suchfeld"), { target: { value: "anders" } });
    expect(await screen.findByText("Der Tresor ist gesperrt.")).toBeTruthy();
  });
});
