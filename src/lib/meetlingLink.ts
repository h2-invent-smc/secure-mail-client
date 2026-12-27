/** Führt der Link zur Meetling-Installation, bei der der Nutzer angemeldet
 *  ist? Nur dann öffnet ihn der Termin ohne Rückfrage (Vorgabe Andreas
 *  2026-12-27). Verglichen wird der ganze Ursprung (HTTPS, Host, Port); alles
 *  Mehrdeutige (Zugangsdaten, `\`, Leerraum) wird weiter bestätigt. */
export function isOwnMeetling(href: string, base: string | null): boolean {
  if (!base || /[\\@\s]/.test(href)) return false;
  try {
    const u = new URL(href);
    return u.protocol === "https:" && u.origin === new URL(base).origin;
  } catch {
    return false;
  }
}
