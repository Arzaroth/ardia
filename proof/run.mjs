import { spawn, spawnSync } from "node:child_process";
import { createServer } from "node:http";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, renameSync, writeFileSync } from "node:fs";
import net from "node:net";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";

const launcher = process.env.ARDIA_PROOF_APP;
const out = process.env.ARDIA_PROOF_OUT;
const side = process.env.ARDIA_PROOF_SIDE;
const windows = process.platform === "win32";
mkdirSync(out, { recursive: true });
const root = mkdtempSync(join(tmpdir(), "ardia-proof-"));
const data = join(root, "config", "ardia-proof");
mkdirSync(data, { recursive: true });
const lines = [];
const results = { side };
const wait = (ms) => new Promise((done) => setTimeout(done, ms));

function say(text) {
  const line = `${new Date().toISOString().slice(11, 23)}  ${text}`;
  lines.push(line);
  console.log(line);
  writeFileSync(join(out, "report.txt"), lines.join("\n") + "\n");
}
function note(name, value) {
  results[name] = value;
  say(`RESULT  ${name}: ${JSON.stringify(value)}`);
  writeFileSync(join(out, "results.json"), JSON.stringify(results, null, 1));
}
async function until(test, seconds, what, every = 100) {
  const end = Date.now() + seconds * 1000;
  while (Date.now() < end) {
    const value = await test();
    if (value) return value;
    await wait(every);
  }
  throw new Error(`${what} didn't happen in ${seconds} s`);
}

const server = createServer((request, response) => {
  const name = request.url.slice(1).split("?")[0] || "none";
  const title = { mail: "Mail", news: "News" }[name] ?? name;
  const page = `<!doctype html><title>${title}</title><link rel="icon" href="data:,"><body style="font:44px sans-serif;padding:50px">${title} page`;
  response.setHeader("content-type", "text/html; charset=utf-8");
  setTimeout(() => response.end(page), name === "slow" ? 2500 : 0);
});
await new Promise((done) => server.listen(0, "127.0.0.1", done));
const site = `http://127.0.0.1:${server.address().port}`;

const now = Date.now();
const tab = (id, window, page, title, more = {}) => ({ id, windowId: window, profileId: "default", url: `${site}/${page}`, title, pin: null, pinnedUrl: null, page: { kind: "idle" }, openerId: null, createdAt: now - 60_000, lastActiveAt: now - 60_000, zoom: 1, muted: false, ...more });
const pinned = (id, window) => tab(id, window, "mail", "Mail", { pin: { as: "row" }, pinnedUrl: `${site}/mail`, pinKey: "pin-mail", page: { kind: "asleep" } });
const windowOf = (id, left, tabIds, active) => ({ id, kind: "main", profileId: "default", incognito: false, sidebarOpen: true, frame: [left, 0, 690, 420], createdAt: 1, tabIds, activeTabIds: { default: active } });
writeFileSync(join(data, "session.json"), JSON.stringify({
  version: 12,
  profiles: { default: { id: "default", name: "Personal", color: "#E8833A", icon: null, createdAt: 1 } },
  profileOrder: ["default"],
  windows: [windowOf("w-left", 0, ["pin-left", "loose"], "loose"), windowOf("w-right", 700, ["pin-right", "news"], "news")],
  windowOrder: ["w-left", "w-right"], focusedWindowId: "w-right",
  tabs: [
    pinned("pin-left", "w-left"),
    tab("loose", "w-left", "mail", "Mail", { pinKey: "pin-mail", customTitle: "Mail, regular tab", lastActiveAt: now }),
    pinned("pin-right", "w-right"),
    tab("news", "w-right", "news", "News", { lastActiveAt: now }),
  ],
  groups: [], splits: [], closedTabs: [], closedWindows: [], closedGroups: [], cleanedTabs: [],
  settings: { defaultProfileId: "default", onboardingCompleted: true, cliControl: true, restoreSession: true, shareTabsAcrossWindows: true, warnBeforeQuitting: false, warnBeforeClosingWindow: false, warnBeforeClosingLastTab: false },
}));

let app = null;
let socket = null;
let asked = 0;
const waiting = new Map();

