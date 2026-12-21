import assert from "node:assert/strict";
import { test } from "node:test";
import { chooseTextFragment, type SelectionContext } from "./textFragment.ts";

type Fragment = NonNullable<ReturnType<typeof chooseTextFragment>>;

const SUMMARY =
  "The terms Internet and World Wide Web are often used without much distinction. However, the two terms do not mean the same thing.";
const DETAIL = "The Internet is a global system of interconnected computer networks. In contrast, the World Wide Web";

const article = () =>
  "Contents\n(Top)\nHistory\nFunction\nWWW prefix\nLinking\n\n" +
  "World Wide Web\n\nThe World Wide Web is an information system.\n\n" +
  "History\n\nThe web was invented at CERN in 1989.\n\n" +
  `Function\n\n${SUMMARY} ${DETAIL} is a global collection of documents and other resources, ` +
  "linked by hyperlinks and URIs.\n\nWWW prefix\n\nThe prefix www is not required.";

const lowered = (text: string) => text.replace(/\s+/g, " ").trim().toLowerCase();

function spanOf(page: string, selected: string): [number, number] {
  const at = lowered(page).indexOf(lowered(selected));
  assert.notEqual(at, -1, "the selection is on the page");
  return [at, at + lowered(selected).length];
}

const isWordChar = (char: string | undefined) => char !== undefined && /[\p{L}\p{N}_]/u.test(char);

function highlighted(page: string, fragment: Fragment): [number, number] | null {
  const blocks = page.split(/[\n\t]/).map(lowered).filter(Boolean);
  const flat = blocks.join(" ");
  const joins: number[] = [];
  let offset = 0;
  for (const block of blocks) {
    offset += block.length;
    joins.push(offset++);
  }
  const inBlock = (at: number, term: string) =>
    flat.startsWith(term, at) && !joins.some((join) => join >= at && join < at + term.length);
  const startBounded = (at: number, term: string) => !(isWordChar(flat[at - 1]) && isWordChar(term[0]));
  const endBounded = (end: number, term: string) => !(isWordChar(term.at(-1)) && isWordChar(flat[end]));
  const found = (term: string, wordStartBounded: boolean, wordEndBounded: boolean) =>
    Array.from({ length: flat.length }, (_, at) => at).filter(
      (at) =>
        inBlock(at, term) &&
        (!wordStartBounded || startBounded(at, term)) &&
        (!wordEndBounded || endBounded(at + term.length, term)),
    );
  const skipWhitespace = (from: number) => {
    let at = from;
    while (flat[at] === " ") at++;
    return at;
  };
  const start = fragment.start.toLowerCase();
  const end = fragment.end?.toLowerCase();
  const suffix = fragment.suffix?.toLowerCase();
  const prefix = fragment.prefix?.toLowerCase();
  const suffixFollows = (after: number) => {
    if (suffix === undefined) return true;
    const at = skipWhitespace(after);
    return inBlock(at, suffix) && endBounded(at + suffix.length, suffix);
  };
  const startMustEndAtBoundary = end !== undefined || suffix === undefined;
  const starts =
    prefix === undefined
      ? found(start, true, startMustEndAtBoundary)
      : found(prefix, true, false)
          .map((at) => skipWhitespace(at + prefix.length))
          .filter((at) => inBlock(at, start) && (!startMustEndAtBoundary || endBounded(at + start.length, start)));
  for (const at of starts) {
    const from = at + start.length;
    if (end === undefined) {
      if (suffixFollows(from)) return [at, from];
      continue;
    }
    const begin = found(end, true, suffix === undefined).find(
      (position) => position >= from && suffixFollows(position + end.length),
    );
    return begin === undefined ? null : [at, begin + end.length];
  }
  return null;
}

const context = (selected: string, before: string, after: string, pageText: string): SelectionContext => ({
  selected,
  before,
  after,
  pageText,
});

test("a range whose end words repeat inside it ends where the selection ends", () => {
  const page = article();
  const selected = `${SUMMARY} ${DETAIL}`;
  const after = " is a global collection of documents and other resources, linked by hyperlinks and URIs.";
  const fragment = chooseTextFragment(context(selected, "", after, page));
  assert.ok(fragment);
  assert.deepEqual(highlighted(page, fragment), spanOf(page, selected), JSON.stringify(fragment));
});

test("a heading and its paragraph are found where the heading repeats in the contents", () => {
  const page = article();
  const selected = `Function\n${SUMMARY}`;
  const after = ` ${DETAIL} is a global collection of documents and other resources.`;
  const fragment = chooseTextFragment(context(selected, "", after, page));
  assert.ok(fragment);
  assert.deepEqual(highlighted(page, fragment), spanOf(page, selected), JSON.stringify(fragment));
});

