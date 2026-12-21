
type TextFragment = { prefix?: string; start: string; end?: string; suffix?: string };

export type SelectionContext = {
  selected: string;
  before: string;
  after: string;
  pageText: string;
};

const MAX_EXACT_WORDS = 10;
const RANGE_WORDS = 3;
const MAX_CONTEXT_WORDS = 5;
const MAX_RANGE_TERM_WORDS = 20;
const LOCATE_SLACK = 16;
const LOCATE_STEPS = 20_000_000;

const normalize = (s: string) => s.replace(/\s+/g, " ").trim();
const wordsOf = (s: string) => normalize(s).split(" ").filter(Boolean);
const splitBlocks = (text: string) => text.split(/[\n\t]/).map(normalize).filter(Boolean);

function hasMultipleMatches(haystack: string, needle: string): boolean {
  if (!needle) return false;
  const firstMatch = haystack.indexOf(needle);
  return firstMatch !== -1 && haystack.includes(needle, firstMatch + 1);
}

const WORD_END = /[\p{L}\p{N}_]+$/u;
const WORD_START = /^[\p{L}\p{N}_]+/u;
const WORD_CHAR = /[\p{L}\p{N}_]/u;

function toWordBoundaries({ selected, before, after, pageText }: SelectionContext): SelectionContext {
  const head = WORD_START.test(selected) ? (WORD_END.exec(before)?.[0] ?? "") : "";
  const tail = WORD_END.test(selected) ? (WORD_START.exec(after)?.[0] ?? "") : "";
  return {
    selected: head + selected + tail,
    before: before.slice(0, before.length - head.length),
    after: after.slice(tail.length),
    pageText,
  };
}

export function chooseTextFragment(context: SelectionContext): TextFragment | null {
  const { selected, before, after, pageText } = toWordBoundaries(context);
  const blocks = splitBlocks(selected);
  if (!blocks.length) return null;
  const layout = splitBlocks(pageText).join("\n").toLowerCase();
  const page = layout.replaceAll("\n", " ");
  const isRepeated = (text: string) => hasMultipleMatches(page, text.toLowerCase());
  const all = blocks.flatMap(wordsOf);
  const beforeWords = wordsOf(before);
  const afterWords = wordsOf(after);

  if (blocks.length === 1 && all.length <= MAX_EXACT_WORDS) {
    const start = all.join(" ");
    if (!page.includes(start.toLowerCase())) return null;
    if (!isRepeated(start)) return { start };
    for (let n = 1; ; n++) {
      const prefix = beforeWords.slice(-n).join(" ");
      const suffix = afterWords.slice(0, n).join(" ");
      const exhausted = n >= MAX_CONTEXT_WORDS || n >= Math.max(beforeWords.length, afterWords.length);
      if (exhausted || !isRepeated([prefix, start, suffix].filter(Boolean).join(" ")))
        return { ...(prefix && { prefix }), start, ...(suffix && { suffix }) };
    }
  }
  const target = locate(page, blocks, beforeWords, afterWords);
  return target && rangeFragment(layout, wordsOf(blocks[0]!), wordsOf(blocks[blocks.length - 1]!), blocks.length === 1, target);
}

const isWord = (char: string) => char !== "" && WORD_CHAR.test(char);
const charBefore = (text: string, at: number) => [...text.slice(Math.max(0, at - 2), at)].pop() ?? "";
const charAfter = (text: string, at: number) => (at < text.length ? String.fromCodePoint(text.codePointAt(at)!) : "");

function embed(
  page: string,
  from: number,
  chars: number[],
  slack: number,
  budget: { steps: number },
): [end: number, skipped: number] | null {
  let matched = 0;
  let skipped = 0;
  for (let i = from; i < page.length; ) {
    if (budget.steps === 0) return null;
    budget.steps--;
    const code = page.codePointAt(i)!;
    i += code > 0xffff ? 2 : 1;
    if (code === 32) continue;
    if (code === chars[matched]) {
      if (++matched === chars.length) return [i, skipped];
    } else if (++skipped > slack) return null;
  }
  return null;
}

type Placement = { misfit: boolean; fuzzy: boolean; skipped: number; at: number; end: number };

function beats(a: Placement, b: Placement): boolean {
  if (a.misfit !== b.misfit) return !a.misfit;
  if (a.fuzzy !== b.fuzzy) return !a.fuzzy;
  return a.skipped < b.skipped;
}

