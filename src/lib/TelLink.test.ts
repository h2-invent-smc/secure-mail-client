// tel-Links aus anderen Programmen: Übernahme nur entsperrt, Nummer nur ins
// Wählfeld (nie automatisch gewählt), Anmeldung je System.
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

let telCb: (() => void) | null = null;

vi.mock("./api", async (orig) => {
  const real = await orig<typeof import("./api")>();
  return {
    ...real,
    status: vi.fn(async () => ({ initialized: true, unlocked: true, autoLockMinutes: 15 })),
    hwtokenStatus: vi.fn(async () => ({ factors: [], present: [], systemDialog: false })),
    onLocked: vi.fn(async () => () => {}),
    uiPreferencesGet: vi.fn(async () => ({ theme: "system", listWidth: 340, readerCollapsed: false })),
    uiPreferencesSet: vi.fn(async (p: unknown) => p),
    listAccounts: vi.fn(async () => []),
    mailSyncInfo: vi.fn(async () => []),
    onSync: vi.fn(async () => () => {}),
    mailtoTake: vi.fn(async () => null),
    onMailto: vi.fn(async () => () => {}),
    onPhoneState: vi.fn(async () => () => {}),
    onPhoneEnded: vi.fn(async () => () => {}),
    onPhoneHistory: vi.fn(async () => () => {}),
    phoneStatus: vi.fn(async () => ({ enabled: true, configured: true, account: true, registration: { state: "online" }, call: null })),
    phoneContacts: vi.fn(async () => []),
    phoneHistory: vi.fn(async () => []),
    phoneDial: vi.fn(async () => {}),
    telTake: vi.fn(async () => null),
    onTel: vi.fn(async (cb: () => void) => {
      telCb = cb;
      return () => {};
    }),
    telStatus: vi.fn(async () => ({ platform: "linux", registered: false, canRegister: true })),
    telRegisterDefault: vi.fn(async () => {}),
    mailtoRegisterDefault: vi.fn(async () => {}),
  };
});

import * as api from "./api";
import App from "../App.svelte";
import DefaultMailSettings from "./DefaultMailSettings.svelte";

beforeEach(() => {
  vi.clearAllMocks();
  telCb = null;
});
afterEach(cleanup);

const feld = () => screen.findByTestId("telefon-nummer") as Promise<HTMLInputElement>;

describe("tel-Link öffnen", () => {
  it("entsperrt: Nummer steht im Wählfeld, gewählt wird erst auf Klick", async () => {
    vi.mocked(api.telTake).mockResolvedValueOnce("+4930123456");
    render(App);
    await waitFor(async () => expect((await feld()).value).toBe("+4930123456"));
    expect(api.phoneDial).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByTestId("telefon-anrufen"));
    expect(api.phoneDial).toHaveBeenCalledExactlyOnceWith("+4930123456");
  });

  it("Ereignis während der Arbeit: auch dieselbe Nummer kommt erneut an", async () => {
    render(App);
    await waitFor(() => expect(telCb).not.toBeNull());
    await waitFor(() => expect(api.telTake).toHaveBeenCalledTimes(1));
    for (let i = 0; i < 2; i++) {
      vi.mocked(api.telTake).mockResolvedValueOnce("030123456");
      telCb!();
      await waitFor(async () => expect((await feld()).value).toBe("030123456"));
      await fireEvent.input(await feld(), { target: { value: "" } });
    }
    expect(api.phoneDial).not.toHaveBeenCalled();
  });

  it("gesperrt: kein Abholen, die Nummer wartet im Kern", async () => {
    vi.mocked(api.status).mockResolvedValue({ initialized: true, unlocked: false, autoLockMinutes: 15 });
    render(App);
    await waitFor(() => expect(telCb).not.toBeNull());
    await screen.findByText(/Secure Mailclient/);
    telCb!();
    await Promise.resolve();
    expect(api.telTake).not.toHaveBeenCalled();
    expect(api.phoneDial).not.toHaveBeenCalled();
    vi.mocked(api.status).mockResolvedValue({ initialized: true, unlocked: true, autoLockMinutes: 15 });
  });
});

describe("Einstellungen → Telefon: Programm für tel-Links", () => {
  it("Knopf meldet nur für tel an", async () => {
    render(DefaultMailSettings, { kind: "tel" });
    await fireEvent.click(await screen.findByTestId("standard-festlegen"));
    expect(api.telRegisterDefault).toHaveBeenCalledTimes(1);
    expect(api.mailtoRegisterDefault).not.toHaveBeenCalled();
    expect((await screen.findByRole("status")).textContent).toContain("öffnet jetzt tel-Links");
  });

  it("macOS: Anleitung statt Knopf", async () => {
    vi.mocked(api.telStatus).mockResolvedValueOnce({ platform: "macos", registered: null, canRegister: false });
    render(DefaultMailSettings, { kind: "tel" });
    expect((await screen.findByTestId("standard-macos")).textContent).toContain("Standard für Anrufe");
    expect(screen.queryByTestId("standard-festlegen")).toBeNull();
  });
});
