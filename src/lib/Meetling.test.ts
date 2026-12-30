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
  invite: "Meetling-Konferenz\nTeilnehmen: https://meet.example.org/join/a1",
  location: "Meetling Konferenz",
};
const kalender = [{ id: 1, accountId: "d1", kind: "calendar", name: "Arbeit", color: "#0a64d8", enabled: true, count: 1, local: false, readonly: false }];

vi.mock("./api", async (orig) => {
  const real = await orig<typeof import("./api")>();
  return {
    ...real,
    davItem: vi.fn(async (id: number) => ({ kind: "event", id, collectionId: 1, server: { summary: "Abstimmung", location: "", description: "x", allDay: false, start: 1796374800, end: 1796378400, startDate: null, endDate: null, recurring: false, links: ["https://meet.example.org/join/a1", "https://boese.example.com/join/a1"], htmlDescription: false }, mine: null, pending: null, pendingError: null })),
    davEventHtml: vi.fn(async () => ({ url: "smc-html://localhost/a", token: "a", links: [], remoteImages: 0, loadedImages: 0 })),
    davOpenLink: vi.fn(async () => {}),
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
import { isOwnMeetling } from "./meetlingLink";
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

  it("vom Relay vorgegebene Adresse: fest und schon eingetragen, auch nach dem Abmelden", async () => {
    const fixedUrl = "https://meet.example.org/";
    vi.mocked(api.meetlingGet).mockResolvedValue({ ...AB, fixedUrl });
    vi.mocked(api.meetlingLogin).mockResolvedValue({ ...AN, fixedUrl });
    vi.mocked(api.meetlingLogout).mockResolvedValue({ ...AB, fixedUrl });
    render(MeetlingSettings);
    const feld = () => screen.getByTestId("meetling-adresse") as HTMLInputElement;
    expect((await screen.findByTestId("meetling-vorgegeben")).textContent).toContain("nicht ändern");
    expect(feld().readOnly).toBe(true);
    expect(feld().value).toBe(fixedUrl);
    await fireEvent.click(screen.getByTestId("meetling-anmelden"));
    expect(api.meetlingLogin).toHaveBeenCalledWith(fixedUrl);
    await fireEvent.click(await screen.findByTestId("meetling-abmelden"));
    await fireEvent.click(await screen.findByTestId("meetling-abmelden-hier"));
    await screen.findByTestId("meetling-anmelden");
    expect(feld().readOnly).toBe(true);
    expect(feld().value).toBe(fixedUrl);
  });

  it("ohne Vorgabe ist die Adresse frei", async () => {
    vi.mocked(api.meetlingGet).mockResolvedValue(AB);
    render(MeetlingSettings);
    expect(((await screen.findByTestId("meetling-adresse")) as HTMLInputElement).readOnly).toBe(false);
    expect(screen.queryByTestId("meetling-vorgegeben")).toBeNull();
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
  const option = () => screen.getByTestId("meetling-option");
  const an = () => option().getAttribute("aria-pressed") === "true";
  const einschalten = async () => fireEvent.click(await screen.findByTestId("meetling-option"));
  const titel = () => fireEvent.input(screen.getByTestId("titel"), { target: { value: "Abstimmung" } });
  const speichern = () => fireEvent.click(screen.getByRole("button", { name: "Speichern" }));
  const gespeichert = () => vi.mocked(api.davSaveEvent).mock.calls[0]![2];

  it("nicht angemeldet: Knopf zum Anmelden, Anmeldung im Termin, Eingaben bleiben", async () => {
    vi.mocked(api.meetlingGet).mockResolvedValue(AB);
    vi.mocked(api.meetlingLogin).mockResolvedValue(AN);
    neu();
    await titel();
    const knopf = await screen.findByRole("button", { name: "Bei Meetling anmelden" });
    expect(screen.queryByTestId("meetling-option")).toBeNull();
    await fireEvent.click(knopf);
    const adresse = await screen.findByTestId("meetling-adresse");
    // Kein Formular im Formular: Enter meldet an und speichert nicht.
    expect(document.querySelectorAll("form")).toHaveLength(1);
    await fireEvent.input(adresse, { target: { value: "meet.example.org" } });
    await fireEvent.keyDown(adresse, { key: "Enter" });
    expect(api.meetlingLogin).toHaveBeenCalledExactlyOnceWith("meet.example.org");
    await screen.findByTestId("meetling-option");
    // Anmelden allein legt keine Konferenz an.
    expect(an()).toBe(false);
    expect(api.davSaveEvent).not.toHaveBeenCalled();
    expect((screen.getByTestId("titel") as HTMLInputElement).value).toBe("Abstimmung");
  });

  it("Option ist aus: Termin ohne Konferenz, Meetling wird nicht angefragt", async () => {
    neu();
    await titel();
    await screen.findByTestId("meetling-option");
    expect(an()).toBe(false);
    await speichern();
    await waitFor(() => expect(api.davSaveEvent).toHaveBeenCalledTimes(1));
    expect(gespeichert().description).toBe("");
    expect(gespeichert().location).toBe("");
    expect(api.meetlingServers).not.toHaveBeenCalled();
    expect(api.meetlingCreate).not.toHaveBeenCalled();
  });

  it("Option an: erst das Speichern legt an; Link und Ort stehen im Termin", async () => {
    neu();
    await titel();
    await fireEvent.input(notiz(), { target: { value: "Agenda\n" } });
    await einschalten();
    await waitFor(() => expect(api.meetlingServers).toHaveBeenCalled());
    expect(api.meetlingCreate).not.toHaveBeenCalled();
    await speichern();
    await waitFor(() => expect(api.davSaveEvent).toHaveBeenCalledTimes(1));
    expect(api.meetlingCreate).toHaveBeenCalledExactlyOnceWith("1");
    expect(gespeichert().description).toBe(`Agenda\n\n${KONF.text}`);
    expect(gespeichert().location).toBe("Meetling Konferenz");
  });

  it("wieder ausgeschaltet oder Termin ungültig: nichts wird angelegt", async () => {
    neu();
    await einschalten();
    await waitFor(() => expect(api.meetlingServers).toHaveBeenCalled());
    // Ohne Titel.
    await fireEvent.submit(document.querySelector("form")!);
    await screen.findByText("Bitte einen Titel eingeben.");
    expect(api.meetlingCreate).not.toHaveBeenCalled();
    await titel();
    await einschalten();
    await speichern();
    await waitFor(() => expect(api.davSaveEvent).toHaveBeenCalledTimes(1));
    expect(api.meetlingCreate).not.toHaveBeenCalled();
  });

  it("überschreibt einen eingetragenen Ort nicht", async () => {
    neu();
    await titel();
    await fireEvent.input(ort(), { target: { value: "Raum 2" } });
    await einschalten();
    await speichern();
    await waitFor(() => expect(api.davSaveEvent).toHaveBeenCalled());
    expect(gespeichert().location).toBe("Raum 2");
    expect(gespeichert().description).toBe(KONF.text);
  });

  it("ein Server: Die Option nennt ihn", async () => {
    neu();
    await einschalten();
    const wahl = (await screen.findByTestId("meetling-server")) as HTMLSelectElement;
    expect(wahl.selectedOptions[0]!.textContent).toBe("Haupt");
  });

  it("mehrere Server, keiner gewählt: weder Konferenz noch Termin", async () => {
    vi.mocked(api.meetlingServers).mockResolvedValue([{ id: "1", name: "Haupt" }, { id: "2", name: "Zweit" }]);
    neu();
    await titel();
    await einschalten();
    const wahl = (await screen.findByTestId("meetling-server")) as HTMLSelectElement;
    expect(wahl.selectedOptions[0]!.textContent).toBe("Bitte wählen");
    await speichern();
    expect(await screen.findByText(/Bitte einen Meetling-Server wählen/)).toBeTruthy();
    expect(api.meetlingCreate).not.toHaveBeenCalled();
    expect(api.davSaveEvent).not.toHaveBeenCalled();
  });

  it("mehrere Server: Auswahl unter der Option", async () => {
    vi.mocked(api.meetlingServers).mockResolvedValue([{ id: "1", name: "Haupt" }, { id: "2", name: "Zweit" }]);
    neu();
    await titel();
    await einschalten();
    await fireEvent.change(await screen.findByTestId("meetling-server"), { target: { value: "2" } });
    await speichern();
    await waitFor(() => expect(api.davSaveEvent).toHaveBeenCalled());
    expect(api.meetlingCreate).toHaveBeenCalledExactlyOnceWith("2");
  });

  it("kein Server: Meldung, Option geht aus", async () => {
    vi.mocked(api.meetlingServers).mockResolvedValueOnce([]);
    neu();
    await einschalten();
    await waitFor(() => expect(screen.getByRole("alert").textContent).toContain("keinen Server"));
    expect(an()).toBe(false);
  });

  it("Anmeldung abgelaufen: Meldung und wieder der Knopf zum Anmelden", async () => {
    vi.mocked(api.meetlingServers).mockRejectedValueOnce("Die Anmeldung bei Meetling gilt nicht mehr.");
    neu();
    await screen.findByTestId("meetling-option");
    vi.mocked(api.meetlingGet).mockResolvedValue(AB);
    await einschalten();
    await screen.findByTestId("meetling-termin-anmelden");
    expect(screen.getByRole("alert").textContent).toContain("gilt nicht mehr");
  });

  it("zu lange Notiz: weder Konferenz noch Speichern", async () => {
    neu();
    await titel();
    await fireEvent.input(notiz(), { target: { value: "x".repeat(8001) } });
    await einschalten();
    await speichern();
    await waitFor(() => expect(screen.getByRole("alert").textContent).toContain("zu lang"));
    expect(api.meetlingCreate).not.toHaveBeenCalled();
    expect(api.davSaveEvent).not.toHaveBeenCalled();
  });

  it("Fehler beim Anlegen: nicht gespeichert, nächstes Speichern ohne zweiten Versuch", async () => {
    vi.mocked(api.meetlingCreate).mockRejectedValue("Unklar, ob die Konferenz angelegt wurde.");
    neu();
    await titel();
    await einschalten();
    await speichern();
    await waitFor(() => expect(screen.getByRole("alert").textContent).toContain("Unklar"));
    expect(api.davSaveEvent).not.toHaveBeenCalled();
    expect(an()).toBe(false);
    await speichern();
    await waitFor(() => expect(api.davSaveEvent).toHaveBeenCalledTimes(1));
    expect(api.meetlingCreate).toHaveBeenCalledTimes(1);
  });

  it("Speichern scheitert nach dem Anlegen: Link bleibt, keine zweite Konferenz", async () => {
    vi.mocked(api.davSaveEvent).mockRejectedValueOnce("Server nicht erreichbar.");
    neu();
    await titel();
    await einschalten();
    await speichern();
    await screen.findByText("Server nicht erreichbar.");
    expect(notiz().value).toBe(KONF.text);
    await speichern();
    await waitFor(() => expect(api.davSaveEvent).toHaveBeenCalledTimes(2));
    expect(api.meetlingCreate).toHaveBeenCalledTimes(1);
  });

  it("während des Anlegens lässt sich der Termin nicht schließen", async () => {
    const o = offen<api.MeetlingConference>();
    vi.mocked(api.meetlingCreate).mockReturnValue(o.p);
    neu();
    await titel();
    await einschalten();
    await speichern();
    await waitFor(() => expect(api.meetlingCreate).toHaveBeenCalled());
    await waitFor(() => expect((screen.getByRole("button", { name: "Abbrechen" }) as HTMLButtonElement).disabled).toBe(true));
    await fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
    await fireEvent.click(screen.getByRole("button", { name: "Schließen" }));
    expect(onclose).not.toHaveBeenCalled();
    o.ok(KONF);
    await waitFor(() => expect(api.davSaveEvent).toHaveBeenCalledTimes(1));
  });
});

describe("Links im Termin", () => {
  const ansicht = () =>
    render(EventPanel, { itemId: 7, day: null, calendars: kalender as api.DavCollection[], onclose: () => {}, onchanged: () => {} });

  it("eigene Installation öffnet sofort, fremde Ziele erst nach Bestätigung", async () => {
    ansicht();
    await waitFor(() => expect(screen.getAllByTestId("termin-link-oeffnen").map((b) => b.textContent)).toEqual(["Öffnen", "Öffnen …"]));
    const [eigen, fremd] = screen.getAllByTestId("termin-link-oeffnen");
    await fireEvent.click(eigen!);
    await waitFor(() => expect(api.davOpenLink).toHaveBeenCalledExactlyOnceWith(7, 1));
    await fireEvent.click(fremd!);
    expect(api.davOpenLink).toHaveBeenCalledTimes(1);
    await fireEvent.click(await screen.findByTestId("termin-link-ja"));
    expect(api.davOpenLink).toHaveBeenLastCalledWith(7, 2);
  });

  it("ohne Anmeldung bei Meetling bleibt die Bestätigung", async () => {
    vi.mocked(api.meetlingGet).mockResolvedValue(AB);
    ansicht();
    await fireEvent.click((await screen.findAllByTestId("termin-link-oeffnen"))[0]!);
    expect(await screen.findByTestId("termin-link-ja")).toBeTruthy();
    expect(api.davOpenLink).not.toHaveBeenCalled();
  });

  it("nur der exakte Ursprung über HTTPS gilt als eigen", () => {
    const base = "https://meet.example.org/";
    expect(isOwnMeetling("https://meet.example.org/join/a1", base)).toBe(true);
    for (const h of [
      "http://meet.example.org/join/a1",
      "https://meet.example.org:8443/join/a1",
      "https://meet.example.org.boese.example.com/",
      "https://x.meet.example.org/",
      "https://meet.example.org@boese.example.com/",
      "https://meet.example.org\\@boese.example.com/",
      "javascript:alert(1)",
      "",
    ]) {
      expect(isOwnMeetling(h, base), h).toBe(false);
    }
    expect(isOwnMeetling("https://meet.example.org/", null)).toBe(false);
  });
});
