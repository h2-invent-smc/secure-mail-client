// Dateien im Chat: anzeigen, speichern, auswählen, senden. Nur synthetische Daten.
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

let onItems: ((c: api.ChatChange[]) => void) | undefined;
let onFiles: ((v: api.ChatDropped) => void) | undefined;

vi.mock("./api", async (orig) => ({
  ...(await orig<typeof import("./api")>()),
  chatRooms: vi.fn(async () => [RAUM, ANDERER]),
  chatSpaces: vi.fn(async () => []),
  onChatSpaces: vi.fn(async () => () => {}),
  onChatRooms: vi.fn(async () => () => {}),
  onChatChanged: vi.fn(async () => () => {}),
  onChatSearch: vi.fn(async () => () => {}),
  onChatFiles: vi.fn(async (cb: (v: api.ChatDropped) => void) => {
    onFiles = cb;
    return () => {};
  }),
  chatSearchState: vi.fn(async () => null),
  chatRoomOpen: vi.fn(async (_r: string, _a: string | null, cb: (c: api.ChatChange[]) => void) => void (onItems = cb)),
  chatRoomClose: vi.fn(async () => {}),
  chatRoomOlder: vi.fn(async () => true),
  chatRoomRead: vi.fn(async () => {}),
  chatMembers: vi.fn(async () => ({ me: "@ich:example.org", people: [], everyone: false, redact: false, pin: false })),
  chatDraft: vi.fn(async () => ""),
  chatDraftSet: vi.fn(async () => {}),
  chatSend: vi.fn(async () => {}),
  chatFileView: vi.fn(),
  chatFileKind: vi.fn(),
  chatFileSave: vi.fn(async () => ({ saved: true, path: "/tmp/Plan.pdf" })),
  chatPick: vi.fn(),
  chatPaste: vi.fn(),
  chatPickView: vi.fn(async () => pixels()),
  chatPickRemove: vi.fn(async () => {}),
  onChatTyping: vi.fn(async () => () => {}),
  chatTyping: vi.fn(async () => {}),
  chatDrop: vi.fn(async () => {}),
  chatSendFiles: vi.fn(async () => {}),
}));

import * as api from "./api";
import Chat from "./Chat.svelte";
import { box, picture } from "./chatFiles";
import { chat } from "./chatStore.svelte";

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
const ANDERER = { ...RAUM, id: "!b:example.org", name: "Anderer" };
const FOTO: api.ChatFile = { kind: "image", name: "Foto.png", size: 2_000_000, width: 4000, height: 3000 };
const PLAN: api.ChatFile = { kind: "pdf", name: "Plan.pdf", size: 90_000, width: null, height: null };
const ZIP: api.ChatFile = { kind: "other", name: "Daten.zip", size: 1_500_000, width: null, height: null };
const msg = (key: string, file: api.ChatFile | null, text = ""): api.ChatMessage => ({
  kind: "message",
  key,
  event: `$${key}`,
  sender: { id: "@erika:example.org", name: "Erika Muster", avatar: null },
  own: false,
  time: 1_700_000_000_000,
  text,
  content: null,
  file,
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
});
function pixels(w = 2, h = 1, pages = 1, pdf = 0): ArrayBuffer {
  const b = new ArrayBuffer(16 + w * h * 4);
  const d = new DataView(b);
  [w, h, pages, pdf].forEach((n, i) => d.setUint32(i * 4, n, true));
  return b;
}
async function open(...items: api.ChatMessage[]) {
  render(Chat, { onmode: () => {} });
  await fireEvent.click((await screen.findAllByTestId("chat-raum"))[0]!);
  await waitFor(() => expect(onItems).toBeTruthy());
  onItems!([{ op: "reset", items: [{ kind: "start", key: "s" }, ...items] }]);
  if (items.length) await screen.findAllByTestId("chat-datei");
}
const pick = (id: number, name: string): api.ChatPick => ({ id, name, size: 1000, picture: name.endsWith("png") });

