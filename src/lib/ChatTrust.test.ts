// Chat: Gerät bestätigen, Symbole vergleichen, Wiederherstellung und
// Zurücksetzen. Nur synthetische Daten; Schlüssel und Passwörter entstehen zur
// Laufzeit.
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("./api", async (orig) => ({
  ...(await orig<typeof import("./api")>()),
  chatDevices: vi.fn(),
  chatCompareStart: vi.fn(async () => {}),
  chatCompareAccept: vi.fn(async () => {}),
  chatCompareAnswer: vi.fn(async () => {}),
  chatCompareClose: vi.fn(async () => {}),
  chatRecoveryCreate: vi.fn(),
  chatRecover: vi.fn(async () => {}),
  chatReset: vi.fn(),
  chatResetFinish: vi.fn(async () => {}),
  chatResetCancel: vi.fn(async () => {}),
}));

import * as api from "./api";
import ChatCompare from "./ChatCompare.svelte";
import ChatTrust from "./ChatTrust.svelte";
import { trust } from "./trustStore.svelte";

const OK: api.ChatTrust = { device: "confirmed", recovery: "on", backup: true, others: false, compare: null };
const NEW: api.ChatTrust = { device: "unconfirmed", recovery: "incomplete", backup: false, others: true, compare: null };
const erika: api.ChatPerson = { id: "@erika:example.org", name: "Erika", avatar: null };
const SYMBOLE: [string, string][] = ["🐶 Hund", "🐱 Katze", "🦁 Löwe", "🐎 Pferd", "🐷 Schwein", "🐘 Elefant", "🐰 Hase"].map((s) => s.split(" ") as [string, string]);
const type = (id: string, value: string) => fireEvent.input(screen.getByTestId(id), { target: { value } });
const submit = (id: string) => fireEvent.submit(screen.getByTestId(id).closest("form")!);

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(api.chatDevices).mockResolvedValue([
    { id: "GERAET1", name: "Secure Mailclient", this: true, confirmed: true, seen: null },
    { id: "GERAET2", name: null, this: false, confirmed: false, seen: Date.UTC(2026, 11, 1, 12) },
  ]);
});
afterEach(cleanup);

describe("Sicherheit", () => {
  it("sagt bei bestätigtem Gerät, dass der Zugriff auf die Sicherung fehlt", async () => {
    trust.view = { ...NEW, device: "confirmed" };
    render(ChatTrust);
    expect(screen.getByText(/Dieses Gerät ist bestätigt/)).toBeTruthy();
    expect(screen.getByText(/Zugriff auf die Sicherung der Schlüssel fehlt/)).toBeTruthy();
    expect(screen.getByTestId("chat-schluessel-eingeben")).toBeTruthy();
    trust.view = OK;
    await waitFor(() => expect(screen.queryByText(/Zugriff auf die Sicherung/)).toBeNull());
  });

  it("nennt die Geräte und ob sie bestätigt sind", async () => {
    trust.view = OK;
    render(ChatTrust);
    const rows = within(await screen.findByTestId("chat-geraete")).getAllByRole("listitem");
    expect(rows[0]?.textContent).toContain("(dieses Gerät)");
    expect(rows[1]?.textContent).toMatch(/GERAET2.*1\. Dezember 2026.*nicht bestätigt/s);
  });

  it("unbestätigt: vergleichen oder Schlüssel eingeben; ein falscher bleibt stehen", async () => {
    trust.view = NEW;
    render(ChatTrust);
    await fireEvent.click(screen.getByTestId("chat-geraet-vergleichen"));
    expect(api.chatCompareStart).toHaveBeenCalledWith(null);
    await waitFor(() => expect(screen.getByTestId("chat-schluessel-eingeben")).toBeTruthy());
    await fireEvent.click(screen.getByTestId("chat-schluessel-eingeben"));
    const key = crypto.randomUUID();
    vi.mocked(api.chatRecover).mockRejectedValueOnce("Der Wiederherstellungsschlüssel ist falsch oder unvollständig.");
    await type("chat-schluessel-eingabe", key);
    await submit("chat-schluessel-eingabe");
    await waitFor(() => expect(screen.getByRole("alert").textContent).toContain("falsch"));
    await submit("chat-schluessel-eingabe");
    await waitFor(() => expect(api.chatRecover).toHaveBeenCalledTimes(2));
    expect(api.chatRecover).toHaveBeenLastCalledWith(key);
    await waitFor(() => expect(screen.queryByTestId("chat-schluessel-eingabe")).toBeNull());
  });

  it("ohne anderes Gerät und ohne Wiederherstellung bleibt nur das Zurücksetzen", () => {
    trust.view = { ...NEW, others: false, recovery: "off" };
    render(ChatTrust);
    expect(screen.queryByTestId("chat-geraet-vergleichen")).toBeNull();
    expect(screen.queryByTestId("chat-schluessel-eingeben")).toBeNull();
    expect(screen.getByTestId("chat-neu")).toBeTruthy();
  });

  it("zeigt den neuen Schlüssel einmal, bis er gesichert ist", async () => {
    trust.view = { ...OK, recovery: "off" };
    const key = crypto.randomUUID();
    vi.mocked(api.chatRecoveryCreate).mockResolvedValue(key);
    render(ChatTrust);
    await fireEvent.click(screen.getByTestId("chat-wiederherstellung"));
    await waitFor(() => expect(screen.getByTestId("chat-schluessel").textContent).toBe(key));
    trust.view = OK;
    await fireEvent.click(screen.getByTestId("chat-schluessel-fertig"));
    expect(document.body.textContent).not.toContain(key);
  });

  it("ersetzt den Schlüssel erst nach Rückfrage", async () => {
    trust.view = OK;
    vi.mocked(api.chatRecoveryCreate).mockResolvedValue(crypto.randomUUID());
    render(ChatTrust);
    await fireEvent.click(screen.getByTestId("chat-schluessel-neu"));
    expect(api.chatRecoveryCreate).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByTestId("chat-schluessel-neu-ja"));
    expect(api.chatRecoveryCreate).toHaveBeenCalledWith(true);
  });

  it("zurücksetzen mit Passwort; es bleibt nicht im Feld", async () => {
    trust.view = NEW;
    vi.mocked(api.chatReset).mockResolvedValue("password");
    vi.mocked(api.chatResetFinish).mockRejectedValueOnce("Benutzername oder Passwort ist falsch.");
    render(ChatTrust);
    await fireEvent.click(screen.getByTestId("chat-neu"));
    expect(api.chatReset).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByTestId("chat-neu-ja"));
    const field = (await screen.findByTestId("chat-neu-passwort")) as HTMLInputElement;
    const pw = crypto.randomUUID();
    await type("chat-neu-passwort", pw);
    await submit("chat-neu-passwort");
    await waitFor(() => expect(screen.getByRole("alert")).toBeTruthy());
    expect(api.chatResetFinish).toHaveBeenCalledWith(pw);
    expect(field.value).toBe("");
    // Verlassen bricht ab.
    cleanup();
    expect(api.chatResetCancel).toHaveBeenCalled();
  });

  it("zurücksetzen im Browser wartet auf die Zustimmung", async () => {
    trust.view = NEW;
    vi.mocked(api.chatReset).mockResolvedValue("browser");
    let done = () => {};
    vi.mocked(api.chatResetFinish).mockReturnValueOnce(new Promise<void>((r) => (done = r)));
    render(ChatTrust);
    await fireEvent.click(screen.getByTestId("chat-neu"));
    await fireEvent.click(screen.getByTestId("chat-neu-ja"));
    await waitFor(() => expect(screen.getByText(/stimme im Browser zu/)).toBeTruthy());
    expect(api.chatResetFinish).toHaveBeenCalledWith(null);
    done();
    await waitFor(() => expect(screen.getByText(/neue Identität/)).toBeTruthy());
  });
});

