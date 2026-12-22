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
  const page = `<!doctype html><title>Made-up ${name}</title><body style="font:40px sans-serif;padding:60px">Made-up page ${name} <b id=n></b><script>let n=0;(function f(){document.getElementById("n").textContent=n++;requestAnimationFrame(f)})()</script>`;
  response.setHeader("content-type", "text/html; charset=utf-8");
  setTimeout(() => response.end(page), name === "slow" ? 2500 : 0);
});
await new Promise((done) => server.listen(0, "127.0.0.1", done));
const site = `http://127.0.0.1:${server.address().port}`;

writeFileSync(join(data, "session.json"), JSON.stringify({
  version: 2,
  profiles: { default: { id: "default", name: "Personal", color: "#E8833A", icon: null, createdAt: 1 } },
  profileOrder: ["default"],
  windows: [{ id: "proof-w1", profileId: "default", incognito: false, sidebarOpen: true, frame: [8, 8, 1000, 680], createdAt: 1, tabIds: [], activeTabIds: {} }],
  windowOrder: ["proof-w1"], focusedWindowId: "proof-w1",
  tabs: [], groups: [], splits: [], closedTabs: [], closedWindows: [], closedGroups: [], cleanedTabs: [],
  settings: { defaultProfileId: "default", onboardingCompleted: true, cliControl: true, restoreSession: true, warnBeforeQuitting: false, warnBeforeClosingWindow: false, warnBeforeClosingLastTab: false },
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
  const grab = windows ? ["-f", "gdigrab", "-i", "desktop"] : ["-f", "x11grab", "-video_size", "1280x900", "-i", process.env.DISPLAY];
  spawnSync("ffmpeg", ["-v", "error", "-y", ...grab, "-frames:v", "1", file]);
}
function caption() {
  const part = join(out, "caption.part");
  writeFileSync(part, [`${side} engine`, ...lines.slice(-4)].join("\n").replaceAll("%", " ").replaceAll("\\", "/"));
  renameSync(part, join(out, "caption.txt"));
}
setInterval(() => { try { caption(); } catch {} }, 200).unref();
let recorder = null;
function film(name) {
  caption();
  const grab = windows ? ["-f", "gdigrab", "-framerate", "20", "-i", "desktop"] : ["-f", "x11grab", "-framerate", "20", "-video_size", "1280x900", "-i", process.env.DISPLAY];
  recorder = spawn("ffmpeg", ["-hide_banner", "-loglevel", "warning", "-y", ...grab, "-vf", "crop=trunc(iw/2)*2:trunc(ih/2)*2,pad=iw:ih+150:0:0:black,drawtext=fontfile=font.ttf:textfile=caption.txt:reload=1:expansion=none:fontcolor=white:fontsize=17:line_spacing=6:x=12:y=h-140", "-c:v", "libx264", "-preset", "ultrafast", "-crf", "20", "-pix_fmt", "yuv420p", `${name}.mp4`], { cwd: out, stdio: ["pipe", "inherit", "inherit"] });
}
async function cut() {
  if (!recorder) return;
  const ended = new Promise((done) => recorder.once("exit", done));
  recorder.stdin.end("q");
  await Promise.race([ended, wait(20_000)]);
  recorder = null;
}


const alive = () => app.exitCode === null && app.signalCode === null && !socket.destroyed && family().length > 0;
async function openTab(params) {
  const before = new Set((await ask("list_tabs")).map((tab) => tab.id));
  await ask("windows.create", { profile: "default", ...params });
  return until(async () => (await ask("list_tabs")).find((tab) => !before.has(tab.id) && !tab.loading), 45, "the new tab");
}
async function attach(tab) {
  const made = await until(async () => {
    const reply = await send("devtools.attach", { tab });
    if (reply.error) say(`attach: ${reply.error.message}`);
    return reply.result;
  }, 30, "a DevTools session", 1000);
  return made.session;
}
const cdp = (session, method, params = {}, seconds = 30) => ask("devtools.send", { session, method, params, timeoutMs: seconds * 1000 }, seconds + 5);
async function picture(session, seconds) {
  const began = Date.now();
  const reply = await Promise.race([
    send("devtools.send", { session, method: "Page.captureScreenshot", params: { format: "png" }, timeoutMs: seconds * 1000 }),
    wait((seconds + 15) * 1000).then(() => ({ error: { message: "no answer at all" } })),
  ]);
  const made = reply.result?.result?.data ?? reply.result?.data;
  return { seconds: Number(((Date.now() - began) / 1000).toFixed(1)), picture: Boolean(made), offscreen: reply.result?.offscreen ?? reply.result?.result?.offscreen ?? null, error: reply.error?.message ?? null };
}
function processes(kind) {
  const listed = windows
    ? spawnSync("powershell", ["-NoProfile", "-Command", `Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -like '*--type=${kind}*' -and $_.CommandLine -like '*Ardia*' } | ForEach-Object { $_.ProcessId }`], { encoding: "utf8" }).stdout
    : spawnSync("pgrep", ["-f", `${dirname(dirname(launcher))}.*--type=${kind}`], { encoding: "utf8" }).stdout;
  return listed.split(/\s+/).filter(Boolean).map(Number);
}
const freezer = join(root, "freeze.ps1");
writeFileSync(freezer, `param([string]$Do, [int[]]$Ids)
Add-Type -TypeDefinition 'using System; using System.Runtime.InteropServices; public static class Nt { [DllImport("ntdll.dll")] public static extern int NtSuspendProcess(IntPtr h); [DllImport("ntdll.dll")] public static extern int NtResumeProcess(IntPtr h); }'
foreach ($id in $Ids) { $p = Get-Process -Id $id -ErrorAction SilentlyContinue; if ($p) { if ($Do -eq 'stop') { [void][Nt]::NtSuspendProcess($p.Handle) } else { [void][Nt]::NtResumeProcess($p.Handle) } } }
`);
function hold(pids, stopped) {
  if (windows) spawnSync("powershell", ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", freezer, stopped ? "stop" : "go", pids.join(",")]);
  else for (const pid of pids) { try { process.kill(pid, stopped ? "SIGSTOP" : "SIGCONT"); } catch {} }
}

async function screenshots() {
  const still = await openTab({ url: `${site}/still` });
  await ask("new_tab", { url: `${site}/front` });
  await until(async () => (await ask("list_tabs")).some((tab) => tab.url.endsWith("/front") && !tab.loading), 45, "the front tab");
  await wait(3000);
  say(`tabs: ${JSON.stringify((await ask("list_tabs")).map((tab) => [tab.id, tab.url, tab.active ?? null]))}`);
  const session = await attach(still.id);
  const usual = await picture(session, 30);
  note("screenshot of the background tab", usual);
  if (!usual.offscreen) throw new Error("the engine doesn't treat this tab as off screen, so this would prove nothing");
  for (const [kind, what] of [["renderer", "the page's process paused"], ["gpu-process", "the graphics process paused"]]) {
    const pids = processes(kind);
    say(`pausing ${kind}: ${pids.join(" ")}`);
    hold(pids, true);
    await wait(500);
    note(`screenshot with ${what}`, await picture(session, 60));
    hold(pids, false);
    await wait(4000);
    say(`Ardia is ${alive() ? "running" : "gone"}; ${kind} processes now: ${processes(kind).join(" ")}`);
    note(`screenshot after ${what} runs again`, await picture(session, 30));
    if (!alive()) return;
  }
  shot("screenshots-end");
}

function keepDumps(label) {
  const found = readdirSync(root, { recursive: true }).filter((name) => String(name).endsWith(".dmp"));
  say(`crash dumps: ${found.length ? found.join(", ") : "none"}`);
  found.forEach((name, at) => copyFileSync(join(root, String(name)), join(out, `${label.replaceAll(" ", "-")}-${at}.dmp`)));
}
async function visit(label, params, order) {
  const blank = await openTab({ url: "about:blank", ...params });
  const session = await attach(blank.id);
  const script = "(() => { for (let n = 0; n < 3; n += 1) document.documentElement.appendChild(document.createElement('iframe')); return `${location.href} has ${frames.length} frames`; })()";
  const began = Date.now();
  const at = () => Number(((Date.now() - began) / 1000).toFixed(2));
  const seen = { script: null, scriptAfter: null, pageAfter: null };
  const evaluate = () => send("devtools.send", { session, method: "Runtime.evaluate", params: { expression: script, returnByValue: true }, timeoutMs: 5000 }).then((reply) => {
    seen.script = reply.error?.message ?? JSON.stringify(reply.result).slice(0, 200);
    seen.scriptAfter = at();
  });
  const navigate = () => { send("devtools.send", { session, method: "Page.navigate", params: { url: `${site}/slow` }, timeoutMs: 5000 }).then((reply) => { seen.navigation = `${reply.error?.message ?? "answered"} after ${at()} s`; }); };
  if (order === "script first") { evaluate(); await wait(30); navigate(); } else { navigate(); await wait(600); evaluate(); }
  const ended = Date.now() + 20_000;
  while (Date.now() < ended && alive()) {
    if (seen.pageAfter === null) {
      const tab = (await Promise.race([send("list_tabs"), wait(1000).then(() => ({}))])).result?.find((one) => one.id === blank.id);
      if (tab?.title === "Made-up slow") seen.pageAfter = at();
    }
    await wait(100);
  }
  if (!alive()) { say(`Ardia ended ${at()} s after the script was sent`); await wait(4000); keepDumps(label); }
  note(`${label}, ${order}`, { browserRunning: alive(), exitCode: app.exitCode, signal: app.signalCode, ...seen });
  shot(`${label.replaceAll(" ", "-")}-${order.replaceAll(" ", "-")}`);
  return alive();
}

async function container() {
  for (const order of ["script first", "navigation first"]) {
    if (!(await visit("plain blank tab", {}, order))) return;
    if (!(await visit("blank container tab", { container: "Work" }, order))) return;
  }
}

const ran = [];
for (const [name, run] of [["2-container", container]]) {
  try {
    film(name);
    await start(name);
    await run();
    ran.push(name);
  } catch (problem) {
    say(`STOPPED  ${name}: ${problem.stack}`);
    shot(`${name}-stopped`);
  } finally {
    await cut();
    if (app) { hold(processes("renderer"), false); hold(processes("gpu-process"), false); kill(); }
    await until(() => family().length === 0, 30, "every process to end").catch(() => {});
    await wait(1000);
  }
}
note("finished", ran);
process.exit(ran.length === 1 ? 0 : 1);
