// Meetling: An- und Abmelden in den Einstellungen, Konferenz im Termin
// erstellen und einbinden. Nur synthetische Daten.
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const AB = { url: null, name: null, window: true };
const AN = { url: "https://meet.example.org/", name: "Erika Beispiel", window: true };
const KONF = {
  url: "https://meet.example.org/join/a1",
  editUrl: null,
  text: "Meetling-Konferenz\nTeilnehmen: https://meet.example.org/join/a1",
  location: "Meetling Konferenz",
};
const kalender = [{ id: 1, accountId: "d1", kind: "calendar", name: "Arbeit", color: "#0a64d8", enabled: true, count: 1, local: false, readonly: false }];

vi.mock("./api", async (orig) => {
  const real = await orig<typeof import("./api")>();
  return {
    ...real,
    davSaveEvent: vi.fn(async () => ({ id: 7, outcome: "sent" })),
    meetlingGet: vi.fn(),
    meetlingLogin: vi.fn(),
    meetlingLoginReturn: vi.fn(async () => {}),
    meetlingLoginCancel: vi.fn(async () => {}),
    meetlingLoginBrowser: vi.fn(async () => {}),
    meetlingLoginPaste: vi.fn(),
    meetlingLogout: vi.fn(),
    meetlingServers: vi.fn(),
    meetlingCreate: vi.fn(),
  };
});

import * as api from "./api";
import EventPanel from "./EventPanel.svelte";
import MeetlingSettings from "./MeetlingSettings.svelte";
import Settings from "./Settings.svelte";

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(api.meetlingGet).mockResolvedValue(AN);
  vi.mocked(api.meetlingServers).mockResolvedValue([{ id: "1", name: "Haupt" }]);
  vi.mocked(api.meetlingCreate).mockResolvedValue(KONF);
});
afterEach(cleanup);

/** Versprechen, das der Test selbst auflöst. */
function offen<T>() {
  let ok!: (v: T) => void;
  const p = new Promise<T>((r) => (ok = r));
  return { p, ok };
}

