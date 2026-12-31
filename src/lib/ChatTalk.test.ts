// Antworten, Reaktionen, Bearbeiten, Löschen, Tippanzeige. Nur synthetische Daten.
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

let onItems: ((c: api.ChatChange[]) => void) | undefined;
let onTyping: ((v: api.ChatWriters) => void) | undefined;

vi.mock("./api", async (orig) => ({
  ...(await orig<typeof import("./api")>()),
  chatRooms: vi.fn(async () => [RAUM]),
  chatSpaces: vi.fn(async () => []),
  onChatSpaces: vi.fn(async () => () => {}),
  onChatRooms: vi.fn(async () => () => {}),
  onChatChanged: vi.fn(async () => () => {}),
  onChatSearch: vi.fn(async () => () => {}),
  onChatFiles: vi.fn(async () => () => {}),
  onChatTyping: vi.fn(async (cb: (v: api.ChatWriters) => void) => {
    onTyping = cb;
    return () => {};
  }),
  chatSearchState: vi.fn(async () => null),
  chatRoomOpen: vi.fn(async (_r: string, _a: string | null, cb: (c: api.ChatChange[]) => void) => void (onItems = cb)),
  chatRoomClose: vi.fn(async () => {}),
  chatRoomOlder: vi.fn(async () => true),
  chatRoomRead: vi.fn(async () => {}),
  chatMembers: vi.fn(async () => ({ me: "@ich:example.org", people: [erika], everyone: false, redact: false, pin: false })),
  chatDraft: vi.fn(async () => ""),
  chatDraftSet: vi.fn(async () => {}),
  chatDrop: vi.fn(async () => {}),
  chatSend: vi.fn(async () => {}),
  chatEdit: vi.fn(async () => {}),
  chatDelete: vi.fn(async () => {}),
  chatReact: vi.fn(async () => {}),
  chatTyping: vi.fn(async () => {}),
}));

import * as api from "./api";
import Chat from "./Chat.svelte";
import { chat } from "./chatStore.svelte";

const erika: api.ChatPerson = { id: "@erika:example.org", name: "Erika Muster", avatar: null };
const ich: api.ChatPerson = { id: "@ich:example.org", name: "Ich", avatar: null };
const RAUM: api.ChatRoom = {
  id: "!team:example.org",
  name: "Team",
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
};
const msg = (key: string, text: string, more: Partial<api.ChatMessage> = {}): api.ChatMessage => ({
  kind: "message",
  key,
  event: `$${key}`,
  sender: more.own ? ich : erika,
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
  editable: !!more.own,
  delivery: "sent",
  error: null,
  seen: false,
  mentioned: false,
  warning: null,
  ...more,
});
async function open(...items: api.ChatMessage[]) {
  render(Chat, { onmode: () => {} });
  await fireEvent.click((await screen.findAllByTestId("chat-raum"))[0]!);
  await waitFor(() => expect(onItems).toBeTruthy());
  onItems!([{ op: "reset", items: [{ kind: "start", key: "s" }, ...items] }]);
  await screen.findAllByText(items[0]!.text);
}
const row = (key: string) => within(document.querySelector<HTMLElement>(`[data-key="${key}"]`)!);
const eingabe = () => screen.getByTestId("chat-eingabe") as HTMLTextAreaElement;
const type = (value: string) => fireEvent.input(eingabe(), { target: { value } });
const press = (key: string) => fireEvent.keyDown(eingabe(), { key });