test("text the page shows between the selected blocks does not hide the selection", () => {
  const page = article().replace("Function\n\nThe terms", "Function\n[edit]\n\nThe terms");
  const selected = `Function\n${SUMMARY}`;
  const fragment = chooseTextFragment(context(selected, "", " The Internet", page));
  assert.ok(fragment);
  const found = highlighted(page, fragment);
  assert.ok(found, JSON.stringify(fragment));
  assert.equal(found[0], lowered(page).lastIndexOf("function"), JSON.stringify(fragment));
  assert.ok(lowered(page).slice(found[0], found[1]).endsWith("the same thing."), JSON.stringify(fragment));
});

test("a last block that repeats inside the selection takes the words after it", () => {
  const lead = Array.from({ length: 12 }, (_, n) => `s${n}`);
  const selected = `${lead.slice(0, 10).join(" ")} x ${lead.slice(10).join(" ")}\nx`;
  const page = `${selected}\ntail words here`;
  const fragment = chooseTextFragment(context(selected, "", "", page));
  assert.ok(fragment);
  assert.equal(fragment.suffix, "tail");
  assert.deepEqual(highlighted(page, fragment), spanOf(page, selected), JSON.stringify(fragment));
});

test("a prefix never takes words from two blocks", () => {
  const body = "one two three four five six seven eight nine ten eleven";
  const page = `Chapter one\nThe end.\nFunction\n${body} tail one.\n\nChapter two\nThe end.\nFunction\n${body} tail two.`;
  const fragment = chooseTextFragment(context(`Function\n${body}`, "", " tail two.", page));
  assert.equal(fragment, null, JSON.stringify(fragment));
});

test("a suffix never takes words from two blocks", () => {
  const lead = Array.from({ length: 12 }, (_, n) => `s${n}`);
  const selected = `${lead.slice(0, 10).join(" ")} x tail ${lead.slice(10).join(" ")}\nx`;
  const page = `${selected}\ntail\nagain\nzzz`;
  const fragment = chooseTextFragment(context(selected, "", "", page));
  assert.ok(fragment);
  assert.deepEqual(highlighted(page, fragment), spanOf(page, selected), JSON.stringify(fragment));
});

test("a selection across table cells is a range of its cells", () => {
  const page = "Name\tRole\nAda Lovelace\tProgrammer\nAda Byron\tWriter";
  const selected = "Ada Lovelace\tProgrammer";
  const fragment = chooseTextFragment(context(selected, "", "", page));
  assert.ok(fragment);
  assert.deepEqual(highlighted(page, fragment), spanOf(page, selected), JSON.stringify(fragment));
});

test("a range that appears twice takes context to name the second", () => {
  const selected = Array.from({ length: 14 }, (_, n) => `w${n}`).join(" ");
  const page = `alpha beta gamma ${selected} delta omega ${selected} sigma tau`;
  const fragment = chooseTextFragment(context(selected, "delta omega ", " sigma tau", page));
  assert.ok(fragment);
  const second = page.lastIndexOf(selected);
  assert.deepEqual(highlighted(page, fragment), [second, second + selected.length], JSON.stringify(fragment));
});

test("a passage whose words run together is not taken for the selection", () => {
  const selected = "alpha beta gamma another delta epsilon zeta eta theta iota kappa lambda";
  const page = `lead ${selected.replace("delta epsilon", "deltaepsilon")} between ${selected} tail`;
  const fragment = chooseTextFragment(context(selected, "", "", page));
  assert.ok(fragment);
  const second = page.lastIndexOf(selected);
  assert.deepEqual(highlighted(page, fragment), [second, second + selected.length], JSON.stringify(fragment));
});

test("the context around the selection beats a namesake with fewer skipped characters", () => {
  const body = "one two three four five six seven eight nine ten eleven";
  const page = `intro\nHeading\n${body} tailA\n\nactual\nHeading\n[edit]\n${body} tailB`;
  const fragment = chooseTextFragment(context(`Heading\n${body}`, "actual ", " tailB", page));
  assert.ok(fragment);
  const found = highlighted(page, fragment);
  assert.ok(found, JSON.stringify(fragment));
  const text = lowered(page);
  assert.equal(found[0], text.lastIndexOf("heading"), JSON.stringify(fragment));
  assert.equal(found[1], text.lastIndexOf("eleven") + "eleven".length, JSON.stringify(fragment));
});

test("an earlier match inside another word is not a match of the last block", () => {
  const page = "Introduction\nThis paragraph explains how footnotes are added to documents with some examples.\nNotes";
  const fragment = chooseTextFragment(context(page, "", "", page));
  assert.ok(fragment);
  assert.deepEqual(highlighted(page, fragment), spanOf(page, page), JSON.stringify(fragment));
});

test("an earlier match inside another word is not a match of the first block", () => {
  const page = "A footnotes list.\nNotes\nand the paragraph under it runs on for more than ten words in all, so it is a range.";
  const selected = page.slice(page.indexOf("Notes"));
  const fragment = chooseTextFragment(context(selected, "", "", page));
  assert.ok(fragment);
  assert.equal(fragment.prefix, undefined, JSON.stringify(fragment));
  assert.deepEqual(highlighted(page, fragment), spanOf(page, selected), JSON.stringify(fragment));
});