describe("Einstellungen", () => {
  const adresse = async (v = "meet.example.org") =>
    fireEvent.input(await screen.findByTestId("meetling-adresse"), { target: { value: v } });

  it("eigener Reiter Meetling, nicht im Reiter Kalender", async () => {
    render(Settings, { autoLockMinutes: 15 });
    await fireEvent.click(screen.getByRole("tab", { name: "Meetling" }));
    expect(await screen.findByTestId("meetling-name")).toBeTruthy();
    await fireEvent.click(screen.getByRole("tab", { name: "Kalender" }));
    expect(screen.queryByTestId("meetling-name")).toBeNull();
  });

  it("meldet über das Fenster an; Rückkehr und Abbruch währenddessen", async () => {
    vi.mocked(api.meetlingGet).mockResolvedValue(AB);
    const o = offen<api.MeetlingStatus>();
    vi.mocked(api.meetlingLogin).mockReturnValue(o.p);
    render(MeetlingSettings);
    await adresse();
    await fireEvent.click(screen.getByTestId("meetling-anmelden"));
    expect(api.meetlingLogin).toHaveBeenCalledWith("meet.example.org");
    await fireEvent.click(await screen.findByTestId("meetling-zurueck"));
    expect(api.meetlingLoginReturn).toHaveBeenCalledWith("meet.example.org");
    await fireEvent.click(screen.getByTestId("meetling-abbrechen"));
    expect(api.meetlingLoginCancel).toHaveBeenCalledTimes(1);
    o.ok(AN);
    expect((await screen.findByTestId("meetling-name")).textContent).toBe("Erika Beispiel");
  });

  it("ohne Adresse kein Fenster; Fehler wird angezeigt", async () => {
    vi.mocked(api.meetlingGet).mockResolvedValue(AB);
    vi.mocked(api.meetlingLogin).mockRejectedValue("Meetling: Adresse ungültig.");
    render(MeetlingSettings);
    await fireEvent.click(await screen.findByTestId("meetling-anmelden"));
    expect(api.meetlingLogin).not.toHaveBeenCalled();
    await adresse("http://meet.example.org");
    await fireEvent.click(screen.getByTestId("meetling-anmelden"));
    await waitFor(() => expect(screen.getByRole("alert").textContent).toContain("Adresse ungültig"));
    expect(screen.getByTestId("meetling-anmelden")).toBeTruthy();
  });

  it("schließt das Anmeldefenster mit den Einstellungen", async () => {
    vi.mocked(api.meetlingGet).mockResolvedValue(AB);
    vi.mocked(api.meetlingLogin).mockReturnValue(offen<api.MeetlingStatus>().p);
    const r = render(MeetlingSettings);
    await adresse();
    await fireEvent.click(screen.getByTestId("meetling-anmelden"));
    await screen.findByTestId("meetling-abbrechen");
    r.unmount();
    expect(api.meetlingLoginCancel).toHaveBeenCalledTimes(1);
  });

  it("ohne Fenster (macOS mit Relay) nur der Browserweg; Text bleibt nicht stehen", async () => {
    vi.mocked(api.meetlingGet).mockResolvedValue({ ...AB, window: false });
    vi.mocked(api.meetlingLoginPaste).mockRejectedValueOnce("Das ist nicht die Antwort.").mockResolvedValueOnce(AN);
    render(MeetlingSettings);
    await adresse();
    expect(screen.queryByTestId("meetling-anmelden")).toBeNull();
    await fireEvent.click(screen.getByTestId("meetling-ersatzweg"));
    expect(api.meetlingLogin).not.toHaveBeenCalled();
    await fireEvent.click(await screen.findByTestId("meetling-browser"));
    expect(api.meetlingLoginBrowser).toHaveBeenCalledWith("meet.example.org");
    const feld = screen.getByTestId("meetling-antwort") as HTMLInputElement;
    expect(feld.type).toBe("password");
    await waitFor(() => expect(feld.disabled).toBe(false));
    await fireEvent.input(feld, { target: { value: "falsch" } });
    await fireEvent.click(screen.getByTestId("meetling-uebernehmen"));
    await screen.findByRole("alert");
    expect(feld.value).toBe("");
    await fireEvent.input(feld, { target: { value: "richtig" } });
    await fireEvent.click(screen.getByTestId("meetling-uebernehmen"));
    await screen.findByTestId("meetling-name");
    expect(api.meetlingLoginPaste).toHaveBeenLastCalledWith("meet.example.org", "richtig");
  });

  it("Abmelden fragt nach dem Umfang; Fehler lässt die Anmeldung bestehen", async () => {
    vi.mocked(api.meetlingLogout).mockRejectedValueOnce("Keine Verbindung.").mockResolvedValueOnce(AB);
    render(MeetlingSettings);
    await fireEvent.click(await screen.findByTestId("meetling-abmelden"));
    expect(api.meetlingLogout).not.toHaveBeenCalled();
    await fireEvent.click(await screen.findByTestId("meetling-abmelden-ueberall"));
    expect(api.meetlingLogout).toHaveBeenLastCalledWith(true);
    await screen.findByRole("alert");
    expect(screen.getByTestId("meetling-name")).toBeTruthy();
    await fireEvent.click(screen.getByTestId("meetling-abmelden-hier"));
    expect(api.meetlingLogout).toHaveBeenLastCalledWith(false);
    await screen.findByTestId("meetling-anmelden");
  });
});

