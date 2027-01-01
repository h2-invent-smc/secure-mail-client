// Makros: gemeinsame Texte für Einstellungen und Rückfrage.
import type { Macro, MacroStep } from "./api";

/** Reihenfolge wie im Menü der Einstellungen. */
export const STEPS: { id: MacroStep["kind"]; label: string }[] = [
  { id: "markRead", label: "Als gelesen markieren" },
  { id: "markUnread", label: "Als ungelesen markieren" },
  { id: "flag", label: "Markieren (Fahne)" },
  { id: "label", label: "Label setzen" },
  { id: "reply", label: "Antwort senden" },
  { id: "forward", label: "Weiterleiten" },
  { id: "move", label: "In Ordner verschieben" },
  { id: "spam", label: "Als Spam (in den Spam-Ordner)" },
];

/** Höchstzahl Nachrichten auf einmal, wenn das Makro Mails verschickt. */
export const MAX_SENDING = 100;

export const sendsMail = (m: Macro) => m.steps.some((s) => s.kind === "reply" || s.kind === "forward");
/** Mails, die für eine Nachricht hinausgehen. */
export const mailsPerMessage = (m: Macro) => m.steps.filter((s) => s.kind === "reply" || s.kind === "forward").length;
export const moveTarget = (m: Macro) => m.steps.find((s) => s.kind === "move")?.folderId ?? null;
