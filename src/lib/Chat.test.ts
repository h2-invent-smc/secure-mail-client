// Chat: Reiter, Status (entsperrt und gesperrt), Anmelden und Abmelden.
// Nur synthetische Daten; Passwörter entstehen zur Laufzeit.
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

let onState: ((v: api.ChatView) => void) | undefined;

vi.mock("./api", async (orig) => {
  const real = await orig<typeof import("./api")>();
  return {
    ...real,
    status: vi.fn(async () => ({ initialized: true, unlocked: false, autoLockMinutes: 15 })),
    hwtokenStatus: vi.fn(async () => ({ factors: [], present: [], systemDialog: false })),
    onLocked: vi.fn(async () => () => {}),
    onChatState: vi.fn(async (cb: (v: api.ChatView) => void) => {
      onState = cb;
      return () => {};
    }),
    chatStatus: vi.fn(),
    chatRetry: vi.fn(async () => {}),
    chatSettingsGet: vi.fn(),
    chatRelaySet: vi.fn(),
    chatEnabledSet: vi.fn(),
    chatLockedSet: vi.fn(),
    chatFind: vi.fn(),
    chatLogin: vi.fn(),
    chatLoginCancel: vi.fn(async () => {}),
    chatLogout: vi.fn(),
    chatBlocked: vi.fn(async () => []),
    chatSearchState: vi.fn(),
    chatSearchSet: vi.fn(async (settings: api.ChatSearchSettings) => ({ settings, progress: SUCHE.progress })),
    onChatSearch: vi.fn(async () => () => {}),
    chatTrust: vi.fn(async () => { throw new Error("nicht verbunden"); }),
    onChatTrust: vi.fn(async () => () => {}),
    onChatChanged: vi.fn(async () => () => {}),
    chatRooms: vi.fn(async () => []),
    onChatRooms: vi.fn(async () => () => {}),
    phoneStatus: vi.fn(async () => ({ enabled: true, configured: false, account: false, registration: { state: "off" }, call: null })),
    onPhoneState: vi.fn(async () => () => {}),
    onPhoneEnded: vi.fn(async () => () => {}),
    relayStatus: vi.fn(async () => ({ state: "off", error: null, since: 0 })),
    onRelayStatus: vi.fn(async () => () => {}),
  };
});

import * as api from "./api";
import App from "../App.svelte";
import Chat from "./Chat.svelte";
import ChatSettings from "./ChatSettings.svelte";
import ModeSwitch from "./ModeSwitch.svelte";
import { chat, chatState } from "./chatStore.svelte";

const AN: api.ChatView = { enabled: true, account: true, connection: { state: "online" } };
const AUS: api.ChatView = { enabled: false, account: false, connection: { state: "connecting" } };
const SERVER = "https://matrix.example.org/";
const KONTO = { homeserver: SERVER, userId: "@erika:example.org", deviceId: "GERAET1" };
const EINST: api.ChatSettings = { enabled: true, enabledManaged: false, homeserver: null, account: null, locked: true, lockedAvailable: true, relay: false, relayAvailable: false };

const SUCHE: api.ChatSearchView = {
  settings: { range: "6", limit: "2", paused: false },
  progress: { since: null, complete: false, full: false, over: false, tight: false, used: 1_400_000_000, unreadable: 0 },
};

const typ = async (id: string, value: string) => fireEvent.input(screen.getByTestId(id), { target: { value } });
const abgabe = async (id: string) => fireEvent.submit(screen.getByTestId(id).closest("form")!);

beforeEach(() => {
  vi.clearAllMocks();
  onState = undefined;
  chat.view = AN;
  chat.retryError = "";
  vi.mocked(api.chatStatus).mockResolvedValue(AN);
  vi.mocked(api.chatSettingsGet).mockResolvedValue(EINST);
  vi.mocked(api.chatSearchState).mockResolvedValue(SUCHE);
});
afterEach(cleanup);

