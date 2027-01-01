// Navigation: Leiste oder Liste, Zahlen und Zustand des Relays. Nur synthetische Daten.
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

let onSync: ((e: api.SyncEvent) => void) | undefined;
let onHistory: (() => void) | undefined;
let onRooms: ((l: api.ChatRoom[]) => void) | undefined;
let onRelay: ((s: api.RelayStatus) => void) | undefined;
let onLocked: ((r: "manual") => void) | undefined;

vi.mock("./api", async (orig) => {
  const real = await orig<typeof import("./api")>();
  const off = async () => () => {};
  return {
    ...real,
    status: vi.fn(async () => ({ initialized: true, unlocked: true, autoLockMinutes: 15 })),
    uiPreferencesGet: vi.fn(async () => ({ theme: "system", listWidth: 340, readerCollapsed: false, navigation: "rail" })),
    uiPreferencesSet: vi.fn(async (p: unknown) => p),
    listAccounts: vi.fn(async () => [{ id: "a", name: "A" }, { id: "b", name: "B" }]),
    listFolders: vi.fn(),
    onSync: vi.fn(async (cb: typeof onSync) => ((onSync = cb), () => {})),
    phoneStatus: vi.fn(async () => ({ enabled: true, configured: true, account: true, registration: { state: "online" }, call: null })),
    onPhoneState: vi.fn(off),
    onPhoneEnded: vi.fn(off),
    phoneHistory: vi.fn(async () => []),
    phoneContacts: vi.fn(async () => []),
    phoneSettingsGet: vi.fn(async () => ({ account: {} })),
    onPhoneHistory: vi.fn(async (cb: () => void) => ((onHistory = cb), () => {})),
    phoneMissed: vi.fn(),
    phoneMissedSeen: vi.fn(),
    chatStatus: vi.fn(async () => ({ enabled: true, account: true, connection: { state: "online" } })),
    onChatState: vi.fn(off),
    chatRooms: vi.fn(),
    onChatRooms: vi.fn(async (cb: typeof onRooms) => ((onRooms = cb), () => {})),
    relayStatus: vi.fn(async () => ({ state: "connected", error: null, since: 0 })),
    onRelayStatus: vi.fn(async (cb: typeof onRelay) => ((onRelay = cb), () => {})),
    onLocked: vi.fn(async (cb: typeof onLocked) => ((onLocked = cb), () => {})),
  };
});

import * as api from "./api";
import { chatReads } from "./chatReads.svelte";
import App from "../App.svelte";
import ModeSwitch from "./ModeSwitch.svelte";
import Phone from "./Phone.svelte";
import Settings from "./Settings.svelte";
import { navigation } from "./navigation.svelte";
import { chat } from "./chatStore.svelte";
import { prefs } from "./prefs.svelte";

const folder = (id: number, specialUse: api.Folder["specialUse"], unread: number): api.Folder => ({
  id, name: `F${id}`, delimiter: "/", displayName: `F${id}`, specialUse, selectable: true, total: 9, unread,
});
const room = (unread: number, invited = false) => ({ id: `!${unread}:example.org`, unread, invited }) as api.ChatRoom;
let missed = 0;
let inbox = 3;
let stop: (() => void) | undefined;

beforeEach(() => {
  vi.clearAllMocks();
  missed = 2;
  inbox = 3;
  prefs.navigation = "rail";
  chat.view = { enabled: true, account: true, connection: { state: "online" } };
  vi.spyOn(document, "hasFocus").mockReturnValue(true);
  vi.mocked(api.listFolders).mockImplementation(async (id) => (id === "a" ? [folder(1, "inbox", inbox), folder(2, "junk", 50)] : [folder(3, "inbox", 1)]));
  vi.mocked(api.phoneMissed).mockImplementation(async () => missed);
  vi.mocked(api.phoneMissedSeen).mockImplementation(async () => void (missed = 0));
  vi.mocked(api.chatRooms).mockResolvedValue([room(5), room(2), room(9, true)]);
});
afterEach(() => {
  stop?.();
  stop = undefined;
  cleanup();
});

const zahl = (id: string) => screen.queryByTestId(`neu-${id}`)?.textContent;

