// Markdown aus dem angezeigten Inhalt einer Nachricht, zum Kopieren. Bewusst
// nicht aus dem mitgesendeten Rohtext: In die Zwischenablage kommt nur, was zu
// sehen war.
import type { ChatElement, ChatMessage, ChatNode } from "./api";

const BLOCKS = new Set<string>(["p", "pre", "hr", "blockquote", "ul", "ol", "table", "h1", "h2", "h3", "h4", "h5", "h6"]);
const isBlock = (n: ChatNode): n is ChatElement => typeof n !== "string" && BLOCKS.has(n.t);

/** Umrandung aus Backticks, länger als jede im Inhalt. */
function fence(text: string, min: number): string {
  const longest = Math.max(0, ...(text.match(/`+/g) ?? []).map((m) => m.length));
  return "`".repeat(Math.max(min, longest + 1));
}

export function plainText(nodes: ChatNode[]): string {
  return nodes.map((n) => (typeof n === "string" ? n : n.t === "br" ? "\n" : (n.code ?? plainText(n.c ?? [])))).join("");
}

function inline(nodes: ChatNode[]): string {
  return nodes
    .map((n) => {
      if (typeof n === "string") return n;
      const c = n.c ?? [];
      switch (n.t) {
        case "br":
          return "\n";
        case "strong":
          return `**${inline(c)}**`;
        case "em":
          return `*${inline(c)}*`;
        case "s":
          return `~~${inline(c)}~~`;
        case "code": {
          const text = plainText(c);
          const f = fence(text, 1);
          const pad = text.startsWith("`") || text.endsWith("`") ? " " : "";
          return f + pad + text + pad + f;
        }
        case "a": {
          const label = inline(c);
          return label === n.href || /^https?:\/\/\S+$/.test(label) ? label : `[${label}](${n.href})`;
        }
        default:
          return isBlock(n) ? block(n) : inline(c);
      }
    })
    .join("");
}

const indent = (text: string, first: string, rest: string) => text.split("\n").map((l, i) => (i ? (l ? rest : "") : first) + l).join("\n");

function row(cells: ChatNode[]): string {
  // `|` maskieren. Schrägstriche direkt davor verdoppeln, sonst höben sie die
  // Maskierung auf und die Zelle zerfiele in zwei.
  const pipe = (m: string) => (m.endsWith("|") ? "\\".repeat(2 * m.length - 1) + "|" : m);
  const text = (n: ChatNode) => (typeof n === "string" ? n : inline(n.c ?? [])).replace(/\n/g, " ").replace(/\\+\|?|\|/g, pipe);
  return `| ${cells.filter((c) => typeof c !== "string").map(text).join(" | ")} |`;
}

function block(e: ChatElement): string {
  const c = e.c ?? [];
  switch (e.t) {
    case "pre": {
      const f = fence(e.code ?? "", 3);
      return `${f}${e.lang ?? ""}\n${e.code ?? ""}\n${f}`;
    }
    case "hr":
      return "---";
    case "blockquote":
      return blocks(c, "\n\n")
        .split("\n")
        .map((l) => (l ? `> ${l}` : ">"))
        .join("\n");
    case "ul":
    case "ol": {
      let no = e.start ?? 1;
      return c
        .filter((i) => typeof i !== "string")
        .map((i) => {
          const mark = e.t === "ol" ? `${no++}. ` : "- ";
          return indent(blocks(i.c ?? [], "\n"), mark, " ".repeat(mark.length));
        })
        .join("\n");
    }
    case "table": {
      const rows = c.flatMap((s) => (typeof s === "string" ? [] : s.t === "tr" ? [s] : (s.c ?? []))).filter((r) => typeof r !== "string");
      const [head, ...rest] = rows.map((r) => r.c ?? []);
      if (!head) return "";
      const line = `|${" --- |".repeat(head.filter((h) => typeof h !== "string").length)}`;
      return [row(head), line, ...rest.map(row)].join("\n");
    }
    case "p":
      return blocks(c, "\n\n");
    default:
      return `${"#".repeat(Number(e.t.slice(1)))} ${inline(c)}`;
  }
}

/** Absätze und dazwischen stehender Text. */
function blocks(nodes: ChatNode[], gap: string): string {
  const out: string[] = [];
  let run: ChatNode[] = [];
  const flush = () => {
    if (run.length) out.push(inline(run));
    run = [];
  };
  for (const n of nodes) {
    if (isBlock(n)) {
      flush();
      out.push(block(n));
    } else run.push(n);
  }
  flush();
  return out.join(gap);
}

export const messageMarkdown = (m: Pick<ChatMessage, "text" | "content">): string =>
  m.content ? blocks(m.content, "\n\n") : m.text;