describe("Vergleich", () => {
  const show = (c: Partial<api.ChatCompare>) => render(ChatCompare, { compare: { person: erika, own: false, incoming: true, stage: "asked", ...c } as api.ChatCompare });

  it("Anfrage annehmen oder ablehnen", async () => {
    show({});
    expect(screen.getByRole("dialog").textContent).toContain("Erika (@erika:example.org)");
    await fireEvent.click(screen.getByTestId("vergleich-annehmen"));
    expect(api.chatCompareAccept).toHaveBeenCalled();
    await waitFor(() => expect(screen.getByTestId("vergleich-schliessen").textContent).toBe("Ablehnen"));
    await fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
    expect(api.chatCompareClose).toHaveBeenCalled();
  });

  it("zeigt sieben Symbole mit Namen und fragt nach beiden Antworten", async () => {
    show({ stage: "compare", with: SYMBOLE });
    const l = within(screen.getByTestId("vergleich-symbole")).getAllByRole("listitem");
    expect(l.map((x) => x.textContent)).toEqual(SYMBOLE.map((s) => s.join("")));
    await fireEvent.click(screen.getByTestId("vergleich-gleich"));
    expect(api.chatCompareAnswer).toHaveBeenLastCalledWith(true);
    await waitFor(() => expect((screen.getByTestId("vergleich-anders") as HTMLButtonElement).disabled).toBe(false));
    await fireEvent.click(screen.getByTestId("vergleich-anders"));
    expect(api.chatCompareAnswer).toHaveBeenLastCalledWith(false);
  });

  it("nennt eine fehlende Unterschrift nicht bestätigt", () => {
    show({ stage: "cancelled", with: "unproven" });
    expect(screen.getByRole("alert").textContent).toContain("noch nichts als bestätigt");
    expect(screen.queryByText(/ist bestätigt\./)).toBeNull();
  });

  it("warnt bei verschiedenen Symbolen und bietet kein Bestätigen mehr an", () => {
    show({ stage: "cancelled", with: "mismatch" });
    expect(screen.getByRole("alert").textContent).toContain("stimmen nicht überein");
    expect(screen.queryByTestId("vergleich-gleich")).toBeNull();
  });
});