function locate(page: string, blocks: string[], beforeWords: string[], afterWords: string[]): [number, number] | null {
  const text = blocks.join(" ").toLowerCase();
  const chars = Array.from(text.replace(/\s+/g, ""), (char) => char.codePointAt(0)!);
  const anchor = wordsOf(blocks[0]!)[0]?.toLowerCase();
  if (!anchor || !chars.length) return null;
  const slack = LOCATE_SLACK + Math.floor(chars.length / 8);
  const startsInWord = isWord([...anchor][0]!);
  const endsInWord = isWord(String.fromCodePoint(chars[chars.length - 1]!));
  const heardBefore = beforeWords.slice(-RANGE_WORDS).join(" ").toLowerCase();
  const heardAfter = afterWords.slice(0, RANGE_WORDS).join(" ").toLowerCase();
  const fits = (at: number, end: number) => {
    const head = page[at - 1] === " " ? at - 1 : at;
    const tail = page[end] === " " ? end + 1 : end;
    return head >= heardBefore.length && page.startsWith(heardBefore, head - heardBefore.length) && page.startsWith(heardAfter, tail);
  };
  const budget = { steps: LOCATE_STEPS };
  let best: Placement | undefined;
  for (let at = page.indexOf(anchor); at !== -1; at = page.indexOf(anchor, at + 1)) {
    if (startsInWord && isWord(charBefore(page, at))) continue;
    let end: number;
    let skipped = 0;
    const exact = page.startsWith(text, at);
    if (exact) end = at + text.length;
    else {
      const embedded = embed(page, at, chars, slack, budget);
      if (budget.steps === 0) return null;
      if (!embedded) continue;
      [end, skipped] = embedded;
    }
    if (endsInWord && isWord(charAfter(page, end))) continue;
    const placed: Placement = { misfit: !fits(at, end), fuzzy: !exact, skipped, at, end };
    if (!best || beats(placed, best)) best = placed;
    if (!best.misfit && !best.fuzzy && !best.skipped) break;
  }
  return best ? [best.at, best.end] : null;
}

const GAPS = ["", " ", "\n"];
const UNSPACED_SCRIPTS: [number, number][] = [
  [0x0e00, 0x0fff],
  [0x1000, 0x109f],
  [0x1780, 0x17ff],
  [0x3040, 0x30ff],
  [0x31f0, 0x31ff],
  [0x3400, 0x4dbf],
  [0x4e00, 0x9fff],
  [0xf900, 0xfaff],
  [0xff66, 0xff9f],
  [0x20000, 0x3ffff],
];
const ALPHABETIC = /\p{Alphabetic}/u;

function isSpacedLetter(char: string): boolean {
  if (char === "") return false;
  const code = char.codePointAt(0)!;
  if (code < 0x80) return /[0-9A-Za-z_]/.test(char);
  return ALPHABETIC.test(char) && !UNSPACED_SCRIPTS.some(([low, high]) => code >= low && code <= high);
}

const runsTogether = (left: string, right: string) => isSpacedLetter(left) && isSpacedLetter(right);
const firstChar = (text: string) => charAfter(text, 0);
const lastChar = (text: string) => charBefore(text, text.length);

function isCounted(layout: string, at: number, term: string): boolean {
  return !runsTogether(charBefore(layout, at), firstChar(term)) && !runsTogether(lastChar(term), charAfter(layout, at + term.length));
}

function* countedMatches(layout: string, term: string, from = 0): Generator<number> {
  for (let at = layout.indexOf(term, from); at !== -1; at = layout.indexOf(term, at + 1)) {
    if (isCounted(layout, at, term)) yield at;
  }
}

function firstCounted(layout: string, term: string, from = 0): number {
  for (const at of countedMatches(layout, term, from)) return at;
  return -1;
}

function lastCountedBefore(layout: string, term: string, limit: number): number {
  let last = -1;
  for (const at of countedMatches(layout, term)) {
    if (at >= limit) break;
    last = at;
  }
  return last;
}

function firstAdjacent(layout: string, from: number, left: string, right: string): number {
  const found = GAPS.map((gap) => firstCounted(layout, `${left}${gap}${right}`, from)).filter((at) => at !== -1);
  return found.length ? Math.min(...found) : -1;
}

