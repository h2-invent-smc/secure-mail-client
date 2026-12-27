// Verschieben in Ordner eines anderen Kontos: Kontextmenü, Ziehen,
// Auswahlleiste, Rückfrage bei verschlüsselten Nachrichten, Teilerfolg.
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { tick } from "svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...a: unknown[]) => invoke(...a) }));
vi.mock("@tauri-apps/api/event", () => ({ listen: () => Promise.resolve(() => {}) }));

import Mailbox from "./Mailbox.svelte";
import { toasts } from "./toast.svelte";

const accounts = [
  { id: "a", name: "Privat", email: "alice@example.org" },
  { id: "b", name: "Firma", email: "alice@example.com" },
];
const folder = (id: number, name: string, specialUse: string | null, selectable = true) => ({
  id, name, displayName: name, specialUse, selectable, total: 0, unread: 0,
});
const folders: Record<string, unknown[]> = {
  a: [folder(1, "INBOX", "inbox"), folder(3, "Projekte", null)],
  b: [folder(11, "INBOX", "inbox"), folder(14, "Kunden", null), folder(15, "Ebene", null, false)],
};
const mail = (id: number, subject: string, encrypted = false) => ({
  id, subject, from: "bob@example.org", date: id, seen: true, flagged: false, preview: "", encrypted,
});
let inbox: ReturnType<typeof mail>[] = [];
let report: (ids: number[]) => unknown;

beforeEach(() => {
  toasts.splice(0);
  inbox = [mail(10, "Angebot"), mail(11, "Rechnung"), mail(12, "Geheim", true)];
  report = (ids) => {
    inbox = inbox.filter((m) => !ids.includes(m.id));
    return { moved: ids, error: null };
  };
  invoke.mockReset();
  invoke.mockImplementation(async (cmd: string, args: Record<string, unknown>) => {
    if (cmd === "list_accounts") return accounts;
    if (cmd === "list_folders") return folders[args.accountId as string];
    if (cmd === "list_messages") return args.folderId === 1 ? inbox : [];
    if (cmd === "list_unified_inbox")
      return [...inbox.map((m) => ({ ...m, accountId: "a", folderId: 1 })), { ...mail(21, "Firmenpost"), accountId: "b", folderId: 11 }];
    if (cmd === "transfer_messages") return report(args.messageIds as number[]);
    if (cmd === "move_messages") return 1;
    if (/_list$|^list_/.test(cmd)) return [];
    return undefined;
  });
});
afterEach(cleanup);

const row = (t: string) => screen.getByText(t).closest("[role=option]") as HTMLElement;
const calls = (cmd: string) => invoke.mock.calls.filter((c) => c[0] === cmd).map((c) => c[1]);
const transferArgs = (ids: number[], target = 14) => ({
  accountId: "a", folderId: 1, messageIds: ids, targetAccountId: "b", targetFolderId: target,
});

async function show() {
  render(Mailbox, { onsettings: () => {}, onlock: () => {} });
  await screen.findByText("Angebot");
}

async function menuFor(t: string) {
  await fireEvent.contextMenu(row(t));
  await fireEvent.click(screen.getByTestId("ctx-verschieben"));
  return screen.findByRole("menu", { name: "Zielordner" });
}

describe("Kontextmenü", () => {
  it("bietet Ordner beider Konten, eigenes Konto zuerst, ohne Quellordner", async () => {
    await show();
    const sub = await menuFor("Angebot");
    expect(within(sub).getAllByTestId("ctx-zielkonto").map((e) => e.textContent)).toEqual(["Privat", "Firma"]);
    expect(within(sub).getAllByRole("menuitem").map((e) => e.getAttribute("aria-label"))).toEqual([
      "Projekte, Konto Privat", "Posteingang, Konto Firma", "Kunden, Konto Firma",
    ]);
  });

  it("verschiebt in das andere Konto, Nachricht verschwindet, Hinweis erscheint", async () => {
    await show();
    await fireEvent.click(within(await menuFor("Angebot")).getByRole("menuitem", { name: "Kunden, Konto Firma" }));
    await waitFor(() => expect(calls("transfer_messages")).toEqual([transferArgs([10])]));
    await waitFor(() => expect(screen.queryByText("Angebot")).toBeNull());
    expect(calls("move_messages")).toEqual([]);
    await waitFor(() => expect(toasts.map((t) => t.text)).toEqual(["Nachricht nach „Firma · Kunden“ verschoben"]));
    expect(screen.queryByTestId("verschieben-fortschritt")).toBeNull();
  });

  it("im selben Konto bleibt es beim bisherigen Weg", async () => {
    await show();
    await fireEvent.click(within(await menuFor("Angebot")).getByRole("menuitem", { name: "Projekte, Konto Privat" }));
    await waitFor(() => expect(calls("move_messages")).toHaveLength(1));
    expect(calls("transfer_messages")).toEqual([]);
  });
});