describe("Status", () => {
  it("grün verbunden, gelb unterbrochen, rot mit Grund, grau ohne Konto", () => {
    expect(chatState(AN)).toMatchObject({ tone: "ok", text: "Chat verbunden", reason: null });
    expect(chatState({ ...AN, connection: { state: "connecting" } })).toMatchObject({ tone: "wait", retry: true });
    const zert = chatState({ ...AN, connection: { state: "failed", reason: "certificate" } });
    expect(zert).toMatchObject({ tone: "bad", retry: true });
    expect(zert.reason).toContain("Zertifikat");
    // Hier hilft kein neuer Versuch, nur eine neue Anmeldung.
    expect(chatState({ ...AN, connection: { state: "failed", reason: "signedOut" } })).toMatchObject({ tone: "bad", retry: false });
    const start = chatState({ ...AN, connection: { state: "failed", reason: "start" } });
    expect(start).toMatchObject({ tone: "bad", retry: true });
    expect(start.reason).toContain("Platz");
    expect(chatState({ ...AN, account: false }).tone).toBe("neutral");
  });

  it("gesperrt: Punkt und Text nur mit eingeschaltetem Chat, ohne Knopf", async () => {
    render(App);
    await screen.findByText("Gesperrt");
    await waitFor(() => expect(onState).toBeTruthy());
    const box = screen.getByTestId("sperre-status");
    expect((await within(box).findByTestId("chat-status")).textContent).toContain("Chat verbunden");
    onState!({ ...AN, connection: { state: "connecting" } });
    await waitFor(() => expect(within(box).getByTestId("chat-status").textContent).toContain("Chat verbindet"));
    expect(screen.queryByTestId("chat-erneut")).toBeNull();
    onState!(AUS);
    await waitFor(() => expect(screen.queryByTestId("chat-status")).toBeNull());
  });
});

describe("Reiter", () => {
  it("fehlt ohne eingeschalteten Chat; sonst mit Punkt, nur der gewählte Reiter ist beschriftet", async () => {
    chat.view = AUS;
    render(ModeSwitch, { mode: "mail", onmode: () => {} });
    expect(screen.queryByRole("tab", { name: "Chat" })).toBeNull();
    expect(screen.getByRole("tab", { name: "Kalender" }).textContent).toContain("Kalender");
    chat.view = AN;
    const tab = await screen.findByRole("tab", { name: "Chat" });
    expect(tab.title).toBe("Chat (Strg/⌘ + 5) · Chat verbunden");
    expect(screen.getByTestId("chat-punkt").querySelector(".dot")!.classList.contains("ok")).toBe(true);
    expect(tab.textContent!.trim()).toBe("");
    expect(screen.getByRole("tab", { name: "Mail" }).textContent).toContain("Mail");
    chat.view = { ...AN, account: false };
    await waitFor(() => expect(screen.queryByTestId("chat-punkt")).toBeNull());
  });

  it("ohne Konto führt der Bereich zu den Einstellungen; ohne Raumliste", async () => {
    chat.view = { ...AN, account: false };
    const onsettings = vi.fn();
    render(Chat, { onmode: () => {}, onsettings });
    await fireEvent.click(screen.getByTestId("chat-einrichten"));
    expect(onsettings).toHaveBeenCalledWith("chat");
    expect(screen.queryByRole("region", { name: "Räume" })).toBeNull();
  });

  it("neuer Versuch mit dem Kreispfeil, Fehler sichtbar", async () => {
    chat.view = { ...AN, connection: { state: "failed", reason: "certificate" } };
    vi.mocked(api.chatRetry).mockRejectedValue("Der Tresor ist gesperrt.");
    render(Chat, { onmode: () => {} });
    expect(screen.getByTestId("chat-grund").textContent).toContain("Zertifikat");
    await fireEvent.click(screen.getByTestId("chat-erneut"));
    expect((await screen.findByRole("alert")).textContent).toContain("gesperrt");
  });
});

