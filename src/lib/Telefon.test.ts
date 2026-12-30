// Telefon: Reiter, Anrufanzeige (entsperrt und gesperrt) und Einstellungen.
// Nur synthetische Daten.
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const ZUGANG = { server: "sip.example.org", port: 5060, transport: "udp" as const, srtp: false, domain: null, username: "200", authUsername: null, displayName: null };
const LEER = { microphone: null, speaker: null, ringer: null };

let onState: ((v: api.PhoneView) => void) | undefined;
let onRelay: ((s: api.RelayStatus) => void) | undefined;
let onLocked: ((r: api.LockReason) => void) | undefined;

vi.mock("./api", async (orig) => {
  const real = await orig<typeof import("./api")>();
  return {
    ...real,
    status: vi.fn(async () => ({ initialized: true, unlocked: false, autoLockMinutes: 15 })),
    hwtokenStatus: vi.fn(async () => ({ factors: [], present: [], systemDialog: false })),
    onLocked: vi.fn(async (cb: (r: api.LockReason) => void) => {
      onLocked = cb;
      return () => {};
    }),
    onPhoneState: vi.fn(async (cb: (v: api.PhoneView) => void) => {
      onState = cb;
      return () => {};
    }),
    onPhoneEnded: vi.fn(async () => () => {}),
    onPhoneHistory: vi.fn(async () => () => {}),
    phoneStatus: vi.fn(),
    phoneAnswer: vi.fn(async () => {}),
    phoneHangup: vi.fn(async () => {}),
    phoneMute: vi.fn(async () => {}),
    phoneKey: vi.fn(async () => {}),
    phoneSecure: vi.fn(async () => {}),
    phoneUnsecured: vi.fn(async () => {}),
    phoneE2eDecline: vi.fn(async () => {}),
    phoneE2eCompared: vi.fn(async () => {}),
    phoneE2eProceed: vi.fn(async () => {}),
    phoneKeyOwn: vi.fn(async () => ({ text: "smc-telefon:1:EIGENER", width: 2, cells: "1001" })),
    phoneDial: vi.fn(async () => {}),
    phoneRetry: vi.fn(async () => {}),
    phoneSettingsGet: vi.fn(),
    phoneAccountSave: vi.fn(),
    phoneAccountRemove: vi.fn(),
    phoneLocalSet: vi.fn(),
    phoneEnabledSet: vi.fn(),
    relayStatus: vi.fn(async () => ({ state: "off", error: null, since: 0 })),
    onRelayStatus: vi.fn(async (cb: (s: api.RelayStatus) => void) => {
      onRelay = cb;
      return () => {};
    }),
    telTake: vi.fn(async () => null),
    phoneDevices: vi.fn(async () => ({ inputs: [{ id: "m1", name: "Headset" }], outputs: [{ id: "l1", name: "Boxen" }] })),
    phoneTestSound: vi.fn(async () => {}),
    phoneContacts: vi.fn(async () => [
      { id: 1, name: "Erika Beispiel", phones: [{ kind: "work", value: "+49 30 123456" }] },
      { id: 2, name: "Max Muster", phones: [{ kind: "cell", value: "0170 9999" }, { kind: "home", value: "030 777" }] },
    ]),
    phoneHistory: vi.fn(async () => [
      { incoming: true, number: "030123456", name: "Erika Beispiel", remoteName: null, at: 1798300000, seconds: 0, outcome: "missed" },
      { incoming: false, number: "", name: null, remoteName: null, at: 1798200000, seconds: 65, outcome: "answered" },
    ]),
    phoneHistoryClear: vi.fn(async () => {}),
  };
});

import * as api from "./api";
import App from "../App.svelte";
import CallOverlay from "./CallOverlay.svelte";
import ModeSwitch from "./ModeSwitch.svelte";
import Phone from "./Phone.svelte";
import { duration, phone } from "./telephony.svelte";
import PhoneSettings from "./PhoneSettings.svelte";
import PhoneStatus from "./PhoneStatus.svelte";

const BEREIT: api.PhoneView = { enabled: true, configured: true, account: true, registration: { state: "online" }, call: null };
const ANRUF: api.PhoneCall = { id: 7, incoming: true, number: "+4930123456", name: "Erika Beispiel", remoteName: "Netzname", phase: "incoming", since: null, muted: false, encrypted: false, e2e: { state: "off" as const }, unchecked: false };
const EINST: api.PhoneSettings = { enabled: true, enabledManaged: false, account: ZUGANG, managed: false, locked: true, lockedAvailable: true, devices: LEER };

beforeEach(() => {
  vi.clearAllMocks();
  onState = onLocked = undefined;
  phone.view = structuredClone(BEREIT);
  phone.retryError = "";
  vi.mocked(api.phoneStatus).mockResolvedValue(BEREIT);
  vi.mocked(api.phoneSettingsGet).mockResolvedValue(EINST);
  vi.mocked(api.phoneLocalSet).mockImplementation(async (locked, devices) => ({ ...EINST, locked, devices }));
});
afterEach(cleanup);

