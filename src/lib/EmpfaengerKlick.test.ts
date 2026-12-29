// Klick in An, Cc oder Bcc: Vorbelegte Adressen (Antwort, Entwurf) bleiben
// Chips und werden nicht wieder zu Text im Eingabefeld.
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...a: unknown[]) => invoke(...a) }));
vi.mock("@tauri-apps/api/event", () => ({ listen: () => Promise.resolve(() => {}) }));

import Compose from "./Compose.svelte";
import { emptyDraft } from "./format";

beforeEach(() => {
  invoke.mockReset();
  invoke.mockImplementation((cmd: string) => {
    if (cmd === "check_recipients") return Promise.resolve({ canEncrypt: false, canSign: false, recipients: [] });
    if (cmd === "crypto_preferences_get") return Promise.resolve({ autoEncrypt: true });
    if (cmd === "senders_list") return Promise.resolve({ senders: [], last: null });
    if (cmd === "suggest_addresses") return Promise.resolve([]);
    if (cmd === "save_draft") return Promise.resolve(1);
    return Promise.resolve(undefined);
  });
});
afterEach(cleanup);

const open = (over: Partial<ReturnType<typeof emptyDraft>>) =>
  render(Compose, { accountId: "a", initial: { ...emptyDraft(), ...over }, onDone: () => {}, onCancel: () => {} });
const row = (f: string) => document.querySelector<HTMLElement>(`[data-recipient-field="${f}"]`)!;
const chips = (f: string) => [...row(f).querySelectorAll(".chip")].map((c) => c.textContent!.trim());
const input = (id: string) => screen.getByTestId(id) as HTMLInputElement;

describe("Klick in ein Adressfeld", () => {
  for (const [field, id] of [["to", "feld-an"], ["cc", "feld-cc"], ["bcc", "feld-bcc"]] as const) {
    it(`${field}: alle Adressen bleiben Chips, das Eingabefeld ist leer`, async () => {
      open({ [field]: "alice@example.org, bob@example.org" });
      expect(chips(field)).toEqual(["alice@example.org", "bob@example.org"]);
      await fireEvent.focus(input(id));
      expect(chips(field)).toEqual(["alice@example.org", "bob@example.org"]);
      expect(input(id).value).toBe("");
    });
  }

  it("danach getippter Text hängt sich nicht an die letzte Adresse an", async () => {
    open({ to: "alice@example.org" });
    const an = input("feld-an");
    await fireEvent.focus(an);
    await fireEvent.input(an, { target: { value: "carol@example.org," } });
    expect(chips("to")).toEqual(["alice@example.org", "carol@example.org"]);
    expect(an.value).toBe("");
  });

  it("ungültiger Eintrag bleibt als ungültig sichtbar", async () => {
    open({ to: "alice" });
    await fireEvent.focus(input("feld-an"));
    expect(row("to").querySelectorAll(".chip.invalid")).toHaveLength(1);
  });

  it("angefangene Eingabe bleibt beim erneuten Fokusereignis Text", async () => {
    open({ to: "alice@example.org" });
    const an = input("feld-an");
    await fireEvent.focus(an);
    await fireEvent.input(an, { target: { value: "car" } });
    await fireEvent.focus(an);
    expect(an.value).toBe("car");
    expect(chips("to")).toEqual(["alice@example.org"]);
  });

  it("Klick allein ist keine Änderung am Server-Entwurf (#193)", async () => {
    open({ to: "alice@example.org", subject: "Hallo", server: { folderId: 1, uid: 1 } as never });
    await new Promise((r) => setTimeout(r, 50));
    await fireEvent.focus(input("feld-an"));
    await new Promise((r) => setTimeout(r, 1700));
    expect(invoke.mock.calls.filter(([c]) => c === "save_draft")).toHaveLength(0);
    // Gegenprobe: Eine neue Adresse wird gespeichert.
    await fireEvent.input(input("feld-an"), { target: { value: "bob@example.org," } });
    await waitFor(() => expect(invoke.mock.calls.some(([c]) => c === "save_draft")).toBe(true), { timeout: 3000 });
  });
});
