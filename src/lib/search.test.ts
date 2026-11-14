import { describe, expect, it } from "vitest";
import { findAll, fold, labelTerm, matchTask, snippet, terms, type Range, type Searchable } from "./search";

const fields = (part: Partial<Searchable> = {}): Searchable => ({ name: "Task", description: null, project: null, labels: [], ...part });
const marked = (text: string, ranges: Range[]) => ranges.map((range) => text.slice(range.start, range.end));

describe("fold", () => {
  it("drops case and accents, Romanian letters included", () => {
    expect(fold("Școală Țară ÂÎ ăâî").folded).toBe("scoala tara ai aai");
    // The old cedilla forms are folded the same way as the comma forms.
    expect(fold("ŞCOALĂ ţară").folded).toBe("scoala tara");
  });

  it("maps each folded character to where it came from, with one entry for the end", () => {
    const { folded, map } = fold("Șa");
    expect(folded).toBe("sa");
    expect(map).toEqual([0, 1, 2]);
  });

  it("folds letters that become two characters, both mapped to the letter", () => {
    const { folded, map } = fold("aßb");
    expect(folded).toBe("assb");
    expect(map).toEqual([0, 1, 1, 2, 3]);
    expect(fold("Æon œuf").folded).toBe("aeon oeuf");
    expect(fold("łódź đ ø ı").folded).toBe("lodz d o i");
  });

  it("keeps offsets right across characters of two UTF-16 units", () => {
    const text = "😀É";
    const { folded, map } = fold(text);
    expect(folded).toBe("😀e");
    // The emoji takes two units of the original and two of the folded text.
    expect(map).toEqual([0, 0, 2, 3]);
  });

  it("does not turn a dotted capital I into two letters", () => {
    expect(fold("İstanbul").folded).toBe("istanbul");
  });
});

describe("terms", () => {
  it("folds, splits on whitespace and leaves out empty words and repeats", () => {
    expect(terms("  Școala   SCOALA mare ")).toEqual(["scoala", "mare"]);
    expect(terms("")).toEqual([]);
    expect(terms("   ")).toEqual([]);
  });

  it("keeps at most eight", () => {
    expect(terms("a b c d e f g h i j")).toEqual(["a", "b", "c", "d", "e", "f", "g", "h"]);
  });
});

describe("findAll", () => {
  it("finds a word whatever its case and accents, and highlights the original letters", () => {
    const text = "Mergi la școală mâine";
    expect(marked(text, findAll(text, terms("scoala")))).toEqual(["școală"]);
    expect(marked("ŞCOALĂ", findAll("ŞCOALĂ", terms("scoala")))).toEqual(["ŞCOALĂ"]);
    expect(findAll("școală", terms("SCOALA"))).toEqual([{ start: 0, end: 6 }]);
  });

  it("finds a word inside another and every place it occurs", () => {
    expect(findAll("banana", ["ana"])).toEqual([{ start: 1, end: 6 }]);
    expect(findAll("ab cab", ["ab"])).toEqual([
      { start: 0, end: 2 },
      { start: 4, end: 6 },
    ]);
  });

  it("sorts the ranges of several terms and merges those that overlap or touch", () => {
    expect(findAll("one two three", ["three", "one"])).toEqual([
      { start: 0, end: 3 },
      { start: 8, end: 13 },
    ]);
    expect(findAll("foobar", ["foo", "bar"])).toEqual([{ start: 0, end: 6 }]);
    expect(findAll("foobar", ["oob", "bar"])).toEqual([{ start: 1, end: 6 }]);
  });

  it("covers a whole letter that folds to two characters", () => {
    const text = "Straße";
    expect(marked(text, findAll(text, ["strasse"]))).toEqual(["Straße"]);
    // A term that ends between the two folded characters still highlights the whole letter.
    expect(marked(text, findAll(text, ["stras"]))).toEqual(["Straß"]);
    expect(marked(text, findAll(text, ["ss"]))).toEqual(["ß"]);
  });

  it("gives offsets into the original after a surrogate pair", () => {
    const text = "😀 Școala";
    expect(marked(text, findAll(text, ["scoala"]))).toEqual(["Școala"]);
  });

  it("finds nothing in empty text or for no terms", () => {
    expect(findAll("", ["a"])).toEqual([]);
    expect(findAll("abc", [])).toEqual([]);
    expect(findAll("abc", [""])).toEqual([]);
  });
});