describe("Anrufanzeige", () => {
  it("eingehend: Name und Nummer, annehmen und ablehnen, kein Fokus", async () => {
    render(CallOverlay);
    expect(screen.queryByTestId("anruf")).toBeNull();
    phone.view = { ...BEREIT, call: ANRUF };
    expect((await screen.findByTestId("anruf-wer")).textContent).toBe("Erika Beispiel");
    expect(screen.getByTestId("anruf").textContent).toContain("+4930123456");
    expect(screen.getByTestId("anruf").contains(document.activeElement)).toBe(false);
    await fireEvent.click(screen.getByTestId("anruf-annehmen"));
    expect(api.phoneAnswer).toHaveBeenCalledWith(7);
    await fireEvent.click(screen.getByTestId("anruf-ablehnen"));
    expect(api.phoneHangup).toHaveBeenCalledWith(7);
  });

  it("Fehler beim Annehmen (kein Mikrofon) wird gezeigt, es klingelt weiter", async () => {
    vi.mocked(api.phoneAnswer).mockRejectedValueOnce("Das Mikrofon lässt sich nicht öffnen.");
    phone.view = { ...BEREIT, call: { ...ANRUF, name: null } };
    render(CallOverlay);
    expect(screen.getByTestId("anruf").textContent).toContain("laut Netz „Netzname“");
    await fireEvent.click(screen.getByTestId("anruf-annehmen"));
    await waitFor(() => expect(screen.getByTestId("anruf").textContent).toContain("Mikrofon lässt sich nicht öffnen"));
    expect(screen.getByTestId("anruf-annehmen")).toBeTruthy();
  });

  it("Gespräch: Dauer, stumm, Tasten, auflegen", async () => {
    phone.view = { ...BEREIT, call: { ...ANRUF, phase: "active", since: Math.floor(Date.now() / 1000) - 65 } };
    render(CallOverlay);
    expect(screen.getByTestId("anruf-status").textContent).toMatch(/^1:0[5-7]$/);
    await fireEvent.click(screen.getByTestId("anruf-stumm"));
    expect(api.phoneMute).toHaveBeenCalledWith(7, true);
    await fireEvent.click(screen.getByTestId("anruf-tasten"));
    await fireEvent.click(within(screen.getByRole("group", { name: "Tastenwahl" })).getByRole("button", { name: "5" }));
    expect(api.phoneKey).toHaveBeenCalledWith(7, "5");
    await fireEvent.click(screen.getByTestId("anruf-auflegen"));
    expect(api.phoneHangup).toHaveBeenCalledWith(7);
    expect(duration(3725)).toBe("1:02:05");
  });

  it("gesperrt: Anruf erscheint mit Nummer; beim Sperren verschwindet der Name sofort", async () => {
    render(App);
    await screen.findByText("Gesperrt");
    await waitFor(() => expect(onState).toBeTruthy());
    onState!({ ...BEREIT, call: { ...ANRUF, name: null, remoteName: null } });
    expect((await screen.findByTestId("anruf-wer")).textContent).toBe("+4930123456");
    await fireEvent.click(screen.getByTestId("anruf-annehmen"));
    expect(api.phoneAnswer).toHaveBeenCalledWith(7);

    onState!({ ...BEREIT, call: ANRUF });
    await waitFor(() => expect(screen.getByTestId("anruf-wer").textContent).toBe("Erika Beispiel"));
    // Kern antwortet nicht: Der Name muss trotzdem weg sein.
    vi.mocked(api.phoneStatus).mockReturnValue(new Promise(() => {}));
    onLocked!("manual");
    await waitFor(() => expect(screen.getByTestId("anruf-wer").textContent).toBe("+4930123456"));
    expect(document.body.textContent).not.toContain("Erika");
    expect(document.body.textContent).not.toContain("Netzname");
  });
});