describe("Zahlen", () => {
  it("zählen Posteingänge, verpasste Anrufe und Räume ohne Einladungen und folgen Änderungen", async () => {
    stop = navigation.follow();
    render(ModeSwitch, { mode: "calendar", onmode: () => {}, rail: true });
    await waitFor(() => expect([zahl("mail"), zahl("phone"), zahl("chat")]).toEqual(["4 ungelesen", "2 verpasst", "7 ungelesen"]));
    expect(screen.getByRole("tab", { name: /Kalender/ }).textContent!.trim()).toBe("Kalender");
    inbox = 200;
    onSync!({ accountId: "a", state: "done", message: null, report: null });
    missed = 3;
    onHistory!();
    onRooms!([room(0)]);
    await waitFor(() => expect([zahl("mail"), zahl("phone"), zahl("chat")]).toEqual(["99+ ungelesen", "3 verpasst", undefined]));
  });

  it("ein gelesener Raum zählt sofort nicht mehr, eine neuere Nachricht wieder", async () => {
    const at = (id: string, unread: number, time: number) => ({ id, unread, time, mentioned: false, invited: false }) as api.ChatRoom;
    vi.mocked(api.chatRooms).mockResolvedValue([at("!a:example.org", 3, 10), at("!b:example.org", 2, 5)]);
    stop = navigation.follow();
    await waitFor(() => expect(navigation.chat).toBe(5));
    chatReads.add("!a:example.org", 10);
    expect(navigation.chat).toBe(2);
    // Ein verspäteter Stand zählt nicht, eine neue Nachricht schon.
    onRooms!([at("!a:example.org", 3, 10), at("!b:example.org", 2, 5)]);
    expect(navigation.chat).toBe(2);
    onRooms!([at("!a:example.org", 1, 11), at("!b:example.org", 2, 5)]);
    expect(navigation.chat).toBe(3);
    // Vom Server bestätigt und danach wieder als ungelesen markiert.
    chatReads.add("!a:example.org", 11);
    onRooms!([at("!a:example.org", 0, 11)]);
    onRooms!([at("!a:example.org", 1, 11)]);
    expect(navigation.chat).toBe(1);
  });

  it("nach dem Ende bleibt nichts stehen, auch keine späte Antwort", async () => {
    let late!: (l: api.Folder[]) => void;
    vi.mocked(api.listFolders).mockReturnValue(new Promise((r) => (late = r)));
    const end = navigation.follow();
    await waitFor(() => expect(navigation.chat).toBe(7));
    end();
    late([folder(1, "inbox", 8)]);
    await new Promise((r) => setTimeout(r));
    expect([navigation.mail, navigation.missed, navigation.chat, navigation.relay]).toEqual([0, 0, 0, "off"]);
  });

  it("verpasste Anrufe gelten erst als gesehen, wenn die Anrufliste im Vordergrund steht", async () => {
    stop = navigation.follow();
    vi.mocked(document.hasFocus).mockReturnValue(false);
    render(Phone, { onmode: () => {} });
    await waitFor(() => expect(navigation.missed).toBe(2));
    expect(api.phoneMissedSeen).not.toHaveBeenCalled();
    vi.mocked(document.hasFocus).mockReturnValue(true);
    await fireEvent(window, new Event("focus"));
    await waitFor(() => expect(navigation.missed).toBe(0));
  });
});

describe("Relay am Bereich Mail", () => {
  it("grün, rot mit Text in der Liste, ohne Relay kein Punkt", async () => {
    stop = navigation.follow();
    render(ModeSwitch, { mode: "mail", onmode: () => {} });
    const punkt = await screen.findByTestId("relay-punkt");
    expect(punkt.querySelector(".dot")!.classList.contains("ok")).toBe(true);
    onRelay!({ state: "disconnected", error: "relay.example.org antwortet nicht", since: 0 });
    await screen.findByText("getrennt");
    expect(screen.getByRole("tab", { name: /Mail/ }).title).toContain("Relay getrennt");
    onRelay!({ state: "off", error: null, since: 0 });
    await waitFor(() => expect(screen.queryByTestId("relay-punkt")).toBeNull());
  });
});

describe("Anordnung", () => {
  it("Leiste als Standard, per Auswahl als Liste in der Seitenleiste; gesperrt keine Navigation", async () => {
    render(App);
    const leiste = await screen.findByRole("tablist", { name: "Bereich" });
    expect(leiste.classList.contains("rail")).toBe(true);
    await fireEvent.click(within(leiste).getByRole("tab", { name: /Telefon/ }));
    const seite = await screen.findByRole("complementary", { name: "Telefon" });
    expect(within(seite).queryByRole("tablist")).toBeNull();

    render(Settings, { autoLockMinutes: 15, onclose: () => {} });
    await fireEvent.click(screen.getByRole("tab", { name: "Darstellung" }));
    const wahl = screen.getByTestId<HTMLSelectElement>("navigation-wahl");
    expect(wahl.value).toBe("rail");
    await fireEvent.change(wahl, { target: { value: "list" } });
    expect(api.uiPreferencesSet).toHaveBeenLastCalledWith(expect.objectContaining({ navigation: "list" }));
    const liste = await within(seite).findByRole("tablist", { name: "Bereich" });
    expect(liste.classList.contains("rail")).toBe(false);
    expect(screen.getAllByRole("tablist", { name: "Bereich" })).toHaveLength(1);

    onLocked!("manual");
    await screen.findByText("Gesperrt");
    expect(screen.queryByRole("tablist", { name: "Bereich" })).toBeNull();
    expect(navigation.chat).toBe(0);
  });
});
