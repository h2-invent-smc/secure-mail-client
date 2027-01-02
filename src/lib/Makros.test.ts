// Makros: anlegen, auf eine oder mehrere Nachrichten anwenden, Rückfrage
// vor dem Senden, Teilerfolg ohne doppelte Auswahl.
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...a: unknown[]) => invoke(...a) }));
vi.mock("@tauri-apps/api/event", () => ({ listen: () => Promise.resolve(() => {}) }));

import type { Macro, MacroReport } from "./api";
import MacrosSettings from "./MacrosSettings.svelte";
import Mailbox from "./Mailbox.svelte";
import Settings from "./Settings.svelte";
import { toasts } from "./toast.svelte";

const accounts = [
  { id: "a", name: "Privat", email: "alice@example.org" },
  { id: "b", name: "Firma", email: "alice@example.com" },
];
const folder = (id: number, name: string, specialUse: string | null) => ({
  id, name, displayName: name, specialUse, selectable: true, total: 0, unread: 0,
});
const folders: Record<string, unknown[]> = {
  a: [folder(1, "INBOX", "inbox"), folder(3, "Erledigt", null)],
  b: [folder(11, "INBOX", "inbox"), folder(14, "Kunden", null)],
};
const mail = (id: number, subject: string, encrypted = false) => ({
  id, subject, from: "bob@example.org", date: id, seen: true, flagged: false, preview: "", encrypted,
});
const ablegen: Macro = { id: "m1", name: "Ablegen", steps: [{ kind: "flag" }, { kind: "move", folderId: 3 }] };
const danke: Macro = { id: "m2", name: "Danke sagen", steps: [{ kind: "reply", text: "Vielen Dank!" }, { kind: "move", folderId: 3 }] };
const firma: Macro = { id: "m3", name: "An Firma", steps: [{ kind: "move", folderId: 14 }] };

let inbox: ReturnType<typeof mail>[] = [];
let macros: Macro[] = [];
let report: (ids: number[]) => MacroReport;
const ok = (ids: number[], sent = 0): MacroReport => {
  inbox = inbox.filter((m) => !ids.includes(m.id));
  return { done: ids, moved: ids, sent, error: null };
};

beforeEach(() => {
  toasts.splice(0);
  inbox = [mail(10, "Angebot"), mail(11, "Rechnung"), mail(12, "Geheim", true)];
  macros = [ablegen, danke, firma];
  report = (ids) => ok(ids);
  invoke.mockReset();
  invoke.mockImplementation(async (cmd: string, args: Record<string, unknown>) => {
    if (cmd === "list_accounts") return accounts;
    if (cmd === "list_folders") return folders[args.accountId as string];
    if (cmd === "list_messages") return args.folderId === 1 ? inbox : [];
    if (cmd === "list_unified_inbox")
      return [...inbox.map((m) => ({ ...m, accountId: "a", folderId: 1 })), { ...mail(21, "Firmenpost"), accountId: "b", folderId: 11 }];
    if (cmd === "labels_list") return [{ name: "Wichtig", keyword: "Wichtig" }];
    if (cmd === "macros_list") return macros;
    if (cmd === "macros_save") {
      const m = { ...(args.item as Macro), id: "neu" };
      macros = [...macros, m];
      return m;
    }
    if (cmd === "macro_run") return report(args.messageIds as number[]);
    if (/_list$|^list_/.test(cmd)) return [];
    return undefined;
  });
});
afterEach(cleanup);

const row = (t: string) => screen.getByText(t).closest("[role=option]") as HTMLElement;
const calls = (cmd: string) => invoke.mock.calls.filter((c) => c[0] === cmd).map((c) => c[1]);
const onsettings = vi.fn();

async function show() {
  onsettings.mockReset();
  render(Mailbox, { onsettings, onlock: () => {} });
  await screen.findByText("Angebot");
  await waitFor(() => expect(calls("macros_list")).toHaveLength(1));
}
async function choose(on: string, name: string) {
  await fireEvent.contextMenu(row(on));
  await fireEvent.click(screen.getByTestId("ctx-makro"));
  const sub = await screen.findByRole("menu", { name: "Makros" });
  await fireEvent.click(within(sub).getByRole("menuitem", { name }));
}
const mark = (t: string) => fireEvent.click(row(t), { ctrlKey: true });