describe("Einstellungen", () => {
  it("standardmäßig aus: nur der Schalter", async () => {
    vi.mocked(api.chatSettingsGet).mockResolvedValue({ ...EINST, enabled: false });
    vi.mocked(api.chatEnabledSet).mockResolvedValue(EINST);
    render(ChatSettings);
    const an = (await screen.findByTestId("chat-an")) as HTMLInputElement;
    expect(an.checked).toBe(false);
    expect(screen.queryByTestId("chat-adresse")).toBeNull();
    await fireEvent.click(an);
    expect(api.chatEnabledSet).toHaveBeenCalledWith(true);
    expect(await screen.findByTestId("chat-adresse")).toBeTruthy();
  });

  it("mit Passwort anmelden; das Passwort bleibt nicht im Feld", async () => {
    const pw = crypto.randomUUID();
    vi.mocked(api.chatFind).mockResolvedValue({ homeserver: SERVER, user: KONTO.userId, browser: false, password: true });
    vi.mocked(api.chatLogin).mockRejectedValueOnce("Benutzername oder Passwort ist falsch, oder das Konto ist gesperrt.").mockResolvedValue({ ...EINST, account: KONTO });
    render(ChatSettings);
    await screen.findByTestId("chat-adresse");
    await typ("chat-adresse", KONTO.userId);
    await abgabe("chat-adresse");
    const feld = (await screen.findByTestId("chat-passwort")) as HTMLInputElement;
    expect(api.chatFind).toHaveBeenCalledWith(KONTO.userId);
    expect((screen.getByTestId("chat-benutzer") as HTMLInputElement).value).toBe(KONTO.userId);
    await typ("chat-passwort", pw);
    await abgabe("chat-passwort");
    expect((await screen.findByRole("alert")).textContent).toContain("falsch");
    expect(feld.value).toBe("");
    await typ("chat-passwort", pw);
    await abgabe("chat-passwort");
    expect(api.chatLogin).toHaveBeenLastCalledWith(SERVER, KONTO.userId, pw);
    expect((await screen.findByTestId("chat-konto")).textContent).toBe(KONTO.userId);
    expect(screen.queryByTestId("chat-passwort")).toBeNull();
  });

  it("im Browser anmelden, abbrechen möglich", async () => {
    vi.mocked(api.chatFind).mockResolvedValue({ homeserver: SERVER, user: null, browser: true, password: false });
    let fail!: (e: string) => void;
    vi.mocked(api.chatLogin).mockReturnValue(new Promise((_, r) => (fail = r)));
    render(ChatSettings);
    await screen.findByTestId("chat-adresse");
    await typ("chat-adresse", "example.org");
    await abgabe("chat-adresse");
    expect((await screen.findByTestId("chat-im-browser")).textContent).toContain("im Browser");
    expect(api.chatLogin).toHaveBeenCalledWith(SERVER, null, null);
    await fireEvent.click(screen.getByTestId("chat-abbrechen"));
    expect(api.chatLoginCancel).toHaveBeenCalled();
    fail("Die Anmeldung wurde abgebrochen.");
    expect((await screen.findByRole("alert")).textContent).toContain("abgebrochen");
    expect(screen.getByTestId("chat-adresse")).toBeTruthy();
  });

  it("bietet der Server beides an, wählt der Nutzer; nach einem Abbruch wieder", async () => {
    vi.mocked(api.chatFind).mockResolvedValue({ homeserver: SERVER, user: KONTO.userId, browser: true, password: true });
    let fail!: (e: string) => void;
    vi.mocked(api.chatLogin).mockReturnValueOnce(new Promise((_, r) => (fail = r)));
    render(ChatSettings);
    await screen.findByTestId("chat-adresse");
    await typ("chat-adresse", KONTO.userId);
    await abgabe("chat-adresse");
    await screen.findByTestId("chat-passwort");
    expect(api.chatLogin).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByTestId("chat-browser"));
    expect(await screen.findByTestId("chat-im-browser")).toBeTruthy();
    expect(api.chatLogin).toHaveBeenCalledWith(SERVER, KONTO.userId, null);
    fail("Die Anmeldung wurde abgebrochen.");
    expect((await screen.findByRole("alert")).textContent).toContain("abgebrochen");
    // Mit Passwort geht es danach ohne neue Suche weiter.
    const pw = crypto.randomUUID();
    vi.mocked(api.chatLogin).mockResolvedValue({ ...EINST, account: KONTO });
    await typ("chat-passwort", pw);
    await abgabe("chat-passwort");
    expect(api.chatLogin).toHaveBeenLastCalledWith(SERVER, KONTO.userId, pw);
  });

  it("Schließen während der Anmeldung im Browser bricht sie ab", async () => {
    vi.mocked(api.chatFind).mockResolvedValue({ homeserver: SERVER, user: null, browser: true, password: false });
    vi.mocked(api.chatLogin).mockReturnValue(new Promise(() => {}));
    const r = render(ChatSettings);
    await screen.findByTestId("chat-adresse");
    await typ("chat-adresse", "example.org");
    await abgabe("chat-adresse");
    await screen.findByTestId("chat-im-browser");
    r.unmount();
    expect(api.chatLoginCancel).toHaveBeenCalled();
  });

  it("Vorgabe des Relays: Schalter und Server fest", async () => {
    vi.mocked(api.chatSettingsGet).mockResolvedValue({ ...EINST, enabledManaged: true, homeserver: SERVER });
    vi.mocked(api.chatFind).mockRejectedValue("Der Matrix-Server ist nicht erreichbar oder antwortet nicht richtig.");
    render(ChatSettings);
    expect(((await screen.findByTestId("chat-an")) as HTMLInputElement).disabled).toBe(true);
    expect(screen.getByTestId("chat-server-fest").textContent).toContain(SERVER);
    expect(screen.queryByTestId("chat-adresse")).toBeNull();
    await abgabe("chat-weiter");
    expect(api.chatFind).toHaveBeenCalledWith(SERVER);
    expect((await screen.findByRole("alert")).textContent).toContain("nicht erreichbar");
  });

  it("abmelden erst nach Rückfrage; ohne Antwort des Servers mit Hinweis", async () => {
    vi.mocked(api.chatSettingsGet).mockResolvedValue({ ...EINST, account: KONTO });
    vi.mocked(api.chatLogout).mockResolvedValue({ settings: EINST, confirmed: false });
    render(ChatSettings);
    await fireEvent.click(await screen.findByTestId("chat-abmelden"));
    expect(api.chatLogout).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByTestId("chat-abmelden-ja"));
    expect(await screen.findByText(/nicht bestätigt/)).toBeTruthy();
    expect(screen.queryByTestId("chat-konto")).toBeNull();
  });

  it("beendete Sitzung: neu anmelden, ohne die Adresse erneut einzugeben", async () => {
    chat.view = { ...AN, connection: { state: "failed", reason: "signedOut" } };
    vi.mocked(api.chatSettingsGet).mockResolvedValue({ ...EINST, account: KONTO });
    vi.mocked(api.chatFind).mockResolvedValue({ homeserver: SERVER, user: null, browser: false, password: true });
    render(ChatSettings);
    expect((await screen.findByTestId("chat-weiter")).textContent).toBe("Neu anmelden");
    await abgabe("chat-weiter");
    expect(api.chatFind).toHaveBeenCalledWith(SERVER);
    expect(((await screen.findByTestId("chat-benutzer")) as HTMLInputElement).value).toBe(KONTO.userId);
  });

  it("Suche und Speicher: Zeitraum, Grenze und Pause, erst mit Konto", async () => {
    vi.mocked(api.chatSettingsGet).mockResolvedValueOnce(EINST);
    const { unmount } = render(ChatSettings);
    await screen.findByTestId("chat-an");
    expect(screen.queryByTestId("chat-speicher")).toBeNull();
    unmount();
    vi.mocked(api.chatSettingsGet).mockResolvedValue({ ...EINST, account: KONTO });
    render(ChatSettings);
    const grenze = (await screen.findByTestId("chat-speicher")) as HTMLSelectElement;
    expect([...grenze.options].map((o) => o.value)).toEqual(["1", "2", "5", "10", "all"]);
    expect(screen.getByText(/Belegt: 1,4 GB/)).toBeTruthy();
    await fireEvent.change(grenze, { target: { value: "1" } });
    expect(api.chatSearchSet).toHaveBeenLastCalledWith({ range: "6", limit: "1", paused: false });
    await fireEvent.change(screen.getByTestId("chat-zeitraum"), { target: { value: "12" } });
    expect(api.chatSearchSet).toHaveBeenLastCalledWith({ range: "12", limit: "1", paused: false });
    await fireEvent.click(screen.getByTestId("chat-laden-pause"));
    expect(api.chatSearchSet).toHaveBeenLastCalledWith({ range: "12", limit: "1", paused: true });
    expect((await screen.findByTestId("chat-suche-stand")).textContent).toBe("Noch nicht vollständig. Laden angehalten.");
    expect(screen.getByTestId("chat-laden-pause").textContent).toBe("Laden fortsetzen");
  });

  it("nennt, wenn der Chat mehr als die Grenze belegt", async () => {
    vi.mocked(api.chatSettingsGet).mockResolvedValue({ ...EINST, account: KONTO });
    render(ChatSettings);
    await screen.findByTestId("chat-speicher");
    expect(screen.queryByTestId("chat-speicher-ueber")).toBeNull();
    vi.mocked(api.chatSearchSet).mockResolvedValueOnce({ settings: { ...SUCHE.settings, limit: "1" }, progress: { ...SUCHE.progress, over: true } });
    await fireEvent.change(screen.getByTestId("chat-speicher"), { target: { value: "1" } });
    expect((await screen.findByTestId("chat-speicher-ueber")).textContent).toMatch(/mehr als die Grenze/);
    vi.mocked(api.chatSearchSet).mockResolvedValueOnce({ settings: { ...SUCHE.settings, limit: "2" }, progress: { ...SUCHE.progress, tight: true } });
    await fireEvent.change(screen.getByTestId("chat-speicher"), { target: { value: "2" } });
    expect((await screen.findByTestId("chat-speicher-knapp")).textContent).toMatch(/nicht genug Platz/);
    expect(screen.queryByTestId("chat-speicher-ueber")).toBeNull();
  });
});

