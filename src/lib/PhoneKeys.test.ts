// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("./api", async (orig) => ({
  ...(await orig<typeof import("./api")>()),
  phoneContactKeys: vi.fn(async () => []),
  phoneContactKeyAdd: vi.fn(async (_id: number, key: string) => [{ key, added: 1_798_000_000 }]),
  phoneContactKeyRemove: vi.fn(async () => []),
  phoneCamera: vi.fn(async () => {}),
  phoneQrRead: vi.fn(async () => null),
  phoneKeyOwn: vi.fn(async () => ({ text: "smc-telefon:1:EIGENER", width: 2, cells: "1001" })),
}));

import * as api from "./api";
import PhoneKeys from "./PhoneKeys.svelte";

const CODE = "smc-telefon:1:ABCDEFGHIJKLMNOP";
const stopTrack = vi.fn();
const getUserMedia = vi.fn();

beforeEach(() => {
  vi.clearAllMocks();
  getUserMedia.mockResolvedValue({ getTracks: () => [{ stop: stopTrack }] });
  Object.defineProperty(navigator, "mediaDevices", { configurable: true, value: { getUserMedia } });
  HTMLMediaElement.prototype.play = vi.fn(async () => {});
  for (const [k, v] of [["videoWidth", 1920], ["videoHeight", 1080]] as const)
    Object.defineProperty(HTMLVideoElement.prototype, k, { configurable: true, get: () => v });
  Object.defineProperty(HTMLMediaElement.prototype, "srcObject", { configurable: true, writable: true, value: null });
  HTMLCanvasElement.prototype.getContext = vi.fn(function (this: HTMLCanvasElement) {
    return {
      canvas: this,
      drawImage() {},
      getImageData: (_x: number, _y: number, w: number, h: number) => ({ data: new Uint8ClampedArray(w * h * 4).fill(255) }),
    };
  }) as never;
});
afterEach(cleanup);

const click = async (id: string) => fireEvent.click(await screen.findByTestId(id));

describe("Telefon-Schlüssel eines Kontakts", () => {
  it("scannt, speichert beim richtigen Kontakt und schaltet die Kamera ab", async () => {
    vi.mocked(api.phoneQrRead).mockResolvedValueOnce(null).mockResolvedValueOnce(CODE);
    render(PhoneKeys, { contact: 5 });
    await click("telefon-schluessel-scannen");
    await waitFor(() => expect(api.phoneContactKeyAdd).toHaveBeenCalledWith(5, CODE));
    // Nur Bild, kein Ton; verkleinert auf die Höchstgröße.
    expect(getUserMedia.mock.calls[0]![0].audio).toBe(false);
    const [w, h, gray] = vi.mocked(api.phoneQrRead).mock.calls[0]!;
    expect([w, h, gray.length]).toEqual([960, 540, 960 * 540]);
    expect(await screen.findByText("IJKLMNOP")).toBeTruthy();
    expect(stopTrack).toHaveBeenCalledTimes(1);
    expect(vi.mocked(api.phoneCamera).mock.calls).toEqual([[true], [false]]);
    expect(screen.queryByTestId("telefon-schluessel-kamera")).toBeNull();
  });

  it("schaltet die Kamera beim Abbrechen, Schließen und Kontaktwechsel ab; nichts wird gespeichert", async () => {
    for (const leave of ["knopf", "schließen", "wechsel"]) {
      stopTrack.mockClear();
      const { unmount, rerender } = render(PhoneKeys, { contact: 5 });
      await click("telefon-schluessel-scannen");
      await waitFor(() => expect(api.phoneQrRead).toHaveBeenCalled());
      // Die letzte Antwort kommt erst nach dem Abbruch.
      let answer!: (t: string) => void;
      vi.mocked(api.phoneQrRead).mockClear();
      vi.mocked(api.phoneQrRead).mockReturnValueOnce(new Promise((r) => (answer = r)));
      await waitFor(() => expect(api.phoneQrRead).toHaveBeenCalled());
      if (leave === "knopf") await click("telefon-schluessel-scannen");
      else if (leave === "schließen") unmount();
      else await rerender({ contact: 6 });
      answer(CODE);
      await waitFor(() => expect(stopTrack, leave).toHaveBeenCalledTimes(1));
      expect(api.phoneContactKeyAdd).not.toHaveBeenCalled();
      cleanup();
    }
  });

  it("wird die Kamera erst nach dem Abbruch erlaubt, geht sie sofort wieder aus", async () => {
    let allow!: (s: unknown) => void;
    getUserMedia.mockReturnValueOnce(new Promise((r) => (allow = r)));
    const { unmount } = render(PhoneKeys, { contact: 5 });
    await click("telefon-schluessel-scannen");
    await waitFor(() => expect(getUserMedia).toHaveBeenCalled());
    unmount();
    allow({ getTracks: () => [{ stop: stopTrack }] });
    await waitFor(() => expect(stopTrack).toHaveBeenCalledTimes(1));
    expect(api.phoneQrRead).not.toHaveBeenCalled();
  });

  it("nennt den Ausweg, wenn die Kamera fehlt oder nicht erlaubt ist", async () => {
    for (const [name, text] of [["NotAllowedError", "nicht erlaubt"], ["NotFoundError", "Keine Kamera"], ["AbortError", "nicht starten"]]) {
      getUserMedia.mockRejectedValueOnce(Object.assign(new Error("x"), { name }));
      render(PhoneKeys, { contact: 5 });
      await click("telefon-schluessel-scannen");
      const alert = await screen.findByRole("alert");
      expect(alert.textContent).toContain(text);
      expect(alert.textContent).toContain("als Text");
      cleanup();
    }
  });

  it("fügt als Text ein; ein abgewiesener Code bleibt stehen", async () => {
    render(PhoneKeys, { contact: 5 });
    await click("telefon-schluessel-text");
    const input = (await screen.findByTestId("telefon-schluessel-eingabe")) as HTMLInputElement;
    vi.mocked(api.phoneContactKeyAdd).mockRejectedValueOnce("Das ist dein eigener Schlüssel.");
    await fireEvent.input(input, { target: { value: CODE } });
    await click("telefon-schluessel-speichern");
    expect((await screen.findByRole("alert")).textContent).toContain("eigener Schlüssel");
    expect(input.value).toBe(CODE);
    await click("telefon-schluessel-speichern");
    expect(await screen.findByText("IJKLMNOP")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
    // Entfernen erst nach Rückfrage.
    await click("telefon-schluessel-entfernen");
    expect(api.phoneContactKeyRemove).not.toHaveBeenCalled();
    await click("telefon-schluessel-entfernen-ja");
    expect(api.phoneContactKeyRemove).toHaveBeenCalledWith(5, CODE);
    await waitFor(() => expect(screen.queryByText("IJKLMNOP")).toBeNull());
  });

  it("zeigt den eigenen Code dunkel auf hell", async () => {
    render(PhoneKeys, { contact: 5 });
    await click("telefon-schluessel-zeigen");
    const svg = await screen.findByRole("img", { name: /QR-Code/ });
    expect(svg.querySelector("path")!.getAttribute("d")).toBe("M4 4h1v1h-1zM5 5h1v1h-1z");
    expect(svg.getAttribute("viewBox")).toBe("0 0 10 10");
  });
});