describe("Anwenden", () => {
  it("ohne Versand sofort, Nachricht verschwindet", async () => {
    await show();
    await choose("Angebot", "Ablegen");
    await waitFor(() => expect(calls("macro_run")).toEqual([{ id: "m1", accountId: "a", folderId: 1, messageIds: [10] }]));
    await waitFor(() => expect(screen.queryByText("Angebot")).toBeNull());
    expect(toasts.map((t) => t.text)).toEqual(["Makro „Ablegen“ auf die Nachricht angewendet"]);
  });

  it("mit Versand erst nach Rückfrage, Abbrechen sendet nichts", async () => {
    await show();
    await mark("Angebot");
    await mark("Rechnung");
    await choose("Angebot", "Danke sagen");
    const dialog = await screen.findByTestId("makro-rueckfrage");
    expect(dialog.textContent).toContain("2 E-Mails");
    expect(dialog.textContent).toContain("Vielen Dank!");
    await fireEvent.click(within(dialog).getByRole("button", { name: "Abbrechen" }));
    expect(calls("macro_run")).toEqual([]);

    await choose("Angebot", "Danke sagen");
    await fireEvent.click(await screen.findByTestId("makro-bestaetigen"));
    await waitFor(() => expect(calls("macro_run")).toHaveLength(1));
    expect([...(calls("macro_run")[0].messageIds as number[])].sort()).toEqual([10, 11]);
  });

  it("gehaltene Eingabetaste bestätigt nicht", async () => {
    await show();
    await choose("Angebot", "Danke sagen");
    const b = await screen.findByTestId("makro-bestaetigen");
    expect(await fireEvent.keyDown(b, { key: "Enter", repeat: true })).toBe(false);
    expect(await fireEvent.keyDown(b, { key: "Enter" })).toBe(true);
  });

  it("Auswahlleiste: Makro auf alle ausgewählten", async () => {
    await show();
    await mark("Angebot");
    await mark("Rechnung");
    await fireEvent.change(await screen.findByTestId("mehrere-makro"), { target: { value: "m1" } });
    await waitFor(() => expect(calls("macro_run")).toHaveLength(1));
  });

  it("verschlüsselt in ein anderes Konto: Rückfrage", async () => {
    await show();
    await choose("Geheim", "An Firma");
    expect((await screen.findByTestId("makro-rueckfrage")).textContent).toContain("„Firma“");
    expect(calls("macro_run")).toEqual([]);
  });

  it("gemeinsamer Posteingang: ein Aufruf je Konto", async () => {
    await show();
    await fireEvent.click(screen.getByRole("button", { name: /Alle Posteingänge/ }));
    await screen.findByText("Firmenpost");
    await mark("Angebot");
    await mark("Firmenpost");
    await choose("Firmenpost", "Ablegen");
    await waitFor(() => expect(calls("macro_run").map((c) => c.accountId).sort()).toEqual(["a", "b"]));
  });

  it("Teilerfolg: Meldung, nur Unerledigtes bleibt ausgewählt", async () => {
    report = () => ({ ...ok([10], 1), error: "Der Server hat die Nachricht abgelehnt (550)." });
    await show();
    await mark("Angebot");
    await mark("Rechnung");
    await mark("Geheim");
    await choose("Angebot", "Danke sagen");
    await fireEvent.click(await screen.findByTestId("makro-bestaetigen"));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toBe("Makro „Danke sagen“: 1 von 3 Nachrichten bearbeitet. Der Server hat die Nachricht abgelehnt (550).");
    await waitFor(() => expect(screen.getByTestId("mehrfachauswahl").textContent).toContain("2 Nachrichten ausgewählt"));
    expect(toasts).toHaveLength(0);
  });

  it("höchstens 100 Nachrichten, wenn gesendet wird; sonst in Paketen", async () => {
    inbox = Array.from({ length: 101 }, (_, i) => mail(100 + i, `Mail ${i}`));
    inbox.push(mail(10, "Angebot"));
    await show();
    await fireEvent.keyDown(row("Angebot"), { key: "a", ctrlKey: true });
    await choose("Angebot", "Danke sagen");
    expect(screen.queryByTestId("makro-rueckfrage")).toBeNull();
    expect(toasts[0]?.text).toContain("höchstens 100");
    expect(calls("macro_run")).toEqual([]);
  });

  it("ohne Makros führt das Menü in die Einstellungen", async () => {
    macros = [];
    await show();
    await choose("Angebot", "Makro anlegen …");
    expect(onsettings).toHaveBeenCalledWith("makros");
  });
});

describe("Einstellungen", () => {
  it("legt ein Makro mit Antwort, Weiterleitung und Ziel an", async () => {
    macros = [];
    render(MacrosSettings);
    await fireEvent.input(await screen.findByTestId("makro-name"), { target: { value: "Rechnung" } });
    await fireEvent.change(screen.getByLabelText("Schritt 1"), { target: { value: "reply" } });
    await fireEvent.input(screen.getByLabelText("Text zu Schritt 1"), { target: { value: "Danke" } });
    await fireEvent.click(screen.getByRole("button", { name: "+ Schritt" }));
    await fireEvent.change(screen.getByLabelText("Schritt 2"), { target: { value: "forward" } });
    await fireEvent.input(screen.getByLabelText("Empfänger zu Schritt 2"), { target: { value: "buch@example.com, chef@example.com" } });
    await fireEvent.click(screen.getByRole("button", { name: "+ Schritt" }));
    await fireEvent.change(screen.getByLabelText("Schritt 3"), { target: { value: "move" } });
    await fireEvent.change(screen.getByLabelText("Zielordner zu Schritt 3"), { target: { value: "14" } });
    expect(screen.getByTestId("makro-hinweis").textContent).toContain("erst, wenn die E-Mail gesendet ist");
    await fireEvent.click(screen.getByTestId("makro-speichern"));
    await screen.findByText("Makro gespeichert.");
    expect(calls("macros_save")[0].item).toEqual({
      id: "",
      name: "Rechnung",
      steps: [
        { kind: "reply", text: "Danke" },
        { kind: "forward", to: ["buch@example.com", "chef@example.com"], text: "" },
        { kind: "move", folderId: 14 },
      ],
    });
  });

  it("löschen erst nach Bestätigung", async () => {
    render(MacrosSettings);
    await fireEvent.click(await screen.findByRole("button", { name: "Löschen …" }));
    expect(calls("macros_delete")).toEqual([]);
    await fireEvent.click(screen.getByRole("button", { name: "Wirklich löschen" }));
    await waitFor(() => expect(calls("macros_delete")).toEqual([{ id: "m1" }]));
  });

  it("öffnet aus dem Menü direkt die Makros", async () => {
    render(Settings, { autoLockMinutes: 15, initialTab: "makros" });
    expect(await screen.findByTestId("makro-name")).toBeTruthy();
  });
});