function startMatch(layout: string, at: number, contextWords: number, start: string): { prefix: string | undefined; end: number } | null {
  const lower = start.toLowerCase();
  if (!layout.startsWith(lower, at)) return null;
  const end = at + lower.length;
  if (!contextWords) return firstCounted(layout, lower) === at ? { prefix: undefined, end } : null;
  const head = layout.slice(0, at).trimEnd();
  const words = head.slice(head.lastIndexOf("\n") + 1).split(" ").filter(Boolean);
  if (words.length < contextWords) return null;
  const prefix = words.slice(-contextWords).join(" ");
  if (head.length === at && runsTogether(lastChar(prefix), firstChar(lower))) return null;
  return firstAdjacent(layout, 0, prefix, lower) === head.length - prefix.length ? { prefix, end } : null;
}

type EndChoice = { suffix: string | undefined; begin: number; earlier: number };

function endChoice(layout: string, finish: number, end: string, suffixWords: number): EndChoice | null {
  const lower = end.toLowerCase();
  const begin = finish - lower.length;
  if (begin < 0 || !layout.startsWith(lower, begin)) return null;
  if (!suffixWords) {
    return isCounted(layout, begin, lower) ? { suffix: undefined, begin, earlier: lastCountedBefore(layout, lower, begin) } : null;
  }
  const rest = layout.slice(finish);
  const trimmed = rest.trimStart();
  const taken = trimmed.split("\n", 1)[0]!.split(" ").filter(Boolean).slice(0, suffixWords);
  if (taken.length < suffixWords) return null;
  const suffix = taken.join(" ");
  const gap = rest.slice(0, rest.length - trimmed.length);
  if (!gap && runsTogether(lastChar(lower), firstChar(suffix))) return null;
  if (!isCounted(layout, begin, `${lower}${gap}${suffix}`)) return null;
  const earlier = Math.max(...GAPS.map((between) => lastCountedBefore(layout, `${lower}${between}${suffix}`, begin)));
  return { suffix, begin, earlier };
}

function rangeFragment(
  layout: string,
  first: string[],
  last: string[],
  oneBlock: boolean,
  [at, finish]: [number, number],
): TextFragment | null {
  const shortest = Math.min(RANGE_WORDS, first.length);
  const longest = Math.min(first.length, MAX_RANGE_TERM_WORDS);
  const choices = new Map<string, EndChoice | null>();
  for (let contextWords = 0; contextWords <= MAX_CONTEXT_WORDS; contextWords++) {
    for (let n = shortest; n <= longest; n++) {
      const start = first.slice(0, n).join(" ");
      const matched = startMatch(layout, at, contextWords, start);
      if (!matched) continue;
      const room = oneBlock ? first.length - n : last.length;
      const shortestEnd = Math.max(1, Math.min(RANGE_WORDS, room));
      const ends: [number, number][] = [];
      for (let m = shortestEnd; m <= Math.min(room, MAX_RANGE_TERM_WORDS); m++) ends.push([m, 0]);
      for (let suffixWords = 1; suffixWords <= MAX_CONTEXT_WORDS; suffixWords++) ends.push([shortestEnd, suffixWords]);
      for (const [m, suffixWords] of ends) {
        if (m > room) continue;
        const end = last.slice(-m).join(" ");
        const key = `${m}:${suffixWords}`;
        if (!choices.has(key)) choices.set(key, endChoice(layout, finish, end, suffixWords));
        const choice = choices.get(key);
        if (choice && choice.begin >= matched.end && choice.earlier < matched.end)
          return { ...(matched.prefix && { prefix: matched.prefix }), start, end, ...(choice.suffix && { suffix: choice.suffix }) };
      }
    }
  }
  return null;
}

const encodeTerm = (s: string) => encodeURIComponent(s).replace(/-/g, "%2D");

function textDirective({ prefix, start, end, suffix }: TextFragment): string {
  const parts = [prefix && `${encodeTerm(prefix)}-`, encodeTerm(start), end && encodeTerm(end), suffix && `-${encodeTerm(suffix)}`];
  return `text=${parts.filter(Boolean).join(",")}`;
}

export function withTextFragment(url: string, fragment: TextFragment): string {
  const hash = url.indexOf("#");
  const base = hash === -1 ? url : url.slice(0, hash);
  let ref = hash === -1 ? "" : url.slice(hash + 1);
  const directive = ref.indexOf(":~:");
  if (directive !== -1) ref = ref.slice(0, directive);
  return `${base}#${ref}:~:${textDirective(fragment)}`;
}
