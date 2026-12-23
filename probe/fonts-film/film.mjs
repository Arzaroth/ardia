#!/usr/bin/env node
import { execFile, spawn, spawnSync } from "node:child_process";
import { appendFileSync, existsSync, mkdirSync, mkdtempSync, renameSync, writeFileSync } from "node:fs";
import http from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const FONTS = "/usr/share/fonts";
const CAPTION_FONT = process.env.FILM_FONT ?? "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf";
const TITLE = "中文标题 測試 😀🎉 한국어";
const TITLE_FONTS = ["NotoSansCJK-Regular.ttc", "NotoColorEmoji.ttf"];
const SCREEN = { width: 1280, height: 1024 };
const VIEW = { width: 720, height: 540 };
const SIDEBAR = 188;
const FPS = 30;
const LEAD = 2;
const BUTTON = [29, 78, 216];
const pause = (ms) => new Promise((done) => setTimeout(done, ms));

const command = (name, args, { env = {}, ms = 120_000, encoding = "utf8" } = {}) => new Promise((done, failed) => execFile(name, args, { env: { ...process.env, ...env }, timeout: ms, maxBuffer: 2 ** 30, encoding }, (error, stdout, stderr) => (error ? failed(new Error(`${name} failed: ${String(stderr).trim().slice(-800) || error.message}`)) : done(stdout))));
const root = (script) => {
  const got = spawnSync("sudo", ["-n", "bash", "-c", script], { encoding: "utf8" });
  if (got.status !== 0) throw new Error(`${script.slice(0, 80)} failed: ${got.stderr}`);
  return got.stdout.trim();
};
const dropFonts = () => root(`find ${FONTS} -type f -print0 | python3 -I -c '
import os, sys
for name in sys.stdin.buffer.read().split(b"\\0"):
    if name:
        file = os.open(name, os.O_RDONLY); os.posix_fadvise(file, 0, 0, os.POSIX_FADV_DONTNEED); os.close(file)
'; sync; echo 2 > /proc/sys/vm/drop_caches; blockdev --flushbufs "$(findmnt -no SOURCE ${FONTS})"`);

export function inMemory(text) {
  const files = text.split("\n").map((line) => /^\s*(\d+)\s+(.+)$/.exec(line)).filter(Boolean).map(([, bytes, path]) => ({ bytes: Number(bytes), name: path.split("/").at(-1) }));
  const sum = (list) => list.reduce((all, { bytes }) => all + bytes, 0);
  const forTitle = files.filter(({ name }) => TITLE_FONTS.includes(name));
  return { files: files.length, all: sum(files), titleFonts: forTitle.length, title: sum(forTitle) };
}
const fontsInMemory = () => inMemory(root(`find ${FONTS} -type f -print0 | xargs -0 fincore --bytes --noheadings --raw --output RES,FILE`));

export function windowIn({ width, height, pixels }) {
  let [left, top, right, bottom] = [width, height, -1, -1];
  for (let y = 0; y < height; y += 1) for (let x = 0; x < width; x += 1) {
    const at = (y * width + x) * 3;
    if (pixels[at] + pixels[at + 1] + pixels[at + 2] < 60) continue;
    [left, right, top, bottom] = [Math.min(left, x), Math.max(right, x), Math.min(top, y), Math.max(bottom, y)];
  }
  return right - left < VIEW.width || bottom - top < VIEW.height ? null : { x: left, y: top };
}

export function buttonIn({ width, height, pixels }) {
  let [left, top, right, bottom, count] = [width, height, -1, -1, 0];
  for (let y = 0; y < height; y += 1) for (let x = 0; x < width; x += 1) {
    const at = (y * width + x) * 3;
    if (BUTTON.some((part, index) => Math.abs(pixels[at + index] - part) > 6)) continue;
    count += 1;
    [left, right, top, bottom] = [Math.min(left, x), Math.max(right, x), Math.min(top, y), Math.max(bottom, y)];
  }
  return count > 12_000 && right - left < 400 && bottom - top < 120 ? { x: Math.round((left + right) / 2), y: Math.round((top + bottom) / 2) } : null;
}