beforeEach(() => {
  vi.clearAllMocks();
  onItems = onFiles = undefined;
  chat.view = { enabled: true, account: true, connection: { state: "online" } };
  vi.mocked(api.chatFileView).mockImplementation(async () => pixels(2, 1, 3));
  vi.mocked(api.chatFileKind).mockImplementation(async (_r, key) => (key === "2" ? "pdf" : "other"));
  vi.stubGlobal(
    "ImageData",
    class {
      constructor(
        readonly data: Uint8ClampedArray,
        readonly width: number,
        readonly height: number,
      ) {}
    },
  );
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({ putImageData: vi.fn() } as never);
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it("Bildpunkte und Platz im Verlauf", () => {
  const p = picture(pixels(3, 2, 5, 1));
  expect([p.image.width, p.image.height, p.pages, p.pdf, p.image.data.length]).toEqual([3, 2, 5, true, 24]);
  expect(box(FOTO)).toEqual({ width: 320, height: 240 });
  // Kleines wächst nicht, extreme Maße bleiben anklickbar.
  expect(box({ ...FOTO, width: 100, height: 80 })).toEqual({ width: 100, height: 80 });
  expect(box({ ...FOTO, width: 100_000, height: 1 })).toEqual({ width: 320, height: 48 });
  expect(box(PLAN)).toEqual({ width: 170, height: 240 });
});

describe("Anzeigen", () => {
  it("Bild direkt, PDF mit erster Seite und Karte, anderes nur als Karte", async () => {
    await open(msg("1", FOTO, "Vom Ausflug"), msg("2", PLAN), msg("3", ZIP));
    await waitFor(() => expect(api.chatFileView).toHaveBeenCalledTimes(2));
    expect(vi.mocked(api.chatFileView).mock.calls.map((c) => [c[1], c[2], c[5]])).toEqual([["1", 0, true], ["2", 0, true]]);
    const [foto, plan, zip] = screen.getAllByTestId("chat-datei").map((e) => within(e));
    expect(foto!.queryByTestId("datei-speichern")).toBeNull();
    expect(screen.getByText("Vom Ausflug")).toBeTruthy();
    expect(plan!.getByTestId("datei-anzeigen")).toBeTruthy();
    expect(plan!.getByText("Plan.pdf")).toBeTruthy();
    expect(zip!.queryByTestId("datei-anzeigen")).toBeNull();
    expect(zip!.getByText("Daten.zip")).toBeTruthy();
  });

  it("der Inhalt entscheidet, nicht Name und Angaben des Absenders", async () => {
    vi.mocked(api.chatFileKind).mockImplementation(async (_r, key) => (key === "3" ? "image" : "other"));
    await open(msg("2", PLAN), msg("3", ZIP), msg("4", { ...ZIP, size: 90_000_000 }));
    await waitFor(() => expect(api.chatFileView).toHaveBeenCalledTimes(1));
    expect(vi.mocked(api.chatFileView).mock.lastCall?.[1]).toBe("3");
    const [plan, zip] = screen.getAllByTestId("chat-datei").map((e) => within(e));
    expect(zip!.getByTestId("datei-anzeigen")).toBeTruthy();
    expect(plan!.queryByTestId("datei-anzeigen")).toBeNull();
    expect(plan!.getByTestId("datei-speichern")).toBeTruthy();
  });

  it("nicht Darstellbares wird zur Karte mit Grund", async () => {
    vi.mocked(api.chatFileView).mockRejectedValueOnce("Diese Datei lässt sich nicht anzeigen.");
    await open(msg("1", FOTO));
    const f = within(screen.getByTestId("chat-datei"));
    expect(await f.findByText(/lässt sich nicht anzeigen/)).toBeTruthy();
    expect(f.queryByTestId("datei-anzeigen")).toBeNull();
    expect(f.getByTestId("datei-speichern")).toBeTruthy();
  });

  it("sehr große Dateien laden erst auf Klick", async () => {
    await open(msg("1", { ...FOTO, size: 90_000_000 }));
    expect(api.chatFileView).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByTestId("datei-anzeigen"));
    await waitFor(() => expect(api.chatFileView).toHaveBeenCalledTimes(1));
  });

  it("ohne Angabe der Größe lädt nichts von selbst", async () => {
    await open(msg("1", { ...FOTO, size: null }), msg("2", { ...PLAN, size: null }));
    expect(api.chatFileView).not.toHaveBeenCalled();
    await fireEvent.click(screen.getAllByTestId("datei-anzeigen")[0]!);
    await waitFor(() => expect(api.chatFileView).toHaveBeenCalledTimes(1));
    expect(vi.mocked(api.chatFileView).mock.lastCall?.[5]).toBe(false);
  });

  it("große Ansicht blättert im PDF und schließt mit Esc", async () => {
    await open(msg("2", PLAN));
    await fireEvent.click(screen.getByTestId("datei-anzeigen"));
    const v = screen.getByTestId("chat-ansicht");
    expect((await screen.findByTestId("ansicht-seite")).textContent).toBe("Seite 1 von 3");
    await fireEvent.click(screen.getByTestId("ansicht-weiter"));
    await waitFor(() => expect(vi.mocked(api.chatFileView).mock.lastCall?.[2]).toBe(1));
    await fireEvent.keyDown(v, { key: "PageDown" });
    expect(screen.getByTestId("ansicht-seite").textContent).toBe("Seite 3 von 3");
    await fireEvent.keyDown(v, { key: "PageDown" });
    expect(screen.getByTestId("ansicht-seite").textContent).toBe("Seite 3 von 3");
    await fireEvent.keyDown(v, { key: "Escape" });
    expect(screen.queryByTestId("chat-ansicht")).toBeNull();
  });

  it("speichert erst nach dem Hinweis", async () => {
    await open(msg("3", ZIP));
    await fireEvent.click(screen.getByTestId("datei-speichern"));
    expect(api.chatFileSave).not.toHaveBeenCalled();
    expect(screen.getByRole("alertdialog").textContent).toContain("nicht auf Schadsoftware geprüft");
    await fireEvent.click(screen.getByTestId("datei-speichern-ja"));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(api.chatFileSave).toHaveBeenCalledWith(RAUM.id, "3");
  });
});

describe("Senden", () => {
  it("ausgewählte Dateien gehen mit Text hinaus", async () => {
    vi.mocked(api.chatPick).mockResolvedValueOnce([pick(1, "a.png"), pick(2, "b.zip")]);
    await open();
    await fireEvent.click(screen.getByTestId("chat-anhang"));
    const l = within(await screen.findByTestId("chat-auswahl"));
    await fireEvent.click(l.getByRole("button", { name: "b.zip entfernen" }));
    expect(api.chatPickRemove).toHaveBeenCalledWith(2);
    const t = screen.getByTestId("chat-eingabe");
    await fireEvent.input(t, { target: { value: "Bild dazu" } });
    await fireEvent.keyDown(t, { key: "Enter" });
    await waitFor(() => expect(screen.queryByTestId("chat-auswahl")).toBeNull());
    expect(api.chatSendFiles).toHaveBeenCalledWith(RAUM.id, [1], "Bild dazu", null);
    expect(api.chatSend).not.toHaveBeenCalled();
  });

  it("nach einem Fehler bleiben Auswahl und Text", async () => {
    vi.mocked(api.chatPick).mockResolvedValueOnce([pick(1, "a.png")]);
    vi.mocked(api.chatSendFiles).mockRejectedValueOnce("Die Datei ist zu groß.");
    await open();
    await fireEvent.click(screen.getByTestId("chat-anhang"));
    await screen.findByTestId("chat-auswahl");
    await fireEvent.keyDown(screen.getByTestId("chat-eingabe"), { key: "Enter" });
    expect(await screen.findByText(/zu groß/)).toBeTruthy();
    expect(screen.getByTestId("chat-auswahl")).toBeTruthy();
  });

  it("nimmt Abgelegtes nur im offenen Raum an und vergisst es beim Wechsel", async () => {
    await open();
    expect(api.chatDrop).toHaveBeenLastCalledWith(RAUM.id);
    onFiles!({ room: ANDERER.id, picks: [pick(8, "fremd.png")], error: null });
    onFiles!({ room: RAUM.id, picks: [pick(9, "hier.png")], error: null });
    const l = await screen.findByTestId("chat-auswahl");
    expect(l.textContent).toContain("hier.png");
    expect(l.textContent).not.toContain("fremd.png");
    await fireEvent.click(screen.getAllByTestId("chat-raum")[1]!);
    await waitFor(() => expect(screen.queryByTestId("chat-auswahl")).toBeNull());
    await waitFor(() => expect(vi.mocked(api.chatDrop).mock.calls.slice(-2)).toEqual([[null], [ANDERER.id]]));
  });

  it("fügt Bilder ein, bei Text gilt der Text", async () => {
    vi.mocked(api.chatPaste).mockResolvedValue([pick(1, "Bild.png")]);
    await open();
    const t = screen.getByTestId("chat-eingabe");
    const file = { type: "image/png", arrayBuffer: async () => new Uint8Array([1, 2]).buffer };
    await fireEvent.paste(t, { clipboardData: { files: [file], getData: () => "Zelle" } });
    expect(api.chatPaste).not.toHaveBeenCalled();
    await fireEvent.paste(t, { clipboardData: { files: [file], getData: () => "" } });
    await screen.findByTestId("chat-auswahl");
    expect(vi.mocked(api.chatPaste).mock.calls[0]![0]).toBe(RAUM.id);
  });
});