describe("Ziehen", () => {
  let unter: Element | null = null;
  const point = (el: Element, type: string, x: number, y: number) => {
    const e = new MouseEvent(type, { bubbles: true, cancelable: true, clientX: x, clientY: y, button: 0 });
    el.dispatchEvent(e);
    return tick();
  };
  beforeEach(() => {
    (document as { elementFromPoint: unknown }).elementFromPoint = () => unter;
  });

  const target = (account: string, name: RegExp) =>
    within(screen.getByRole("list", { name: `Ordner von ${account}` })).getByRole("button", { name }).closest(".item")!;

  it("auf einen Ordner des anderen Kontos", async () => {
    await show();
    await point(row("Angebot"), "pointerdown", 10, 10);
    unter = target("Firma", /^Kunden/);
    await point(window as unknown as Element, "pointermove", 60, 60);
    expect(unter.classList.contains("droptarget")).toBe(true);
    await point(window as unknown as Element, "pointerup", 60, 60);
    await waitFor(() => expect(calls("transfer_messages")).toEqual([transferArgs([10])]));
  });

  it("gemeinsamer Posteingang: Posteingang des anderen Kontos ja, eigener nein", async () => {
    await show();
    await fireEvent.click(await screen.findByTestId("alle-posteingaenge"));
    await screen.findByText("Firmenpost");
    await point(row("Angebot"), "pointerdown", 10, 10);
    unter = null;
    await point(window as unknown as Element, "pointermove", 60, 60);
    expect(target("Privat", /^Posteingang/).hasAttribute("data-drop-folder")).toBe(false);
    unter = target("Firma", /^Posteingang/);
    expect(unter.getAttribute("data-drop-folder")).toBe("11");
    await point(window as unknown as Element, "pointerup", 60, 60);
    await waitFor(() => expect(calls("transfer_messages")).toEqual([transferArgs([10], 11)]));
  });
});

describe("Verschlüsselte Nachrichten", () => {
  it("Abbrechen verschiebt nichts, Bestätigen verschiebt", async () => {
    await show();
    await fireEvent.click(within(await menuFor("Geheim")).getByRole("menuitem", { name: "Kunden, Konto Firma" }));
    const dialog = await screen.findByTestId("verschieben-rueckfrage");
    expect(dialog.textContent).toContain("„Firma“");
    expect(calls("transfer_messages")).toEqual([]);
    await fireEvent.keyDown(dialog, { key: "Escape" });
    expect(screen.queryByTestId("verschieben-rueckfrage")).toBeNull();
    expect(calls("transfer_messages")).toEqual([]);

    await fireEvent.click(within(await menuFor("Geheim")).getByRole("menuitem", { name: "Kunden, Konto Firma" }));
    await fireEvent.click(await screen.findByTestId("verschieben-bestaetigen"));
    await waitFor(() => expect(calls("transfer_messages")).toEqual([transferArgs([12])]));
  });
});

describe("Mehrere Nachrichten", () => {
  it("Teilerfolg: Verschobenes verschwindet, Rest bleibt, Meldung nennt beides", async () => {
    report = () => {
      inbox = inbox.filter((m) => m.id !== 11);
      return { moved: [11], error: "Ziel hat abgelehnt." };
    };
    await show();
    await fireEvent.click(row("Rechnung"), { ctrlKey: true });
    await fireEvent.click(row("Angebot"), { ctrlKey: true });
    await fireEvent.change(await screen.findByTestId("mehrere-verschieben"), { target: { value: "14" } });
    expect((await screen.findByRole("alert")).textContent).toBe("1 von 2 Nachrichten verschoben. Ziel hat abgelehnt.");
    await waitFor(() => expect(screen.queryByText("Rechnung")).toBeNull());
    expect(row("Angebot")).toBeTruthy();
    expect(toasts).toHaveLength(0);
  });

  it("große Auswahl in Paketen; nach einem Fehler kein weiteres Paket", async () => {
    inbox = Array.from({ length: 50 }, (_, i) => mail(100 + i, i === 0 ? "Angebot" : `Nr ${i}`));
    let n = 0;
    const ok = report;
    report = (ids) => (++n === 2 ? { moved: [], error: "Verbindung weg." } : ok(ids));
    await show();
    await fireEvent.click(row("Angebot"), { ctrlKey: true });
    await fireEvent.click(row("Nr 49"), { shiftKey: true });
    await fireEvent.change(await screen.findByTestId("mehrere-verschieben"), { target: { value: "14" } });
    expect((await screen.findByRole("alert")).textContent).toContain("20 von 50");
    expect(calls("transfer_messages").map((c) => c.messageIds.length)).toEqual([20, 20]);
  });

  it("gemeinsamer Posteingang: je Konto der passende Weg", async () => {
    await show();
    await fireEvent.click(await screen.findByTestId("alle-posteingaenge"));
    await screen.findByText("Firmenpost");
    await fireEvent.click(row("Angebot"), { ctrlKey: true });
    await fireEvent.click(row("Firmenpost"), { ctrlKey: true });
    await fireEvent.change(await screen.findByTestId("mehrere-verschieben"), { target: { value: "14" } });
    await waitFor(() => expect(calls("transfer_messages")).toEqual([transferArgs([10])]));
    await waitFor(() =>
      expect(calls("move_messages")).toEqual([{ accountId: "b", folderId: 11, messageIds: [21], targetFolderId: 14 }]),
    );
  });

  it("Verbindung scheitert: Liste bleibt, Fehler sichtbar", async () => {
    report = () => {
      throw "Firma: Server nicht erreichbar.";
    };
    await show();
    await fireEvent.click(within(await menuFor("Angebot")).getByRole("menuitem", { name: "Kunden, Konto Firma" }));
    expect((await screen.findByRole("alert")).textContent).toBe("Firma: Server nicht erreichbar.");
    expect(screen.getAllByRole("option")).toHaveLength(3);
  });
});
