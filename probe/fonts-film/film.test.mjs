import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { test } from "node:test";

import { buttonIn, clockText, cut, inMemory, joinArgs, problems, startServer, titleIn, unlike, windowIn } from "./film.mjs";

const blank = (width, height, colour) => ({ width, height, pixels: Buffer.from(Array.from({ length: width * height }, () => colour).flat()) });
const paint = (image, x0, y0, w, h, colour) => {
  for (let y = y0; y < y0 + h; y += 1) for (let x = x0; x < x0 + w; x += 1) image.pixels.set(colour, (y * image.width + x) * 3);
  return image;
};
const memory = { files: 2446, all: 9e6, titleFonts: 2, title: 0 };
const good = (took) => ({ trusted: true, path: "/title", memory, took, film: { atStart: false, atEnd: true, stays: true }, endTitle: {}, titleUnlike: 0 });

test("a good film passes and every single fault rejects it", () => {
  assert.deepEqual(problems({ before: good(10.3), after: good(0.4) }), []);
  const faults = [
    { trusted: false }, { path: "/start" }, { memory: { ...memory, title: 2 << 20 } }, { memory: { ...memory, titleFonts: 1 } }, { memory: undefined }, { film: null }, { endTitle: null }, { took: null }, { took: -1 },
    { film: { atStart: true, atEnd: true, stays: true } }, { film: { atStart: false, atEnd: false, stays: false } },
  ];
  for (const fault of faults) for (const side of ["before", "after"]) {
    const pair = { before: good(10.3), after: good(0.4) };
    Object.assign(pair[side], fault);
    assert.notDeepEqual(problems(pair), [], `${side} ${JSON.stringify(fault)}`);
  }
  assert.match(problems({ before: { ...good(10.3), titleUnlike: 0.2 }, after: good(0.4) }).join(), /look the same/);
  assert.match(problems({ before: good(3), after: good(0.4) }).join(), /no long wait/);
  assert.match(problems({ before: good(10), after: good(4) }).join(), /clearly faster/);
  assert.deepEqual(problems({ before: good(10), after: good(10) }, { rehearsal: true }), []);
});

test("a title counts only with its emoji and its letters", () => {
  const sidebar = () => blank(188, 540, [231, 214, 218]);
  const letters = (image) => paint(image, 42, 110, 60, 3, [30, 30, 30]);
  const emoji = (image) => paint(image, 126, 108, 14, 14, [250, 200, 50]);
  assert.equal(titleIn(sidebar()), null);
  assert.equal(titleIn(letters(sidebar())), null);
  assert.equal(titleIn(emoji(sidebar())), null);
  assert.ok(titleIn(emoji(letters(sidebar()))));
  const fringes = (image) => Array.from({ length: 12 }, (_, at) => paint(image, 44 + at * 9, 90, 1, 12, [230, 160, 90])).at(-1);
  assert.ok(titleIn(emoji(letters(fringes(sidebar())))), "coloured edges of letters aren't emoji");
  assert.equal(titleIn(letters(fringes(sidebar()))), null);
});

test("the window and the button are found on a black screen", () => {
  const screen = paint(blank(1280, 1024, [0, 0, 0]), 0, 102, 1280, 820, [240, 230, 232]);
  assert.deepEqual(windowIn(screen), { x: 0, y: 102 });
  assert.equal(buttonIn(screen), null);
  assert.deepEqual(buttonIn(paint(screen, 230, 300, 320, 72, [29, 78, 216])), { x: 390, y: 336 });
  assert.equal(windowIn(blank(1280, 1024, [0, 0, 0])), null);
  const part = cut(screen, { x: 230, y: 300, width: 10, height: 10 });
  assert.equal(unlike(part, blank(10, 10, [29, 78, 216])), 0);
  assert.equal(unlike(part, blank(10, 10, [255, 255, 255])), 1);
});

test("fincore's list is summed, and the title's fonts apart", () => {
  const got = inMemory("4096 /usr/share/fonts/a/One.ttf\n0 /usr/share/fonts/b/NotoSansCJK-Regular.ttc\n8192 /usr/share/fonts/c/NotoColorEmoji.ttf\n");
  assert.deepEqual(got, { files: 3, all: 12288, titleFonts: 2, title: 8192 });
});

test("the clock's expression starts at the click and stops at the title", () => {
  const evaluate = (t) => clockText(10.3).replace(/%\{eif:(.*?):d\}/g, (_, words) => String(Function("t", "clip", "mod", "trunc", `return ${words}`)(t, (x, low, high) => Math.min(Math.max(x, low), high), (a, b) => a % b, Math.trunc)));
  assert.deepEqual([0, 2, 2.1, 3, 5.95, 12.3, 15].map(evaluate), ["0.0 s", "0.0 s", "0.1 s", "1.0 s", "3.9 s", "10.3 s", "10.3 s"]);
});

test("both halves get their label and their clock", () => {
  const graph = joinArgs({ sides: [{ file: "a", from: 1 }, { file: "b", from: 2 }], view: { x: 0, y: 102 }, length: 14, texts: { banner: "B", second: "S", labels: ["L0", "L1"], clocks: ["C0", "C1"] }, out: "o" }).join(" ");
  for (const word of ["textfile=B", "textfile=S", "textfile=L0", "textfile=L1", "textfile=C0", "textfile=C1", "-ss 1.000", "-ss 2.000", "crop=720:540:0:102"]) assert.ok(graph.includes(word), word);
});

test("the pages say when they loaded and where the link goes", async () => {
  const server = await startServer();
  try {
    const start = await (await fetch(server.url)).text();
    assert.match(start, /id="go" href="\/title"/);
    const next = await (await fetch(server.url.replace("/start", "/title"))).text();
    assert.match(next, /<title>中文标题 測試 😀🎉 한국어<\/title>/);
    for (const [, script] of [start, next].map((text) => /<script>(.*)<\/script>/s.exec(text))) assert.equal(spawnSync(process.execPath, ["--check", "-"], { input: script }).status, 0);
    await fetch(server.url.replace("/start", "/report"), { method: "POST", body: '{"type":"click"}' });
    assert.deepEqual(server.reports, [{ type: "click" }]);
  } finally {
    server.close();
  }
});