function controlPath() {
  if (!windows) return existsSync(join(data, "ArdiaControl.sock")) ? join(data, "ArdiaControl.sock") : null;
  const file = join(data, "ardia.pipes");
  if (!existsSync(file)) return null;
  const slot = readFileSync(file, "utf8").split(/\r?\n/).map((line) => line.trim()).find((line) => line.length === 32);
  if (!slot) return null;
  const pipe = readdirSync("\\\\.\\pipe\\").find((name) => name.startsWith("ardia-control-") && name.endsWith(`-${slot}`));
  return pipe ? `\\\\.\\pipe\\${pipe}` : null;
}
async function connect() {
  const path = await until(() => {
    if (app.exitCode !== null) throw new Error(`Ardia exited with ${app.exitCode} before it could be controlled`);
    return controlPath();
  }, 120, "the control socket");
  socket = await until(() => new Promise((done) => {
    const made = net.createConnection(path);
    made.once("connect", () => done(made));
    made.once("error", () => done(null));
  }), 30, "a control connection");
  let text = "";
  socket.on("error", () => {});
  socket.on("close", () => { for (const [, one] of waiting) one({ error: { message: "the connection closed" } }); waiting.clear(); });
  socket.on("data", (chunk) => {
    text += chunk;
    for (let at = text.indexOf("\n"); at >= 0; at = text.indexOf("\n")) {
      const line = text.slice(0, at).trim();
      text = text.slice(at + 1);
      if (!line) continue;
      const reply = JSON.parse(line);
      waiting.get(reply.id)?.(reply);
      waiting.delete(reply.id);
    }
  });
}
const send = (method, params = {}) => new Promise((done) => {
  const id = ++asked;
  waiting.set(id, done);
  socket.write(`${JSON.stringify({ id, method, params })}\n`);
});
async function ask(method, params, seconds = 30) {
  const reply = await Promise.race([send(method, params), wait(seconds * 1000).then(() => ({ error: { message: `no reply in ${seconds} s` } }))]);
  if (reply.error) throw new Error(`${method}: ${reply.error.message}`);
  return reply.result;
}

async function start(what) {
  say(`--- ${what}`);
  const env = { ...process.env, ARDIA_DATA_DIR: data, ARDIA_TEST_INPUT: "1", RUST_LOG: "info" };
  if (!windows) Object.assign(env, { XDG_CONFIG_HOME: join(root, "config"), XDG_CACHE_HOME: join(root, "cache"), XDG_SESSION_TYPE: "x11" });
  delete env.ARDIA_BACKGROUND;
  app = spawn(launcher, ["--no-onboarding", ...(windows ? [] : ["--ozone-platform=x11"])], { env, cwd: dirname(launcher), detached: !windows, stdio: ["ignore", "pipe", "pipe"] });
  const log = [];
  for (const stream of [app.stdout, app.stderr]) stream.on("data", (chunk) => { log.push(chunk); writeFileSync(join(out, "app.log"), Buffer.concat(log).subarray(-400_000)); });
  await connect();
  await ask("hello", { protocol: 4 });
  await until(async () => { const status = await ask("status"); return status.started && status.windows >= 1; }, 60, "a window");
  await wait(2500);
}
function family() {
  const table = windows
    ? spawnSync("powershell", ["-NoProfile", "-Command", "Get-Process -Name Ardia -ErrorAction SilentlyContinue | ForEach-Object { $_.Id }"], { encoding: "utf8" }).stdout
    : spawnSync("pgrep", ["-f", dirname(dirname(launcher))], { encoding: "utf8" }).stdout;
  return table.split(/\s+/).filter(Boolean).map(Number);
}
function kill() {
  if (windows) spawnSync("taskkill", ["/F", "/T", "/PID", String(app.pid)]);
  else {
    try { process.kill(-app.pid, "SIGKILL"); } catch {}
    for (const pid of family()) { try { process.kill(pid, "SIGKILL"); } catch {} }
  }
}
function shot(name) {
  const file = join(out, `${name}.png`);
  const grab = windows ? ["-f", "gdigrab", "-i", "desktop"] : ["-f", "x11grab", "-video_size", "1400x430", "-i", process.env.DISPLAY];
  spawnSync("ffmpeg", ["-v", "error", "-y", ...grab, "-frames:v", "1", file]);
}
let step = "";
function caption() {
  const part = join(out, "caption.part");
  writeFileSync(part, `${side === "before" ? "BEFORE: main without the fix" : "AFTER: with the fix"}\n${step}`);
  renameSync(part, join(out, "caption.txt"));
}
setInterval(() => { try { caption(); } catch {} }, 200).unref();
let recorder = null;
function film(name) {
  caption();
  const grab = windows ? ["-f", "gdigrab", "-framerate", "20", "-i", "desktop"] : ["-f", "x11grab", "-framerate", "20", "-video_size", "1400x430", "-i", process.env.DISPLAY];
  recorder = spawn("ffmpeg", ["-hide_banner", "-loglevel", "warning", "-y", ...grab, "-vf", "crop=trunc(iw/2)*2:trunc(ih/2)*2,pad=iw:ih+90:0:0:black,drawtext=fontfile=font.ttf:textfile=caption.txt:reload=1:expansion=none:fontcolor=white:fontsize=20:line_spacing=6:x=12:y=h-78", "-c:v", "libx264", "-preset", "ultrafast", "-crf", "20", "-pix_fmt", "yuv420p", `${name}.mp4`], { cwd: out, stdio: ["pipe", "inherit", "inherit"] });
}
async function cut() {
  if (!recorder) return;
  const ended = new Promise((done) => recorder.once("exit", done));
  recorder.stdin.end("q");
  await Promise.race([ended, wait(20_000)]);
  recorder = null;
}