describe("Termin", () => {
  const onclose = vi.fn();
  const neu = () =>
    render(EventPanel, {
      itemId: null,
      day: new Date(2026, 11, 4),
      calendars: kalender as api.DavCollection[],
      onclose,
      onchanged: () => {},
    });
  const notiz = () => screen.getByLabelText("Notiz") as HTMLTextAreaElement;
  const ort = () => screen.getByLabelText("Ort") as HTMLInputElement;
  const klick = () => fireEvent.click(screen.getByTestId("meetling-hinzufuegen"));

  it("erstellt die Konferenz und speichert Link und Ort im Termin", async () => {
    neu();
    await fireEvent.input(screen.getByTestId("titel"), { target: { value: "Abstimmung" } });
    await fireEvent.input(notiz(), { target: { value: "Agenda\n" } });
    await klick();
    await waitFor(() => expect(notiz().value).toBe(`Agenda\n\n${KONF.text}`));
    expect(api.meetlingCreate).toHaveBeenCalledExactlyOnceWith("1");
    expect(ort().value).toBe("Meetling Konferenz");
    // Keine zweite Konferenz im selben Termin.
    expect(screen.queryByTestId("meetling-hinzufuegen")).toBeNull();
    await fireEvent.click(screen.getByRole("button", { name: "Speichern" }));
    await waitFor(() => expect(api.davSaveEvent).toHaveBeenCalled());
    const ev = vi.mocked(api.davSaveEvent).mock.calls[0]![2];
    expect(ev.description).toContain(KONF.url);
    expect(ev.location).toBe("Meetling Konferenz");
  });

  it("überschreibt einen eingetragenen Ort nicht", async () => {
    neu();
    await fireEvent.input(ort(), { target: { value: "Raum 2" } });
    await klick();
    await waitFor(() => expect(notiz().value).toBe(KONF.text));
    expect(ort().value).toBe("Raum 2");
  });

  it("mehrere Server: erst wählen, dann anlegen", async () => {
    vi.mocked(api.meetlingServers).mockResolvedValue([{ id: "1", name: "Haupt" }, { id: "2", name: "Zweit" }]);
    neu();
    await klick();
    const wahl = await screen.findByTestId("meetling-server");
    expect(api.meetlingCreate).not.toHaveBeenCalled();
    await fireEvent.change(wahl, { target: { value: "2" } });
    await fireEvent.click(screen.getByTestId("meetling-erstellen"));
    await waitFor(() => expect(notiz().value).toBe(KONF.text));
    expect(api.meetlingCreate).toHaveBeenCalledExactlyOnceWith("2");
  });

  it("nicht angemeldet, kein Server, zu lange Notiz: nichts wird angelegt", async () => {
    neu();
    vi.mocked(api.meetlingGet).mockResolvedValueOnce(AB);
    await klick();
    await waitFor(() => expect(screen.getByRole("alert").textContent).toContain("nicht bei Meetling angemeldet"));
    vi.mocked(api.meetlingServers).mockResolvedValueOnce([]);
    await klick();
    await waitFor(() => expect(screen.getByRole("alert").textContent).toContain("keinen Server"));
    await fireEvent.input(notiz(), { target: { value: "x".repeat(8001) } });
    await klick();
    await waitFor(() => expect(screen.getByRole("alert").textContent).toContain("zu lang"));
    expect(api.meetlingCreate).not.toHaveBeenCalled();
  });

  it("Fehler beim Anlegen: Meldung, Termin unverändert, kein zweiter Versuch", async () => {
    vi.mocked(api.meetlingCreate).mockRejectedValue("Unklar, ob die Konferenz angelegt wurde.");
    neu();
    await klick();
    await waitFor(() => expect(screen.getByRole("alert").textContent).toContain("Unklar"));
    expect(api.meetlingCreate).toHaveBeenCalledTimes(1);
    expect(notiz().value).toBe("");
    expect(ort().value).toBe("");
  });

  it("während des Anlegens lässt sich der Termin nicht schließen", async () => {
    const o = offen<api.MeetlingConference>();
    vi.mocked(api.meetlingCreate).mockReturnValue(o.p);
    neu();
    await klick();
    await waitFor(() => expect(api.meetlingCreate).toHaveBeenCalled());
    await waitFor(() => expect((screen.getByRole("button", { name: "Abbrechen" }) as HTMLButtonElement).disabled).toBe(true));
    await fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
    await fireEvent.click(screen.getByRole("button", { name: "Schließen" }));
    expect(onclose).not.toHaveBeenCalled();
    o.ok(KONF);
    await waitFor(() => expect(notiz().value).toBe(KONF.text));
    await fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
    expect(onclose).toHaveBeenCalledTimes(1);
  });

  it("vor dem Anlegen abgebrochen: keine Konferenz", async () => {
    const o = offen<api.MeetlingServer[]>();
    vi.mocked(api.meetlingServers).mockReturnValue(o.p);
    const r = neu();
    await klick();
    await waitFor(() => expect(api.meetlingServers).toHaveBeenCalled());
    r.unmount();
    o.ok([{ id: "1", name: "Haupt" }]);
    await new Promise((f) => setTimeout(f, 10));
    expect(api.meetlingCreate).not.toHaveBeenCalled();
  });
});