describe("matchTask", () => {
  it("is null without terms or unless every term is found somewhere", () => {
    expect(matchTask(fields({ name: "Buy milk" }), [])).toBeNull();
    expect(matchTask(fields({ name: "Buy milk" }), ["milk", "bread"])).toBeNull();
    expect(matchTask(fields({ name: "Buy milk" }), ["bread"])).toBeNull();
  });

  it("finds words in different fields, and marks each field", () => {
    const match = matchTask(
      fields({ name: "Call Ana", description: "about the school fees", project: "Școală", labels: ["phone", "urgent"] }),
      terms("ana scoala urgent"),
    )!;
    expect(match.name).toEqual([{ start: 5, end: 8 }]);
    expect(match.project).toEqual([{ start: 0, end: 6 }]);
    expect(match.labels).toEqual([[], [{ start: 0, end: 6 }]]);
    expect(match.description).toEqual([]);
  });

  it("scores a word start in the name 4, inside the name 3, project or label 2, description 1", () => {
    const score = (part: Partial<Searchable>, term: string) => matchTask(fields(part), [term])!.score;
    expect(score({ name: "Write report" }, "rep")).toBe(4);
    expect(score({ name: "Write report" }, "write")).toBe(4);
    expect(score({ name: "Preport" }, "rep")).toBe(3);
    expect(score({ name: "Other", project: "Report" }, "rep")).toBe(2);
    expect(score({ name: "Other", labels: ["xreport"] }, "rep")).toBe(2);
    expect(score({ name: "Other", description: "the report" }, "rep")).toBe(1);
  });

  it("takes the best field for a term, and adds the terms up", () => {
    expect(matchTask(fields({ name: "Report", project: "Report", description: "report" }), ["rep"])!.score).toBe(4);
    expect(matchTask(fields({ name: "Write report", description: "for Ana" }), ["rep", "ana"])!.score).toBe(5);
  });

  it("treats a word after a digit or letter as inside, and after punctuation as a start", () => {
    expect(matchTask(fields({ name: "x-ray" }), ["ray"])!.score).toBe(4);
    expect(matchTask(fields({ name: "xray" }), ["ray"])!.score).toBe(3);
  });

  it("ignores a field that is null", () => {
    expect(matchTask(fields({ name: "Other" }), ["school"])).toBeNull();
  });

  it("finds a tag typed with its # or a label with its @, and marks it without the sign", () => {
    const task = fields({ name: "Trailing tags", labels: ["home", "errand"] });
    const byHash = matchTask(task, terms("#errand"))!;
    expect(byHash.score).toBe(2);
    expect(byHash.labels).toEqual([[], [{ start: 0, end: 6 }]]);
    expect(matchTask(task, terms("@Errand"))!.labels).toEqual([[], [{ start: 0, end: 6 }]]);
    // Accents are folded as for any term: "#sedinta" finds the tag "ședință".
    expect(matchTask(fields({ name: "Romanian tag", labels: ["ședință"] }), terms("#sedinta"))!.labels).toEqual([[{ start: 0, end: 7 }]]);
    expect(matchTask(task, terms("#errands"))).toBeNull();
  });

  it("looks for a # term as typed in the name, where an inline tag stays", () => {
    const inline = matchTask(fields({ name: "An inline #tag in the sentence" }), terms("#tag"))!;
    expect(marked("An inline #tag in the sentence", inline.name)).toEqual(["#tag"]);
    // The sign alone is a term like any other, never an empty one.
    expect(matchTask(fields({ name: "Other", labels: ["home"] }), terms("#"))).toBeNull();
  });
});

describe("labelTerm", () => {
  it("drops one leading # or @, and only before something", () => {
    expect(labelTerm("#errand")).toBe("errand");
    expect(labelTerm("@phone")).toBe("phone");
    expect(labelTerm("errand")).toBe("errand");
    expect(labelTerm("#")).toBe("#");
    expect(labelTerm("##x")).toBe("#x");
    expect(labelTerm("a#b")).toBe("a#b");
  });
});

describe("snippet", () => {
  it("leaves a short text whole", () => {
    expect(snippet("a short note", [{ start: 2, end: 7 }])).toEqual({ text: "a short note", marks: [{ start: 2, end: 7 }] });
    expect(snippet("anything at all", [], 5)).toEqual({ text: "anything at all", marks: [] });
  });

  it("cuts about `width` characters around the first mark, with … where cut, and shifts the marks", () => {
    const text = `${"a".repeat(100)} needle ${"b".repeat(100)}`;
    const start = text.indexOf("needle");
    const result = snippet(text, [{ start, end: start + 6 }], 40);
    expect(result.text.startsWith("…")).toBe(true);
    expect(result.text.endsWith("…")).toBe(true);
    expect(result.text.length).toBe(42);
    expect(marked(result.text, result.marks)).toEqual(["needle"]);
  });

  it("has no leading … when the match is near the start", () => {
    const text = `needle ${"b".repeat(100)}`;
    const result = snippet(text, [{ start: 0, end: 6 }], 40);
    expect(result.text.startsWith("needle")).toBe(true);
    expect(result.text.endsWith("…")).toBe(true);
    expect(result.marks).toEqual([{ start: 0, end: 6 }]);
  });

  it("has no trailing … when the match is near the end, and still fills the width", () => {
    const text = `${"b".repeat(100)} needle`;
    const start = text.indexOf("needle");
    const result = snippet(text, [{ start, end: start + 6 }], 40);
    expect(result.text.startsWith("…")).toBe(true);
    expect(result.text.endsWith("needle")).toBe(true);
    expect(result.text.length).toBe(41);
    expect(marked(result.text, result.marks)).toEqual(["needle"]);
  });

  it("keeps the other marks that fall in the piece, cuts one that sticks out and drops those outside", () => {
    const text = `${"x".repeat(50)}ab cd${"y".repeat(50)}ab`;
    const marks = [
      { start: 50, end: 52 },
      { start: 53, end: 55 },
      { start: 65, end: 75 },
      { start: 105, end: 107 },
    ];
    const result = snippet(text, marks, 30);
    expect(marked(result.text, result.marks)).toEqual(["ab", "cd", "yyyyy"]);
  });

  it("does not cut a character of two UTF-16 units in half", () => {
    const text = `${"😀".repeat(40)}needle${"😀".repeat(40)}`;
    const start = text.indexOf("needle");
    for (const width of [20, 21, 22, 23]) {
      const result = snippet(text, [{ start, end: start + 6 }], width);
      expect(result.text).not.toMatch(/(^|…)[\uDC00-\uDFFF]/u);
      expect(result.text).not.toMatch(/[\uD800-\uDBFF](…|$)/u);
      expect(marked(result.text, result.marks)).toEqual(["needle"]);
    }
  });
});