const listed = async () => (await ask("list_tabs")).map((one) => ({ id: one.id, window: one.window, title: one.title, pinned: one.pinned, active: one.active, live: one.live }));
async function report(when) {
  const tabs = await listed();
  for (const one of tabs) say(`${when}: ${one.window} ${one.id} "${one.title}"${one.pinned ? " PINNED" : ""}${one.active ? " active" : ""}${one.live ? " loaded" : ""}`);
  note(`pins ${when}`, { left: tabs.filter((one) => one.window === "w-left" && one.pinned).length, right: tabs.filter((one) => one.window === "w-right" && one.pinned).length });
  return tabs;
}
const activeRight = async () => (await listed()).find((one) => one.window === "w-right" && one.active)?.id;

try {
  await start("two windows, one pin, one regular tab from the same pin");
  await wait(4000);
  await report("before the click");
  shot("1-before-click");
  const expected = side === "after" ? { left: 1, right: 1 } : { left: 0, right: 0 };
  const spots = process.env.ARDIA_PROOF_CLICK ? [process.env.ARDIA_PROOF_CLICK.split(",").map(Number)] : Array.from({ length: 22 }, (_, at) => [800, 50 + at * 12]);
  const was = await activeRight();
  film("film");
  step = "Two windows share their tabs. Mail is pinned in both, and the left one also shows it as a regular tab.";
  await wait(4000);
  step = "Click the pin in the right window.";
  for (const [x, y] of spots) {
    spawnSync("xdotool", ["mousemove", String(x), String(y)]);
    await wait(spots.length === 1 ? 1800 : 150);
    spawnSync("xdotool", ["click", "1"]);
    await wait(spots.length === 1 ? 2500 : 500);
    const active = await activeRight();
    say(`clicked ${x},${y}: the right window now shows ${active}`);
    if (active !== was) { note("the click that opened the pin", [x, y]); break; }
  }
  const tabs = await report("after the click");
  const kept = tabs.filter((one) => one.pinned).length;
  const found = { left: tabs.filter((one) => one.window === "w-left" && one.pinned).length, right: tabs.filter((one) => one.window === "w-right" && one.pinned).length };
  const shown = tabs.find((one) => one.window === "w-right" && one.active);
  if (found.left !== expected.left || found.right !== expected.right) throw new Error(`pins are ${JSON.stringify(found)}, not ${JSON.stringify(expected)}`);
  if (side === "after" && !(shown?.pinned && shown.live)) throw new Error("the clicked pin isn't open");
  step = kept ? "The pin is still in both windows, and its page is open." : "The pin is gone from both windows.";
  shot("2-after-click");
  await wait(6000);
  await cut();
} catch (problem) {
  say(`STOPPED: ${problem.stack}`);
  shot("stopped");
  await cut();
  process.exitCode = 1;
} finally {
  if (app) kill();
}
process.exit(process.exitCode ?? 0);