export function cut({ width, pixels }, { x, y, width: w, height: h }) {
  const part = Buffer.alloc(w * h * 3);
  for (let row = 0; row < h; row += 1) Buffer.from(pixels.buffer, pixels.byteOffset, pixels.length).copy(part, row * w * 3, ((y + row) * width + x) * 3, ((y + row) * width + x + w) * 3);
  return { width: w, height: h, pixels: part };
}

export function titleIn({ width, height, pixels }) {
  let [left, top, right, bottom, yellow] = [width, height, -1, -1, 0];
  const isYellow = (x, y) => {
    const at = (y * width + x) * 3;
    return pixels[at] >= 190 && pixels[at + 1] >= 130 && pixels[at + 2] <= 120 && pixels[at] - pixels[at + 2] >= 100;
  };
  for (let y = 0; y < height - 1; y += 1) for (let x = 0; x < width - 1; x += 1) {
    if (!(isYellow(x, y) && isYellow(x + 1, y) && isYellow(x, y + 1) && isYellow(x + 1, y + 1))) continue;
    yellow += 1;
    [left, right, top, bottom] = [Math.min(left, x), Math.max(right, x), Math.min(top, y), Math.max(bottom, y)];
  }
  if (yellow < 40 || right - left > 60 || bottom - top > 30) return null;
  let dark = 0;
  for (let y = top; y <= bottom; y += 1) for (let x = 30; x < left - 2; x += 1) {
    const at = (y * width + x) * 3;
    if (pixels[at] + pixels[at + 1] + pixels[at + 2] < 300) dark += 1;
  }
  return dark < 60 ? null : { left, right, top, bottom, yellow, dark };
}

export function unlike(one, other) {
  if (one.width !== other.width || one.height !== other.height) return 1;
  let count = 0;
  for (let at = 0; at < one.pixels.length; at += 3) if ([0, 1, 2].some((part) => Math.abs(one.pixels[at + part] - other.pixels[at + part]) > 40)) count += 1;
  return count / (one.width * one.height);
}

export async function titleTimes(file, box) {
  const raw = await command("ffmpeg", ["-v", "error", "-i", file, "-vf", `fps=${FPS},crop=${box.width}:${box.height}:${box.x}:${box.y}`, "-f", "rawvideo", "-pix_fmt", "rgb24", "-"], { encoding: "buffer" });
  const size = box.width * box.height * 3;
  const shown = [];
  for (let at = 0; at + size <= raw.length; at += size) shown.push(Boolean(titleIn({ ...box, pixels: raw.subarray(at, at + size) })));
  const first = shown.indexOf(true);
  return { frames: shown.length, atStart: shown[0] ?? false, first: first < 0 ? null : first / FPS, atEnd: shown.at(-1) ?? false, stays: first >= 0 && shown.slice(first).every(Boolean) };
}

export function problems({ before, after }, { rehearsal = false } = {}) {
  const found = [];
  for (const [side, one] of [["main", before], ["with the fix", after]]) {
    const need = (fine, what) => fine || found.push(`${side}: ${what}`);
    need(one.trusted === true, "the click wasn't a real one");
    need(one.path === "/title", `the click asked for ${one.path}`);
    need(one.memory?.files >= 2_000 && one.memory.titleFonts === TITLE_FONTS.length, `not all fonts were looked at: ${JSON.stringify(one.memory)}`);
    need(one.memory?.title < 1 << 20, `the title's fonts were still in memory before the click: ${one.memory?.title} bytes`);
    need(one.film && !one.film.atStart, "the title was there before the click");
    need(one.film?.atEnd && one.endTitle, "the title isn't shown at the end");
    need(one.took > 0, `the title didn't come after the click: ${one.took}`);
  }
  if (!(before.titleUnlike <= 0.02)) found.push(`the two titles don't look the same: ${before.titleUnlike}`);
  if (!rehearsal && !(before.took >= 5)) found.push(`main showed the title after ${before.took} s, so there is no long wait to see`);
  if (!rehearsal && !(before.took >= 5 * after.took)) found.push(`the fix isn't clearly faster: ${before.took} s against ${after.took} s`);
  return found;
}