test("a suffix may follow the end with no space between them", () => {
  const page = "heading\nx\nx.";
  const fragment = chooseTextFragment(context("heading\nx\nx", "", ".", page));
  assert.deepEqual(fragment, { start: "heading", end: "x", suffix: "." });
  assert.deepEqual(highlighted(page, fragment), spanOf(page, "heading\nx\nx"));
});

test("a prefix may touch the start with no space between them", () => {
  const selected = "one two three four five six seven eight nine ten eleven twelve";
  const page = `x ${selected} y (${selected}) z`;
  const fragment = chooseTextFragment(context(selected, `x ${selected} y (`, ") z", page));
  assert.ok(fragment);
  assert.equal(fragment.prefix, "(", JSON.stringify(fragment));
  const second = page.lastIndexOf(selected);
  assert.deepEqual(highlighted(page, fragment), [second, second + selected.length], JSON.stringify(fragment));
});

test("a prefix and a longer start together name the passage when neither does alone", () => {
  const words = Array.from({ length: 24 }, (_, n) => `w${n}`);
  const selected = words.join(" ");
  const known = "k1 k2 k3 k4 k5";
  const page = [
    `${known} ${words.slice(0, 3).join(" ")} qq r1 r2 r3 r4 r5 r6 r7 r8 r9 t1`,
    `yy ${words.slice(0, 20).join(" ")} cc t2`,
    `${known} ${selected} tail`,
  ].join(" ");
  const fragment = chooseTextFragment(context(selected, `${known} `, " tail", page));
  assert.ok(fragment);
  assert.ok(fragment.prefix, JSON.stringify(fragment));
  const last = lowered(page).lastIndexOf(selected);
  assert.deepEqual(highlighted(page, fragment), [last, last + selected.length], JSON.stringify(fragment));
});

test("a page too repetitive to search within the limit gets no link", () => {
  const run = "a ".repeat(750);
  const selected = `a x1 x2 ${run}${run}b`;
  const page = `${"a ".repeat(80_000)}a x1 x2 ${run}x ${run}b`;
  assert.equal(chooseTextFragment(context(selected, "", "", page)), null);
});

test("skipped characters are counted as characters whatever their width", () => {
  const page = `a b c ${"😀".repeat(9)} d e f g h i j k`;
  assert.deepEqual(chooseTextFragment(context("a b c\nd e f g h i j k", "", "", page)), { start: "a b c", end: "i j k" });
});

test("a selection the page text does not hold gets no fragment", () => {
  const selected = Array.from({ length: 14 }, (_, n) => `w${n}`).join(" ");
  assert.equal(chooseTextFragment(context(selected, "", "", "something else entirely")), null);
});

test("a short selection the page text does not hold gets no fragment", () => {
  for (const page of ["something else entirely", ""])
    assert.equal(chooseTextFragment(context("quick brown", "The ", " fox", page)), null, JSON.stringify(page));
  assert.equal(chooseTextFragment(context("quick brown", "The ", " fox", "The quick red fox")), null);
});

test("a short selection the page text holds is still linked", () => {
  assert.deepEqual(chooseTextFragment(context("Quick  Brown", "The ", " fox", "the QUICK brown\nfox")), {
    start: "Quick Brown",
  });
});

test("a long selection becomes a range of its first and last three words", () => {
  const selected = Array.from({ length: 20 }, (_, n) => `w${n}`).join(" ");
  assert.deepEqual(chooseTextFragment(context(selected, "", "", selected)), {
    start: "w0 w1 w2",
    end: "w17 w18 w19",
  });
});

test("a range link highlights exactly the selection or nothing, across repeating pages", () => {
  let seed = 987654321;
  const random = (limit: number) => {
    seed = (Math.imul(seed, 1103515245) + 12345) >>> 0;
    return (seed >>> 8) % limit;
  };
  const vocabulary = ["a", "b", "c", "aa", "ab", "ac", "ba", "bb", "bc", "ca", "cb", "cc"];
  for (let run = 0; run < 3000; run++) {
    const count = 14 + random(36);
    const words = Array.from({ length: count }, () => ({ word: vocabulary[random(12)]!, breaks: random(5) === 0 }));
    const first = random(count - 11);
    const last = first + 11 + random(count - first - 10);
    const join = (from: number, to: number) =>
      words
        .slice(from, to)
        .map(({ word, breaks }, i) => word + (from + i + 1 < to ? (breaks ? "\n" : " ") : ""))
        .join("");
    let before = "";
    for (let i = first - 1; i >= 0 && !words[i]!.breaks; i--) before = `${words[i]!.word} ${before}`;
    let after = "";
    for (let i = last; i < count; i++) {
      after += ` ${words[i]!.word}`;
      if (words[i]!.breaks) break;
    }
    const page = join(0, count);
    const selected = join(first, last);
    const fragment = chooseTextFragment(context(selected, before, after, page));
    if (!fragment) continue;
    const found = highlighted(page, fragment);
    assert.ok(found, JSON.stringify({ fragment, selected, page }));
    assert.equal(lowered(page).slice(found[0], found[1]), lowered(selected), JSON.stringify({ fragment, selected, page }));
  }
});