describe("Reiter Telefon", () => {
  const go = () => render(Phone, { onmode: () => {} });

  it("Anrufliste und Kontakte mit Anrufknopf", async () => {
    go();
    const rows = await screen.findAllByTestId("telefon-anruf");
    expect(rows[0]!.textContent).toContain("Verpasst");
    expect(rows[1]!.textContent).toContain("Unbekannte Nummer");
    expect(within(rows[1]!).queryByRole("button")).toBeNull();
    await fireEvent.click(within(rows[0]!).getByRole("button", { name: "Erika Beispiel anrufen" }));
    expect(api.phoneDial).toHaveBeenCalledWith("030123456");
    await fireEvent.click(screen.getByTestId("telefon-kontakte"));
    await fireEvent.click(await screen.findByRole("button", { name: "Max Muster (Privat) anrufen" }));
    expect(api.phoneDial).toHaveBeenLastCalledWith("030 777");
  });

  it("unbekannte Nummern, gewählte wie eingegangene, lassen sich speichern", async () => {
    const anruf = { name: null, remoteName: null, at: 1798300000, seconds: 0 };
    vi.mocked(api.phoneHistory).mockResolvedValue([
      { ...anruf, incoming: true, number: "030111111", remoteName: "Netzname", outcome: "missed" },
      { ...anruf, incoming: false, number: "030222222", outcome: "busy" },
      { ...anruf, incoming: true, number: "030123456", name: "Erika Beispiel", outcome: "missed" },
      { ...anruf, incoming: true, number: "", outcome: "missed" },
    ]);
    vi.spyOn(api, "davListCollections").mockResolvedValue([]);
    vi.spyOn(api, "davContacts").mockResolvedValue([]);
    go();
    await screen.findAllByTestId("telefon-anruf");
    expect(screen.getAllByTestId("nummer-speichern").map((b) => b.getAttribute("aria-label"))).toEqual([
      "030111111 als Kontakt speichern",
      "030222222 als Kontakt speichern",
    ]);
    await fireEvent.click(screen.getAllByTestId("nummer-speichern")[1]!);
    expect(await screen.findByTestId("kontakt-speichern")).toBeTruthy();
    expect(api.phoneDial).not.toHaveBeenCalled();
  });

  it("wählt eine Nummer oder den eindeutigen Kontakt", async () => {
    go();
    await screen.findAllByTestId("telefon-anruf");
    const f = screen.getByTestId("telefon-nummer");
    await fireEvent.click(within(screen.getByRole("group", { name: "Wähltasten" })).getByRole("button", { name: "1" }));
    await fireEvent.click(within(screen.getByRole("group", { name: "Wähltasten" })).getByRole("button", { name: "0" }));
    await fireEvent.click(screen.getByTestId("telefon-anrufen"));
    expect(api.phoneDial).toHaveBeenLastCalledWith("10");
    await fireEvent.input(f, { target: { value: "erika" } });
    await fireEvent.click(screen.getByTestId("telefon-anrufen"));
    expect(api.phoneDial).toHaveBeenLastCalledWith("+49 30 123456");
  });

  it("ohne Anmeldung kein Anruf; ohne Zugang führt der Knopf in die Einstellungen", async () => {
    phone.view = { ...BEREIT, registration: { state: "failed", rejected: true, reason: "Anmeldung abgelehnt." } };
    const r = go();
    await fireEvent.input(await screen.findByTestId("telefon-nummer"), { target: { value: "110" } });
    expect((screen.getByTestId("telefon-anrufen") as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByTestId("sip-grund").textContent).toContain("Anmeldung abgelehnt.");
    r.unmount();

    phone.view = { enabled: true, configured: false, account: false, registration: { state: "off" }, call: null };
    vi.mocked(api.phoneSettingsGet).mockResolvedValue({ ...EINST, account: null });
    const onsettings = vi.fn();
    render(Phone, { onmode: () => {}, onsettings });
    await fireEvent.click(await screen.findByTestId("telefon-einrichten"));
    expect(onsettings).toHaveBeenCalledWith("telefon");
  });
});

describe("SIP-Status", () => {
  const dot = () => screen.getByTestId("sip-status").querySelector(".dot")!;

  it("grün nur bei bestätigter Anmeldung, sonst gelb oder rot, immer mit Text", async () => {
    render(PhoneStatus);
    expect(screen.getByTestId("sip-status").textContent!.trim()).toBe("SIP verbunden");
    expect(dot().classList.contains("ok")).toBe(true);
    expect(screen.queryByTestId("sip-erneut")).toBeNull();

    phone.view = { ...BEREIT, registration: { state: "connecting" } };
    await waitFor(() => expect(screen.getByTestId("sip-status").textContent).toContain("SIP verbindet"));
    expect(dot().classList.contains("wait")).toBe(true);

    for (const view of [
      { ...BEREIT, registration: { state: "off" } },
      { ...BEREIT, configured: false, registration: { state: "off" } },
    ] as api.PhoneView[]) {
      phone.view = view;
      await waitFor(() => expect(screen.getByTestId("sip-status").textContent).toContain("SIP getrennt"));
      expect(dot().classList.contains("bad")).toBe(true);
    }
  });

  it("Störung: Grund und erneuter Versuch, dessen Fehler sichtbar wird", async () => {
    phone.view = { ...BEREIT, registration: { state: "failed", rejected: false, reason: "Der SIP-Server antwortet nicht." } };
    vi.mocked(api.phoneRetry).mockRejectedValueOnce("Das Telefon läuft nicht.");
    render(PhoneStatus);
    expect(screen.getByTestId("sip-grund").textContent).toContain("Der SIP-Server antwortet nicht.");
    expect(dot().classList.contains("bad")).toBe(true);
    await fireEvent.click(screen.getByTestId("sip-erneut"));
    expect((await screen.findByRole("alert")).textContent).toBe("Das Telefon läuft nicht.");
  });

  it("steht statt des Relay-Status links unten im Telefon, nicht unter den Wähltasten, und in den Einstellungen", async () => {
    const r = render(Phone, { onmode: () => {} });
    await screen.findByRole("group", { name: "Wähltasten" });
    const side = screen.getByRole("complementary", { name: "Telefon" });
    // getByTestId schlägt bei mehreren Treffern fehl: Der Status steht genau einmal da.
    expect(side.lastElementChild!.contains(screen.getByTestId("sip-status"))).toBe(true);
    expect(screen.getByTestId("sip-status").getAttribute("role")).toBe("status");
    expect(screen.getByRole("region", { name: "Wählen" }).textContent).not.toContain("SIP");
    expect(screen.queryByTestId("relay-status")).toBeNull();
    expect(r.container.textContent).not.toContain("Relay");
    r.unmount();
    render(PhoneSettings);
    expect((await screen.findByTestId("sip-status")).textContent).toContain("SIP verbunden");
  });

  it("Störung im Telefon: Grund über der Fußzeile, Kreispfeil neben dem Status, Fehler sichtbar, danach wieder weg", async () => {
    const reason = "Der SIP-Server lehnt die Anmeldung ab. ".repeat(6).trim();
    phone.view = { ...BEREIT, registration: { state: "failed", rejected: true, reason } };
    vi.mocked(api.phoneRetry).mockRejectedValueOnce("Das Telefon läuft nicht.");
    render(Phone, { onmode: () => {} });
    const side = screen.getByRole("complementary", { name: "Telefon" });
    const foot = side.lastElementChild!;
    expect(foot.textContent!.trim()).toBe("SIP getrennt");
    expect(dot().classList.contains("bad")).toBe(true);
    const box = foot.previousElementSibling!;
    expect(box.textContent).toContain(reason);
    const again = within(foot as HTMLElement).getByRole("button", { name: "Erneut versuchen" });
    expect(again.textContent!.trim()).toBe("");
    expect(again.querySelector("svg")).toBeTruthy();
    expect(again.title).toBe("Erneut versuchen");
    await fireEvent.click(again);
    expect((await within(box as HTMLElement).findByRole("alert")).textContent).toBe("Das Telefon läuft nicht.");
    phone.view = structuredClone(BEREIT);
    await waitFor(() => expect(box.textContent!.trim()).toBe(""));
    expect(foot.textContent).toContain("SIP verbunden");
  });

  it("ohne Zugang: grauer Punkt mit Text, kein Grund und kein Knopf", async () => {
    vi.mocked(api.phoneSettingsGet).mockResolvedValue({ ...EINST, account: null });
    phone.view = { enabled: true, configured: false, account: false, registration: { state: "off" }, call: null };
    render(Phone, { onmode: () => {} });
    expect(screen.getByTestId("sip-status").textContent!.trim()).toBe("Kein SIP-Zugang");
    expect(dot().classList.contains("neutral")).toBe(true);
    expect(screen.getByTestId("sip-grund").textContent!.trim()).toBe("");
    expect(screen.queryByTestId("sip-erneut")).toBeNull();
  });

  it("gesperrt: Zustand beim Master-Passwort, ohne Knopf", async () => {
    render(App);
    await screen.findByText("Gesperrt");
    expect((await screen.findByTestId("sip-status")).textContent!.trim()).toBe("SIP verbunden");
    await waitFor(() => expect(onState).toBeTruthy());
    onState!({ ...BEREIT, registration: { state: "failed", rejected: false, reason: "Der SIP-Server antwortet nicht." } });
    await waitFor(() => expect(screen.getByTestId("sip-grund").textContent).toContain("Der SIP-Server antwortet nicht."));
    expect(screen.queryByTestId("sip-erneut")).toBeNull();
    // Beim Sperren abgemeldet: nie grün, auch ohne neue Meldung zur Anmeldung.
    onState!({ ...BEREIT, configured: false });
    await waitFor(() => expect(screen.getByTestId("sip-grund").textContent).toContain("Im gesperrten Zustand"));
    expect(dot().classList.contains("bad")).toBe(true);
    onState!({ ...BEREIT, configured: false, account: false });
    await waitFor(() => expect(screen.queryByTestId("sip-status")).toBeNull());
  });

  it("gesperrt: Telefon und Relay nebeneinander, nur eingeschaltete, ohne Adresse und Grund des Relays", async () => {
    render(App);
    await screen.findByText("Gesperrt");
    await waitFor(() => expect(onState && onRelay).toBeTruthy());
    const box = screen.getByTestId("sperre-status");
    expect(within(box).getByTestId("sip-status").textContent).toContain("SIP verbunden");
    expect(within(box).queryByTestId("relay-status")).toBeNull();
    onRelay!({ state: "connected", error: null, since: 0 });
    expect((await within(box).findByTestId("relay-status")).textContent).toContain("Relay verbunden");
    onRelay!({ state: "disconnected", error: "relay.example.org antwortet nicht", since: 0 });
    await waitFor(() => expect(box.textContent).toContain("Relay getrennt"));
    expect(box.innerHTML).not.toContain("relay.example.org");
    // Telefon ausgeblendet: nur noch der Relay.
    onState!({ ...BEREIT, enabled: false, configured: false, account: false });
    await waitFor(() => expect(within(box).queryByTestId("sip-status")).toBeNull());
    expect(within(box).getByTestId("relay-status")).toBeTruthy();
  });

  it("ausgeblendet: kein Reiter Telefon, Pfeiltasten überspringen ihn", async () => {
    const onmode = vi.fn();
    phone.view = { ...BEREIT, enabled: false, configured: false, account: false };
    render(ModeSwitch, { mode: "contacts", onmode });
    expect(screen.getAllByRole("tab").map((t) => t.textContent!.trim())).toEqual(["Mail", "Kalender", "Kontakte"]);
    await fireEvent.keyDown(screen.getByRole("tablist"), { key: "ArrowRight" });
    expect(onmode).toHaveBeenCalledWith("mail");
    phone.view = structuredClone(BEREIT);
    await screen.findByRole("tab", { name: "Telefon" });
  });

  it("Navigation: Punkt am Reiter Telefon in jedem Bereich, nur mit Zugang", async () => {
    render(ModeSwitch, { mode: "mail", onmode: () => {} });
    const tab = screen.getByRole("tab", { name: "Telefon" });
    const point = () => screen.getByTestId("sip-punkt").querySelector(".dot")!;
    expect(point().classList.contains("ok")).toBe(true);
    expect(tab.title).toContain("SIP verbunden");
    phone.view = { ...BEREIT, registration: { state: "connecting" } };
    await waitFor(() => expect(point().classList.contains("wait")).toBe(true));
    expect(tab.title).toContain("SIP verbindet");
    phone.view = { ...BEREIT, registration: { state: "failed", rejected: false, reason: "x" } };
    await waitFor(() => expect(point().classList.contains("bad")).toBe(true));
    expect(tab.title).toContain("SIP getrennt");
    phone.view = { ...BEREIT, configured: false, account: false };
    await waitFor(() => expect(screen.queryByTestId("sip-punkt")).toBeNull());
    expect(tab.title).not.toContain("SIP");
  });

  it("ohne eingerichteten Zugang kein Status in den Einstellungen", async () => {
    vi.mocked(api.phoneSettingsGet).mockResolvedValue({ ...EINST, account: null });
    render(PhoneSettings);
    await screen.findByTestId("telefon-server");
    expect(screen.queryByTestId("sip-status")).toBeNull();
  });
});

describe("Einstellungen", () => {
  it("speichert den Zugang, ohne Auswahl mit TLS; das Passwort bleibt nicht im Feld", async () => {
    vi.mocked(api.phoneSettingsGet).mockResolvedValue({ ...EINST, account: null });
    vi.mocked(api.phoneAccountSave).mockResolvedValue(EINST);
    render(PhoneSettings);
    const set = async (id: string, value: string) => fireEvent.input(await screen.findByTestId(id), { target: { value } });
    const pw = Math.random().toString(36);
    await set("telefon-server", "sip.example.org");
    await set("telefon-benutzer", "200");
    await set("telefon-passwort", pw);
    await waitFor(() => expect((screen.getByTestId("telefon-speichern") as HTMLButtonElement).disabled).toBe(false));
    await fireEvent.click(screen.getByTestId("telefon-speichern"));
    await waitFor(() => expect(api.phoneAccountSave).toHaveBeenCalledWith({ ...ZUGANG, transport: "tls", port: 5061 }, pw));
    expect((screen.getByTestId("telefon-passwort") as HTMLInputElement).value).toBe("");
  });

  it("TLS wechselt den Standardport, SRTP gibt es nur mit TLS, das Passwort wird neu verlangt", async () => {
    vi.mocked(api.phoneSettingsGet).mockResolvedValue(EINST);
    vi.mocked(api.phoneAccountSave).mockResolvedValue(EINST);
    render(PhoneSettings);
    const field = (id: string) => screen.getByTestId(id) as HTMLInputElement;
    const pick = (value: string) => fireEvent.change(field("telefon-verbindung"), { target: { value } });
    await screen.findByTestId("telefon-verbindung");
    expect([field("telefon-srtp").disabled, field("telefon-passwort").required]).toEqual([true, false]);
    // TCP ist so offen wie UDP: gleiches Passwort, gleicher Port.
    await pick("tcp");
    expect([field("telefon-port").value, field("telefon-passwort").required]).toEqual(["5060", false]);
    await pick("tls");
    expect([field("telefon-port").value, field("telefon-passwort").required]).toEqual(["5061", true]);
    expect(field("telefon-passwort").placeholder).toContain("neu eingeben");
    await fireEvent.click(field("telefon-srtp"));
    const pw = Math.random().toString(36);
    await fireEvent.input(field("telefon-passwort"), { target: { value: pw } });
    await waitFor(() => expect((screen.getByTestId("telefon-speichern") as HTMLButtonElement).disabled).toBe(false));
    await fireEvent.click(screen.getByTestId("telefon-speichern"));
    await waitFor(() => expect(api.phoneAccountSave).toHaveBeenCalledWith({ ...ZUGANG, transport: "tls", port: 5061, srtp: true }, pw));

    // Zurück auf UDP: SRTP fällt weg, ein eigener Port bleibt.
    await waitFor(() => expect(field("telefon-verbindung").value).toBe("udp"));
    await pick("tls");
    await fireEvent.click(field("telefon-srtp"));
    await fireEvent.input(field("telefon-port"), { target: { value: "443" } });
    await pick("udp");
    expect([field("telefon-srtp").checked, field("telefon-port").value]).toEqual([false, "443"]);
  });

  it("nennt den Schutz der Verbindung, auch bei Vorgabe durch den Relay", async () => {
    const tls = { ...ZUGANG, transport: "tls" as const, port: 5061 };
    vi.mocked(api.phoneSettingsGet).mockResolvedValue({ ...EINST, managed: true, account: tls });
    const { unmount } = render(PhoneSettings);
    expect((await screen.findByTestId("telefon-verbindung-fest")).textContent).toBe("TLS");
    expect(screen.queryByTestId("telefon-verbindung")).toBeNull();
    expect(screen.getByText(/das Gespräch nicht/)).toBeTruthy();
    unmount();
    vi.mocked(api.phoneSettingsGet).mockResolvedValue({ ...EINST, managed: true, account: { ...tls, srtp: true } });
    render(PhoneSettings);
    expect(await screen.findByText(/Gespräche sind bis zum Anbieter verschlüsselt/)).toBeTruthy();
  });

  it("zeigt nur ein verschlüsseltes Gespräch als verschlüsselt an", async () => {
    const active = { ...ANRUF, phase: "active" as const, since: 1 };
    phone.view = { ...BEREIT, call: active };
    render(CallOverlay);
    expect(screen.queryByTestId("anruf-verschluesselt")).toBeNull();
    phone.view = { ...BEREIT, call: { ...active, encrypted: true } };
    expect((await screen.findByTestId("anruf-verschluesselt")).textContent).toContain("bis zum Anbieter");
  });

  it("Ende-zu-Ende: im Gespräch einschalten, Code nur bei bestehender Verschlüsselung", async () => {
    const active = { ...ANRUF, phase: "active" as const, since: 1, encrypted: true };
    const show = (e2e: api.CallE2e) => (phone.view = { ...BEREIT, call: { ...active, e2e } });
    // Beim Klingeln gibt es nichts zu verschlüsseln.
    phone.view = { ...BEREIT, call: { ...ANRUF } };
    render(CallOverlay);
    expect(screen.queryByTestId("anruf-e2e-an")).toBeNull();
    show({ state: "off" });
    await fireEvent.click(await screen.findByTestId("anruf-e2e-an"));
    expect(api.phoneSecure).toHaveBeenCalledWith(active.id);
    show({ state: "pending", held: false });
    expect((await screen.findByTestId("anruf-e2e")).textContent).toContain("Gegenseite muss zustimmen");
    await fireEvent.click(screen.getByTestId("anruf-e2e-ohne"));
    expect(api.phoneUnsecured).toHaveBeenCalledWith(active.id);
    show({ state: "pending", held: true });
    await waitFor(() => expect(screen.getByTestId("anruf-e2e").textContent).toContain("Mikrofon ist solange aus"));
    expect([screen.queryByTestId("anruf-code"), screen.queryByTestId("anruf-e2e-an")]).toEqual([null, null]);
    show({ state: "active", code: "1234 5678 9012", verified: false, peer: "new", held: false });
    expect((await screen.findByTestId("anruf-code")).textContent).toBe("1234 5678 9012");
    // Der schwächere Hinweis entfällt.
    expect(screen.queryByTestId("anruf-verschluesselt")).toBeNull();
    show({ state: "broken", code: "1234 5678 9012" });
    await waitFor(() => expect(screen.getByTestId("anruf-e2e").textContent).toContain("gestört"));
    expect(screen.queryByTestId("anruf-code")).toBeNull();
  });

  it("Ende-zu-Ende: erst der bestätigte Code gilt als geprüft, ein abweichender bricht sichtbar ab", async () => {
    const active = { ...ANRUF, phase: "active" as const, since: 1 };
    const show = (e2e: api.CallE2e) => (phone.view = { ...BEREIT, call: { ...active, e2e } });
    const code = "1234 5678 9012";
    show({ state: "active", code, verified: false, peer: "new", held: false });
    render(CallOverlay);
    const box = () => screen.getByTestId("anruf-e2e");
    expect(box().textContent).toContain("noch nicht verglichen");
    expect(box().textContent).not.toContain("bestätigt");
    expect(box().classList.contains("ok")).toBe(false);
    await fireEvent.click(screen.getByTestId("anruf-code-gleich"));
    expect(api.phoneE2eCompared).toHaveBeenLastCalledWith(active.id, code, true);
    // Den Zustand meldet der Kern, nicht der Knopf.
    expect(box().classList.contains("ok")).toBe(false);
    await fireEvent.click(screen.getByTestId("anruf-code-anders"));
    expect(api.phoneE2eCompared).toHaveBeenLastCalledWith(active.id, code, false);
    show({ state: "active", code, verified: true, peer: "new", held: false });
    await waitFor(() => expect(box().textContent).toContain("Code bestätigt"));
    expect(box().classList.contains("ok")).toBe(true);
    expect(screen.queryByTestId("anruf-code-gleich")).toBeNull();
    show({ state: "mismatch" });
    await waitFor(() => expect(box().textContent).toContain("Abgebrochen: Code weicht ab"));
    expect(box().textContent).toContain("Mikrofon ist aus");
    // Kein Weg zurück, nur auflegen.
    for (const id of ["anruf-e2e-ohne", "anruf-e2e-erneut", "anruf-e2e-an", "anruf-code"]) expect(screen.queryByTestId(id)).toBeNull();
    expect(screen.getByTestId("anruf-auflegen")).toBeTruthy();
  });

  it("Schlüssel des Kontakts: von selbst bestätigt; anderer oder keiner hält das Mikrofon an", async () => {
    const active = { ...ANRUF, phase: "active" as const, since: 1 };
    const show = (peer: api.CallPeer, verified: boolean, held: boolean) =>
      (phone.view = { ...BEREIT, call: { ...active, e2e: { state: "active", code: "1 2 3", verified, peer, held } } });
    show("known", true, false);
    render(CallOverlay);
    const box = () => screen.getByTestId("anruf-e2e");
    expect(box().textContent).toContain("Schlüssel bestätigt");
    expect(box().classList.contains("ok")).toBe(true);
    expect(screen.queryByTestId("anruf-code-gleich")).toBeNull();
    for (const [peer, text] of [["other", "Anderer Schlüssel"], ["missing", "nicht ausgewiesen"]] as const) {
      show(peer, false, true);
      await waitFor(() => expect(box().textContent).toContain(text));
      expect(box().textContent).toContain("Mikrofon ist aus");
      expect(box().classList.contains("bad")).toBe(true);
      expect(screen.queryByTestId("anruf-code-gleich")).toBeNull();
      await fireEvent.click(screen.getByTestId("anruf-schluessel-trotzdem"));
      expect(api.phoneE2eProceed).toHaveBeenLastCalledWith(7, "1 2 3");
      // Danach muss der Code verglichen werden.
      show(peer, false, false);
      expect(await screen.findByTestId("anruf-code-gleich")).toBeTruthy();
      expect(box().textContent).toContain("noch nicht verglichen");
    }
  });

  it("Anfrage der Gegenseite: zustimmen oder ablehnen", async () => {
    const active = { ...ANRUF, phase: "active" as const, since: 1, e2e: { state: "asked" as const } };
    phone.view = { ...BEREIT, call: active };
    render(CallOverlay);
    expect(screen.getByTestId("anruf-e2e").textContent).toContain("Gegenseite möchte");
    expect(api.phoneSecure).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByTestId("anruf-e2e-ablehnen"));
    expect(api.phoneE2eDecline).toHaveBeenCalledWith(active.id);
    expect(api.phoneSecure).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByTestId("anruf-e2e-zustimmen"));
    expect(api.phoneSecure).toHaveBeenCalledWith(active.id);
  });

  it("Tasten sind gesperrt, solange der Ton nicht lesbar hinausgehen darf", async () => {
    const active = { ...ANRUF, phase: "active" as const, since: 1 };
    const show = (e2e: api.CallE2e) => (phone.view = { ...BEREIT, call: { ...active, e2e } });
    show({ state: "off" });
    render(CallOverlay);
    await fireEvent.click(screen.getByTestId("anruf-tasten"));
    const five = () => screen.getByRole("button", { name: "5" }) as HTMLButtonElement;
    expect(five().disabled).toBe(false);
    for (const e of [
      { state: "pending", held: true },
      { state: "active", code: "1 2 3", verified: true, peer: "new", held: false },
      { state: "failed" },
      { state: "mismatch" },
    ] as api.CallE2e[]) {
      show(e);
      await waitFor(() => expect(five().disabled).toBe(true));
      expect(screen.getByTestId("anruf-tasten-gesperrt").textContent).toContain("Anbieter");
      show({ state: "off" });
      await waitFor(() => expect(five().disabled).toBe(false));
    }
  });

  it("Ende-zu-Ende schlägt fehl: Mikrofon aus, bis der Nutzer entscheidet", async () => {
    const active = { ...ANRUF, phase: "active" as const, since: 1 };
    phone.view = { ...BEREIT, call: { ...active, e2e: { state: "failed" } } };
    render(CallOverlay);
    expect(screen.getByTestId("anruf-e2e").textContent).toContain("Mikrofon ist aus");
    expect(screen.getByTestId("anruf-e2e").textContent).not.toContain("nicht prüfen");
    await fireEvent.click(screen.getByTestId("anruf-e2e-erneut"));
    expect(api.phoneSecure).toHaveBeenCalledWith(active.id);
    expect(api.phoneUnsecured).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByTestId("anruf-e2e-ohne"));
    expect(api.phoneUnsecured).toHaveBeenCalledWith(active.id);
    // Gesperrt angenommen: Der Grund steht dabei.
    phone.view = { ...BEREIT, call: { ...active, unchecked: true, e2e: { state: "pending", held: true } } };
    await waitFor(() => expect(screen.getByTestId("anruf-e2e").textContent).toContain("nicht prüfen"));
  });

  it("vom Relay vorgegeben: keine Eingabefelder, Tongeräte bleiben wählbar", async () => {
    vi.mocked(api.phoneSettingsGet).mockResolvedValue({ ...EINST, managed: true });
    render(PhoneSettings);
    expect((await screen.findByTestId("telefon-verwaltet")).textContent).toContain("nicht änderbar");
    for (const id of ["telefon-server", "telefon-passwort", "telefon-speichern", "telefon-entfernen"]) {
      expect(screen.queryByTestId(id)).toBeNull();
    }
    await screen.findByRole("option", { name: "Headset" });
    await waitFor(() => expect((screen.getByTestId("telefon-microphone") as HTMLSelectElement).disabled).toBe(false));
    await fireEvent.change(screen.getByTestId("telefon-microphone"), { target: { value: "m1" } });
    expect(api.phoneLocalSet).toHaveBeenCalledWith(true, { ...LEER, microphone: "m1" });
  });

  it("abgezogenes Gerät und fehlender Schlüsselbund werden erklärt", async () => {
    vi.mocked(api.phoneSettingsGet).mockResolvedValue({ ...EINST, lockedAvailable: false, devices: { ...LEER, speaker: "weg" } });
    render(PhoneSettings);
    expect(await screen.findByRole("option", { name: "Nicht angeschlossen" })).toBeTruthy();
    const box = screen.getByTestId("telefon-gesperrt") as HTMLInputElement;
    expect([box.checked, box.disabled]).toEqual([false, true]);
  });
});

