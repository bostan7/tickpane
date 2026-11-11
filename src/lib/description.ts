// A task's description as the page shows it. Todoist keeps it as the user
// wrote it, in Markdown. It is shown as text and never inserted as HTML: the
// page puts each part in as text, so `<b>` in a description is just that.
// Web addresses (http and https) become parts of their own, which the page
// makes clickable; anything else that looks like a link stays text. The
// common Markdown marks are taken off, as they are in task names, and list
// marks become bullets. Pure functions, so the rules can be tested.

export type DescriptionPart =
  /** Text, line breaks included. */
  | { kind: "text"; text: string }
  /** A web address, shown as `text`. */
  | { kind: "link"; text: string; url: string };

const WEB = /^https?:\/\//i;

// In this order: a Markdown link [text](target "title"), an address in angle
// brackets <https://…>, then a bare address. The target of a Markdown link is
// taken whatever its scheme, and only made a link if it is a web address.
const LINKS = /\[([^\]\n]+)\]\(\s*<?([^\s()<>]+(?:\([^\s()<>]*\)[^\s()<>]*)*)>?(?:\s+"[^"\n]*")?\s*\)|<(https?:\/\/[^\s<>]+)>|(https?:\/\/[^\s<>]+)/gi;

/** Splits a description into text and web addresses, in order. */
export function descriptionParts(markdown: string): DescriptionPart[] {
  const parts: DescriptionPart[] = [];
  const text = (written: string) => {
    if (written === "") return;
    const last = parts.at(-1);
    if (last?.kind === "text") last.text += written;
    else parts.push({ kind: "text", text: written });
  };

  // The marks at the start of a line go first, while the lines are whole; no address starts with one.
  const source = lineMarks(markdown.replace(/\r\n?/g, "\n"));
  let at = 0;
  for (const match of source.matchAll(LINKS)) {
    const start = match.index ?? 0;
    const [whole, label, target, angled, bare] = match;
    let end = start + whole.length;
    text(source.slice(at, start));
    if (label !== undefined) {
      // A link written as [text](target): its text, and the target only if it is a web address.
      const shown = plainMarks(label);
      if (WEB.test(target)) parts.push({ kind: "link", text: shown, url: target });
      else text(shown);
    } else if (angled !== undefined) {
      parts.push({ kind: "link", text: angled, url: angled });
    } else {
      const url = withoutTrailingPunctuation(bare);
      parts.push({ kind: "link", text: url, url });
      // What was cut off the end goes back to being text.
      end = start + url.length;
    }
    at = end;
  }
  text(source.slice(at));

  return tidy(parts);
}

/** The text of a description with its links as they read, for a tooltip or a summary. */
export function descriptionText(markdown: string): string {
  return descriptionParts(markdown)
    .map((part) => part.text)
    .join("");
}

/**
 * A bare address ends before the punctuation that follows it in a sentence:
 * "see https://example.com." A closing bracket belongs to the address only
 * if the address opened one, as in "https://en.wikipedia.org/wiki/Foo_(bar)".
 */
function withoutTrailingPunctuation(url: string): string {
  let end = url.length;
  for (;;) {
    const last = url[end - 1];
    if (end > 0 && ".,;:!?'\"*_~".includes(last)) {
      end--;
    } else if (last === ")" && count(url.slice(0, end), "(") < count(url.slice(0, end), ")")) {
      end--;
    } else {
      break;
    }
  }
  return url.slice(0, end);
}

function count(text: string, character: string): number {
  return text.split(character).length - 1;
}

/** Takes the marks off the text between links, keeping its line breaks. */
function tidy(parts: DescriptionPart[]): DescriptionPart[] {
  const shown: DescriptionPart[] = [];
  for (const part of parts) {
    const each = part.kind === "text" ? { kind: "text" as const, text: plainMarks(part.text) } : part;
    if (each.kind === "text" && each.text === "") continue;
    shown.push(each);
  }
  // No blank lines before the first line or after the last.
  const first = shown[0];
  if (first?.kind === "text") first.text = first.text.replace(/^\s*\n/, "");
  const last = shown.at(-1);
  if (last?.kind === "text") last.text = last.text.replace(/\s+$/, "");
  return shown.filter((part) => part.kind === "link" || part.text !== "");
}

/** Heading marks and list marks at the start of a line. */
function lineMarks(text: string): string {
  return (
    text
      // "## Notes" reads "Notes".
      .replace(/^[ \t]*#{1,6}[ \t]+/gm, "")
      // "- item", "* item" and "+ item" read as bullets; the space is part of the mark.
      .replace(/^([ \t]*)[-*+][ \t]+/gm, "$1• ")
  );
}

/**
 * **bold**, __bold__, *italic*, _italic_, ~~struck~~ and `code` read as their
 * text. The marks must hug the text and not sit inside a word, so names such
 * as snake_case_name are left alone. Within one line only.
 */
function plainMarks(text: string): string {
  return text
    .replace(/(^|[^\w*])(\*\*|__)(?=\S)([^\n]+?)(?<=\S)\2(?![\w*])/g, "$1$3")
    .replace(/(^|[^\w*])(\*|_)(?=\S)([^\n]+?)(?<=\S)\2(?![\w*])/g, "$1$3")
    .replace(/~~(?=\S)([^\n]+?)(?<=\S)~~/g, "$1")
    .replace(/`([^`\n]+)`/g, "$1");
}
