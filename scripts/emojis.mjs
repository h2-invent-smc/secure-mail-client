// Erzeugt src/lib/emojis.de.json für die Emoji-Auswahl: Gruppen mit Emoji,
// deutschem Namen und Suchwörtern, ohne Hauttöne.
//
// Quelle: emojibase-data 18.0.0 (MIT, https://emojibase.dev), dort aus Unicode
// CLDR. Aufruf mit dem ausgepackten Paket:
//   npm pack emojibase-data@18.0.0 && tar xzf emojibase-data-18.0.0.tgz
//   node scripts/emojis.mjs package
import { readFileSync, writeFileSync } from "node:fs";

const dir = process.argv[2];
const read = (f) => JSON.parse(readFileSync(`${dir}/de/${f}`, "utf8"));
// Neuere Emojis fehlen in vielen Systemschriften.
const MAX_VERSION = 15.1;

const groups = read("messages.json")
  .groups.filter((g) => g.key !== "component")
  .map((g) => ({
    name: g.message.replaceAll("&", "und"),
    emojis: read("data.json")
      .filter((e) => e.group === g.order && e.version <= MAX_VERSION)
      .sort((a, b) => a.order - b.order)
      .map((e) => [e.emoji, e.label, (e.tags ?? []).filter((t) => !e.label.includes(t)).join(" ")]),
  }));
writeFileSync(new URL("../src/lib/emojis.de.json", import.meta.url), JSON.stringify(groups).replaceAll("],[", "],\n[") + "\n");