describe("Chat über den Relay", () => {
  it("geht nur mit Relay und nennt die Folge", async () => {
    vi.mocked(api.chatSettingsGet).mockResolvedValue({ ...EINST, account: KONTO });
    const { unmount } = render(ChatSettings);
    expect(((await screen.findByTestId("chat-relay")) as HTMLInputElement).disabled).toBe(true);
    unmount();
    vi.mocked(api.chatSettingsGet).mockResolvedValue({ ...EINST, account: KONTO, relayAvailable: true });
    vi.mocked(api.chatRelaySet).mockResolvedValue({ ...EINST, account: KONTO, relayAvailable: true, relay: true });
    render(ChatSettings);
    await waitFor(() => expect((screen.getByTestId("chat-relay") as HTMLInputElement).disabled).toBe(false));
    await fireEvent.click(screen.getByTestId("chat-relay"));
    expect(api.chatRelaySet).toHaveBeenCalledWith(true);
    expect(await screen.findByText(/auch keine direkte/)).toBeTruthy();
  });

  it("lässt sich auch ohne nutzbaren Relay wieder ausschalten", async () => {
    vi.mocked(api.chatSettingsGet).mockResolvedValue({ ...EINST, account: KONTO, relay: true });
    render(ChatSettings);
    await waitFor(() => expect((screen.getByTestId("chat-relay") as HTMLInputElement).disabled).toBe(false));
  });
});