describe("Telefon ein- und ausschalten", () => {
  it("Ausschalten lässt nur den Schalter stehen, Einschalten bringt alles zurück", async () => {
    vi.mocked(api.phoneEnabledSet).mockImplementation(async (enabled) => ({ ...EINST, enabled }));
    render(PhoneSettings);
    const box = (await screen.findByTestId("telefon-an")) as HTMLInputElement;
    await waitFor(() => expect(box.disabled).toBe(false));
    expect(box.checked).toBe(true);
    expect(screen.getByTestId("telefon-server")).toBeTruthy();
    await fireEvent.click(box);
    expect(api.phoneEnabledSet).toHaveBeenCalledWith(false);
    await waitFor(() => expect(screen.queryByTestId("telefon-server")).toBeNull());
    await waitFor(() => expect(box.disabled).toBe(false));
    await fireEvent.click(box);
    expect(await screen.findByTestId("telefon-server")).toBeTruthy();
  });

  it("vom Relay vorgegeben: gekennzeichnet und nicht änderbar", async () => {
    vi.mocked(api.phoneSettingsGet).mockResolvedValue({ ...EINST, enabled: false, enabledManaged: true });
    render(PhoneSettings);
    expect(await screen.findByTestId("telefon-an-verwaltet")).toBeTruthy();
    const box = screen.getByTestId("telefon-an") as HTMLInputElement;
    expect([box.checked, box.disabled]).toEqual([false, true]);
  });

  it("schlägt das Speichern fehl, steht der Grund da", async () => {
    vi.mocked(api.phoneEnabledSet).mockRejectedValue("Die Einstellung konnte nicht gespeichert werden.");
    render(PhoneSettings);
    const box = (await screen.findByTestId("telefon-an")) as HTMLInputElement;
    await waitFor(() => expect(box.disabled).toBe(false));
    await fireEvent.click(box);
    expect((await screen.findByRole("alert")).textContent).toContain("nicht gespeichert");
    expect(screen.getByTestId("telefon-server")).toBeTruthy();
  });
});