export const clockText = (stopsAt) => {
  const passed = `clip(t-${LEAD},0,${stopsAt.toFixed(3)})+0.0005`;
  return `%{eif:trunc(${passed}):d}.%{eif:trunc(mod((${passed})*10,10)):d} s`;
};

export function joinArgs({ sides, view, length, texts, out }) {
  const width = 960;
  const height = (VIEW.height * width) / VIEW.width;
  const [banner, bar] = [96, 72];
  const write = (file, size, x, y, colour = "white") => `drawtext=fontfile=${CAPTION_FONT}:textfile=${file}:fontsize=${size}:fontcolor=${colour}:x=${x}:y=${y}`;
  const input = sides.flatMap(({ file, from }) => ["-ss", from.toFixed(3), "-t", length.toFixed(3), "-i", file]);
  const half = (index) => `[${index}:v]setpts=PTS-STARTPTS,fps=${FPS},crop=${VIEW.width}:${VIEW.height}:${view.x}:${view.y},scale=${width}:${height}:flags=lanczos,pad=${width}:${height + bar}:0:${bar}:color=0x202020,${write(texts.labels[index], 32, 28, `(${bar}-text_h)/2`)},${write(texts.clocks[index], 40, "w-200", `(${bar}-text_h)/2`, "0xffd54a")},setsar=1[s${index}]`;
  const graph = [half(0), half(1), `[s0][s1]hstack,pad=${width * 2}:${height + bar + banner}:0:${banner}:color=0x7a1f1f,${write(texts.banner, 30, "(w-text_w)/2", 14)},${write(texts.second, 24, "(w-text_w)/2", 56)}[film]`].join(";");
  return ["-hide_banner", "-v", "error", "-y", ...input, "-filter_complex", graph, "-map", "[film]", "-c:v", "libx264", "-preset", "medium", "-crf", "18", "-pix_fmt", "yuv420p", "-movflags", "+faststart", out];
}

function captions(out, labels, stops, delay) {
  const text = (name, value) => (writeFileSync(join(out, name), value), join(out, name));
  return {
    banner: text("banner.txt", `TEST ON LINUX: the font disk is slowed down on purpose, every read takes ${delay} ms longer`),
    second: text("second.txt", "Same click, same title, fonts dropped from memory before each. The clock runs from the click until the title is shown."),
    labels: labels.map((label, at) => text(`label-${at}.txt`, label)),
    clocks: stops.map((stop, at) => text(`clock-${at}.txt`, clockText(stop))),
  };
}

export function glide(from, to, steps = 28) {
  const words = [];
  for (let step = 1; step <= steps; step += 1) {
    const part = 0.5 - Math.cos((Math.PI * step) / steps) / 2;
    words.push("mousemove", String(Math.round(from.x + (to.x - from.x) * part)), String(Math.round(from.y + (to.y - from.y) * part)), "sleep", "0.02");
  }
  return words;
}