beforeEach(() => {
  vi.clearAllMocks();
  onItems = onTyping = undefined;
  chat.view = { enabled: true, account: true, connection: { state: "online" } };
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("Antworten", () => {
  it("zitiert die Nachricht und sendet mit Bezug", async () => {
    await open(msg("1", "Kommst du?"));
    await fireEvent.click(row("1").getByTestId("nachricht-antworten"));
    expect(screen.getByTestId("chat-bezug").textContent).toContain("Antwort an Erika Muster");
    await type("Ja");
    await press("Enter");
    await waitFor(() => expect(screen.queryByTestId("chat-bezug")).toBeNull());
    expect(api.chatSend).toHaveBeenCalledWith(RAUM.id, "Ja", "$1");
  });

  it("Esc verwirft den Bezug, nicht den Text; nach einem Fehler bleibt beides", async () => {
    await open(msg("1", "Kommst du?"));
    await fireEvent.click(row("1").getByTestId("nachricht-antworten"));
    await type("Ja");
    vi.mocked(api.chatSend).mockRejectedValueOnce("Keine Verbindung.");
    await press("Enter");
    await screen.findByText(/Keine Verbindung/);
    expect(screen.getByTestId("chat-bezug")).toBeTruthy();
    await press("Escape");
    expect(screen.queryByTestId("chat-bezug")).toBeNull();
    expect(eingabe().value).toBe("Ja");
  });

  it("Klick auf das Zitat springt im Verlauf oder lädt die Stelle", async () => {
    const quote = (event: string, name: string | null) => ({ event, name, text: name && "Kommst du?" });
    await open(msg("1", "Kommst du?"), msg("2", "Ja", { reply: quote("$1", "Erika Muster") }), msg("3", "Nein", { reply: quote("$alt", null) }));
    await fireEvent.click(row("2").getByTestId("chat-zitat"));
    await waitFor(() => expect(document.querySelector('[data-key="1"]')!.classList.contains("hit")).toBe(true));
    expect(api.chatRoomOpen).toHaveBeenCalledTimes(1);
    expect(row("3").getByTestId("chat-zitat").textContent).toContain("Nachricht nicht geladen");
    await fireEvent.click(row("3").getByTestId("chat-zitat"));
    await waitFor(() => expect(vi.mocked(api.chatRoomOpen).mock.lastCall?.[1]).toBe("$alt"));
  });
});

describe("Reaktionen", () => {
  it("gleich aussehende Reaktionen stehen nebeneinander, der Klick trifft die gemeinte", async () => {
    const r = (id: string, own: boolean) => ({ id, key: "ok", count: 1, own, people: ["@erika:example.org"] });
    await open(msg("1", "Fertig", { reactions: [r("ok", false), r("\u202eok", true)] }));
    const l = screen.getAllByTestId("reaktion");
    expect(l.map((e) => e.getAttribute("aria-pressed"))).toEqual(["false", "true"]);
    await fireEvent.click(l[1]!);
    expect(vi.mocked(api.chatReact).mock.lastCall?.[2]).toBe("\u202eok");
  });

  it("zeigt, wer reagiert hat, und schaltet die eigene um", async () => {
    await open(msg("1", "Fertig", { reactions: [{ id: "👍", key: "👍", count: 12, own: true, people: ["@erika:example.org", "@ich:example.org", "@x:example.org"] }] }));
    const r = screen.getByTestId("reaktion");
    await waitFor(() => expect(r.title).toBe("Erika Muster, Du, @x:example.org und 9 weitere"));
    expect(r.getAttribute("aria-pressed")).toBe("true");
    await fireEvent.click(r);
    expect(api.chatReact).toHaveBeenCalledWith(RAUM.id, "1", "👍");
  });

  it("schnelle Auswahl neben der Nachricht, alle Emojis über Plus", async () => {
    await open(msg("1", "Fertig"));
    await fireEvent.click(row("1").getByTestId("nachricht-reagieren"));
    await fireEvent.click(row("1").getByRole("button", { name: "Mit 🎉 reagieren" }));
    expect(api.chatReact).toHaveBeenCalledWith(RAUM.id, "1", "🎉");
    await fireEvent.click(row("1").getByTestId("nachricht-reagieren"));
    await fireEvent.click(row("1").getByTestId("reaktion-mehr"));
    const all = within(await screen.findByTestId("emoji-auswahl"));
    await fireEvent.click(await all.findByRole("button", { name: "grinsendes Gesicht" }));
    expect(vi.mocked(api.chatReact).mock.lastCall?.[1]).toBe("1");
    expect(screen.queryByTestId("emoji-auswahl")).toBeNull();
    expect(eingabe().value).toBe("");
  });
});

describe("Bearbeiten und löschen", () => {
  it("bearbeitet eigene Nachrichten und bringt den angefangenen Text zurück", async () => {
    await open(msg("1", "Fremd"), msg("2", "Halo", { own: true }));
    expect(row("1").queryByTestId("nachricht-bearbeiten")).toBeNull();
    expect(row("1").queryByTestId("nachricht-loeschen")).toBeNull();
    await type("angefangen");
    await fireEvent.click(row("2").getByTestId("nachricht-bearbeiten"));
    expect(eingabe().value).toBe("Halo");
    await type("Hallo");
    await press("Enter");
    await waitFor(() => expect(eingabe().value).toBe("angefangen"));
    expect(api.chatEdit).toHaveBeenCalledWith(RAUM.id, "2", "Hallo");
    expect(api.chatSend).not.toHaveBeenCalled();
    // Bearbeitetes ist nie ein Entwurf.
    await new Promise((r) => setTimeout(r, 700));
    expect(vi.mocked(api.chatDraftSet).mock.calls.map((c) => c[1])).toEqual(["angefangen"]);
  });

  it("Pfeil nach oben bearbeitet die letzte eigene; unverändert sendet nichts", async () => {
    await open(msg("1", "Erste", { own: true }), msg("2", "Zweite", { own: true }), msg("3", "Fremd"));
    await press("ArrowUp");
    expect(eingabe().value).toBe("Zweite");
    await press("Enter");
    await waitFor(() => expect(eingabe().value).toBe(""));
    expect(api.chatEdit).not.toHaveBeenCalled();
  });

  it("löscht erst nach Rückfrage", async () => {
    await open(msg("1", "Weg damit", { own: true }));
    await fireEvent.click(row("1").getByTestId("nachricht-loeschen"));
    expect(api.chatDelete).not.toHaveBeenCalled();
    await fireEvent.click(row("1").getByTestId("nachricht-loeschen-ja"));
    expect(api.chatDelete).toHaveBeenCalledWith(RAUM.id, "1");
  });

  it("ohne Kennung beim Server nur kopieren und weiterleiten", async () => {
    await open(msg("1", "Unterwegs", { own: true, event: null, delivery: "sending" }));
    for (const t of ["nachricht-reagieren", "nachricht-antworten", "nachricht-bearbeiten", "nachricht-loeschen"]) expect(row("1").queryByTestId(t)).toBeNull();
    expect(row("1").getByTestId("nachricht-kopieren")).toBeTruthy();
  });
});

describe("Tippanzeige", () => {
  it("nennt, wer im offenen Raum schreibt", async () => {
    await open(msg("1", "Hallo"));
    const line = () => screen.getByTestId("chat-tippt").textContent;
    onTyping!({ room: "!anderer:example.org", people: [erika] });
    expect(line()).toBe("");
    onTyping!({ room: RAUM.id, people: [erika] });
    await waitFor(() => expect(line()).toBe("Erika Muster schreibt …"));
    onTyping!({ room: RAUM.id, people: [erika, { ...erika, id: "@b:example.org", name: "Ben" }] });
    await waitFor(() => expect(line()).toBe("Erika Muster und Ben schreiben …"));
    onTyping!({ room: RAUM.id, people: [] });
    await waitFor(() => expect(line()).toBe(""));
  });

  it("meldet eigenes Schreiben und das Ende nach einer Pause", async () => {
    await open(msg("1", "Hallo"));
    vi.useFakeTimers();
    await type("H");
    expect(api.chatTyping).toHaveBeenLastCalledWith(RAUM.id, true);
    vi.advanceTimersByTime(5000);
    expect(api.chatTyping).toHaveBeenLastCalledWith(RAUM.id, false);
    vi.mocked(api.chatTyping).mockClear();
    await type("");
    expect(api.chatTyping).not.toHaveBeenCalled();
  });
});