export async function startServer() {
  const reports = [];
  const style = `body{margin:0;font:20px/1.5 "DejaVu Sans",sans-serif;color:#222;background:#fff}main{padding:40px}a{display:block;width:320px;height:72px;line-height:72px;text-align:center;border-radius:12px;color:#fff;background:rgb(${BUTTON});text-decoration:none;outline:0}`;
  const page = (title, body, script) => `<!doctype html><html lang="en"><meta charset="utf-8"><title>${title}</title><link rel="icon" href="data:,"><style>${style}</style><main>${body}</main><script>const say=(type,more)=>navigator.sendBeacon("/report",JSON.stringify({type,at:Date.now(),...more}));${script}requestAnimationFrame(()=>requestAnimationFrame(()=>say("loaded",{path:location.pathname})))</script></html>`;
  const pages = {
    "/start": page("Start", `<p>The next page has a title in Chinese and Korean, with emoji.</p><a id="go" href="/title">Open the next page</a>`, `document.getElementById("go").addEventListener("click",(event)=>say("click",{trusted:event.isTrusted,path:new URL(event.currentTarget.href).pathname}));`),
    "/title": page(TITLE, "<p>This is the next page.</p>", ""),
  };
  const server = http.createServer((req, res) => {
    if (req.method === "POST") {
      let text = "";
      return void req.on("data", (chunk) => (text += chunk)).on("end", () => (reports.push(JSON.parse(text)), res.writeHead(204).end()));
    }
    if (!pages[req.url]) return void res.writeHead(404).end();
    res.writeHead(200, { "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-store" }).end(pages[req.url]);
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  return { url: `http://127.0.0.1:${server.address().port}/start`, reports, close: () => (server.close(), server.closeAllConnections()) };
}

async function start({ smoke, layout, dataDir, home, display, logFile }) {
  const base = { ...process.env, HOME: home, DISPLAY: display, ARDIA_DATA_DIR: dataDir, ARDIA_LOG: "info", ARDIA_TEST_TELEMETRY_ENDPOINT: "" };
  delete base.ARDIA_BACKGROUND;
  const { command: program, args, env } = smoke.displayLaunch({ xvfb: false }, layout.launcher, base);
  const proc = spawn(program, args, { cwd: layout.runtime, env, detached: true, stdio: ["ignore", "pipe", "pipe"] });
  let log = "";
  let ended = null;
  for (const stream of [proc.stdout, proc.stderr]) stream.setEncoding("utf8").on("data", (chunk) => (log += chunk));
  proc.on("error", (error) => (ended = { error: error.message })).on("exit", (code, signal) => (ended = { code, signal }));
  const check = () => {
    if (ended) throw new Error(`Ardia ended early ${JSON.stringify(ended)}: ${log.slice(-1500)}`);
  };
  let client = null;
  let id = 0;
  const call = (method, params = {}) => client.request(++id, method, params, 60_000);
  const stop = async () => {
    client?.close();
    const group = (signal) => {
      try {
        if (proc.pid) process.kill(signal === "SIGTERM" ? proc.pid : -proc.pid, signal);
      } catch {}
    };
    if (!ended) group("SIGTERM");
    for (let tries = 0; !ended && tries < 150; tries += 1) await pause(100);
    group("SIGKILL");
    appendFileSync(logFile, log);
  };
  try {
    for (const limit = Date.now() + 120_000; ; await pause(100)) {
      check();
      if (Date.now() > limit) throw new Error(`Ardia wasn't ready in two minutes: ${log.slice(-1500)}`);
      client ??= await smoke.tryConnectUnix(join(dataDir, smoke.SOCKET_NAME)).catch(() => null);
      if (client && (await call("hello", { protocol: smoke.CONTROL_PROTOCOL }).catch(() => null)) && smoke.statusReady(await call("status").catch(() => null))) break;
    }
  } catch (error) {
    await stop();
    throw error;
  }
  return { call, check, stop };
}

async function filmOne({ smoke, recorder, name, folder, hasIndex, out, print, atLeast }) {
  const work = mkdtempSync(join(tmpdir(), "ardia-font-film-"));
  const [dataDir, home] = [join(work, "data"), join(work, "home")];
  for (const dir of [dataDir, home]) mkdirSync(dir);
  smoke.seedSession(dataDir);
  const layout = smoke.resolveAppLayout(folder);
  const server = await startServer();
  const one = { name, file: join(out, `${name}.mkv`) };
  let [screen, app, recording] = [null, null, null];
  try {
    screen = spawn("Xvfb", ["-displayfd", "1", "-screen", "0", `${SCREEN.width}x${SCREEN.height}x24`, "-nolisten", "tcp"], { stdio: ["ignore", "pipe", "ignore"] });
    const display = `:${(await recorder.whenPrinted(screen, screen.stdout, /^\d+\n/, "Xvfb")).trim()}`;
    const look = () => smoke.captureX11Frame({ DISPLAY: display, XAUTHORITY: "" }, join(work, "frame.ppm"));
    one.look = look;
    const launch = () => start({ smoke, layout, dataDir, home, display, logFile: join(out, `${name}.log`) });
    const until = async (test, ms, what) => {
      for (const limit = Date.now() + ms; ; await pause(100)) {
        const got = await test();
        if (got) return got;
        app.check();
        if (Date.now() > limit) throw new Error(what);
      }
    };
    app = await launch();
    if (hasIndex) {
      await until(() => existsSync(join(dataDir, "Cache/font-index")), 30_000, "the font index was never saved");
      await app.stop();
      app = await launch();
    }
    await pause(hasIndex ? 10_000 : 3_000);
    await app.call("new_tab", { url: server.url });
    await until(() => server.reports.some(({ type, path }) => type === "loaded" && path === "/start"), 30_000, "the start page never loaded");
    const button = await until(() => buttonIn(look()), 10_000, "the button isn't on the screen");
    const area = windowIn(look());
    if (!area) throw new Error("the window isn't on the screen");
    one.view = area;
    const sidebar = { ...area, width: SIDEBAR, height: VIEW.height };
    const rest = { x: area.x + 600, y: area.y + 440 };
    const xdo = (args) => command("xdotool", args, { env: { DISPLAY: display } });
    await xdo(["mousemove", String(rest.x), String(rest.y)]);
    await pause(3_000);
    dropFonts();
    one.memory = fontsInMemory();
    root("echo 2 > /proc/sys/vm/drop_caches");
    recording = spawn("ffmpeg", ["-hide_banner", "-y", "-f", "x11grab", "-draw_mouse", "1", "-framerate", String(FPS), "-video_size", `${SCREEN.width}x${SCREEN.height}`, "-i", display, "-c:v", "libx264", "-preset", "ultrafast", "-crf", "12", "-pix_fmt", "yuv420p", one.file], { stdio: ["ignore", "ignore", "pipe"] });
    const started = recorder.recordingStartMs(await recorder.whenPrinted(recording, recording.stderr, /\bstart: \d+\.\d+,/, "the screen recorder"));
    recording.stderr.resume();
    await pause(1_500);
    await xdo(glide(rest, button));
    await pause(LEAD * 1_000);
    await xdo(["click", "1"]);
    const click = await until(() => server.reports.find(({ type }) => type === "click"), 90_000, "the click never arrived");
    Object.assign(one, { trusted: click.trusted, path: click.path, clickAt: (click.at - started) / 1_000 });
    await until(() => titleIn(cut(look(), sidebar)), 90_000, "the title was never shown");
    await pause(Math.max(3_000, click.at + atLeast * 1_000 - Date.now()));
    await recorder.stop(recording, "SIGINT");
    recording = null;
    const end = look();
    writeFileSync(join(out, `${name}-end.png`), smoke.encodePng(end));
    one.sidebar = cut(end, sidebar);
    one.endTitle = titleIn(one.sidebar);
    one.film = await titleTimes(one.file, sidebar);
    one.took = one.film.first === null ? null : one.film.first - one.clickAt;
    one.length = one.film.frames / FPS;
    print(`FILMED  ${name}: title ${one.took?.toFixed(2)} s after the click; ${(one.memory.all / 2 ** 20).toFixed(0)} MB of ${one.memory.files} font files in memory before it, ${one.memory.title} bytes of the title's two fonts; clip ${one.length.toFixed(1)} s, click at ${one.clickAt.toFixed(2)} s`);
    if (!one.film.stays) print(`NOTE  ${name}: the title wasn't on every frame after it first came`);
    return one;
  } catch (error) {
    if (one.look) try { writeFileSync(join(out, `${name}-failed.png`), smoke.encodePng(one.look())); } catch {}
    throw new Error(`${name}: ${error.message}`);
  } finally {
    if (recording) await recorder.stop(recording, "SIGINT").catch(() => {});
    await app?.stop();
    if (screen) await recorder.stop(screen, "SIGTERM").catch(() => {});
    server.close();
    if (work.startsWith(join(tmpdir(), "ardia-font-film-"))) spawnSync("rm", ["-rf", "--", work]);
  }
}

async function joinFilm({ sides, labels, delay, out, file }) {
  const length = LEAD + Math.min(...sides.map(({ length: all, clickAt }) => all - clickAt)) - 0.1;
  const clips = sides.map(({ file: clip, clickAt }) => ({ file: clip, from: clickAt - LEAD }));
  await command("ffmpeg", joinArgs({ sides: clips, view: sides[0].view, length, texts: captions(out, labels, sides.map(({ took }) => took), delay), out: file }), { ms: 300_000 });
  return length;
}

async function checkCaptions(out) {
  const clip = join(out, "check.mkv");
  await command("ffmpeg", ["-v", "error", "-y", "-f", "lavfi", "-i", `color=c=0x406080:s=${SCREEN.width}x${SCREEN.height}:r=${FPS}:d=8`, "-c:v", "libx264", "-preset", "ultrafast", clip]);
  const side = { file: clip, clickAt: 3, length: 8, view: { x: 0, y: 102 } };
  const film = join(out, "check.mp4");
  await joinFilm({ sides: [{ ...side, took: 1 }, { ...side, took: 2.5 }], labels: ["left", "right"], delay: 5, out, file: film });
  const clock = async (at, x) => (await command("ffmpeg", ["-v", "error", "-ss", String(at), "-i", film, "-frames:v", "1", "-vf", `crop=200:72:${x}:96`, "-f", "rawvideo", "-pix_fmt", "rgb24", "-"], { encoding: "buffer" }));
  const differ = async (x, one, other) => unlike({ width: 200, height: 72, pixels: await clock(one, x) }, { width: 200, height: 72, pixels: await clock(other, x) }) > 0.002;
  const got = [await differ(760, 0.5, 1.5), await differ(760, 2.3, 2.8), await differ(760, 3.6, 4.4), await differ(1720, 3.6, 4.4), await differ(1720, 5, 5.8)];
  if (got.join() !== "false,true,false,true,false") throw new Error(`the clocks don't run from the click until the title: ${got}`);
  console.log("CAPTIONS OK  both clocks start at the click and stop on their own");
}

async function main() {
  const [mode, outArg, repo, delay, before, after] = process.argv.slice(2);
  const out = resolve(outArg ?? "");
  mkdirSync(out, { recursive: true });
  if (mode === "captions") return checkCaptions(out);
  if (!["rehearsal", "film"].includes(mode) || !before || (mode === "film" && !after)) return void (console.error("usage: film.mjs captions OUT | rehearsal OUT REPO DELAY APP | film OUT REPO DELAY MAIN-APP FIX-APP"), process.exit(64));
  const rehearsal = mode === "rehearsal";
  const print = (line) => (console.log(line), appendFileSync(join(out, "film.txt"), `${line}\n`));
  const smoke = await import(pathToFileURL(join(resolve(repo), "scripts/linux/smoke-gpui.mjs")).href);
  const recorder = await import(pathToFileURL(join(resolve(repo), "scripts/agent/film-flow-linux.mjs")).href);
  const shared = { smoke, recorder, out, print };
  const first = await filmOne({ ...shared, name: rehearsal ? "rehearsal" : "main", folder: resolve(before), hasIndex: !rehearsal, atLeast: 0 });
  const second = rehearsal ? first : await filmOne({ ...shared, name: "with-fix", folder: resolve(after), hasIndex: true, atLeast: first.length - first.clickAt });
  const row = first.endTitle && { x: 30, y: Math.max(0, first.endTitle.top - 4), width: 140, height: first.endTitle.bottom - first.endTitle.top + 9 };
  first.titleUnlike = row ? unlike(cut(first.sidebar, row), cut(second.sidebar, row)) : 1;
  const found = problems({ before: first, after: second }, { rehearsal });
  if (first.view.x !== second.view.x || first.view.y !== second.view.y) found.push("the windows aren't in the same place");
  const rejected = join(out, `${mode}-REJECTED.mp4`);
  if (first.took > 0 && second.took > 0) {
    const length = await joinFilm({ sides: [first, second], labels: rehearsal ? ["Rehearsal", "Rehearsal"] : ["main, without the fix", "with the fix"], delay, out, file: rejected });
    print(`JOINED  ${length.toFixed(1)} s; the titles differ in ${(first.titleUnlike * 100).toFixed(2)}% of their pixels`);
  } else found.push("there is nothing to join");
  for (const one of found) print(`PROBLEM  ${one}`);
  if (found.length) return void (print(`NO ${mode.toUpperCase()}  see the problems above`), process.exit(3));
  renameSync(rejected, join(out, `${mode}.mp4`));
  print(`${mode.toUpperCase()} OK  main ${first.took.toFixed(2)} s, with the fix ${second.took.toFixed(2)} s`);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) await main();
