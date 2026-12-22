import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, renameSync, writeFileSync } from "node:fs";
import net from "node:net";
import { tmpdir } from "node:os";
import { basename, dirname, join, relative } from "node:path";
import { DatabaseSync } from "node:sqlite";

const launcher = process.env.ARDIA_PROOF_APP;
const out = process.env.ARDIA_PROOF_OUT;
const windows = process.platform === "win32";
mkdirSync(out, { recursive: true });
const root = mkdtempSync(join(tmpdir(), "ardia-proof-"));
const data = join(root, "config", "ardia-proof");
const cacheRoot = join(root, "cache", "ardia-proof");
mkdirSync(data, { recursive: true });
const engine = join(data, "Chromium");
const lines = [];
const failures = [];
const wait = (ms) => new Promise((done) => setTimeout(done, ms));

function say(text) {
  const line = `${new Date().toISOString().slice(11, 23)}  ${text}`;
  lines.push(line);
  console.log(line);
  writeFileSync(join(out, "report.txt"), lines.join("\n") + "\n");
}
function check(passed, text) {
  say(`${passed ? "PASS" : "FAIL"}  ${text}`);
  if (!passed) failures.push(text);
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
  response.setHeader("content-type", "text/html; charset=utf-8");
  response.setHeader("set-cookie", `madeup=${name}; Max-Age=864000; Path=/`);
  response.end(`<!doctype html><title>Made-up ${name}</title><body style="font:40px sans-serif;padding:60px">Made-up page for ${name}`);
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
  settings: { defaultProfileId: "default", onboardingCompleted: true, cliControl: true, restoreSession: true, warnBeforeQuitting: false, warnBeforeClosingWindow: false, warnBeforeClosingLastTab: false, loadProfilesWhenOpened: true },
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
async function quit() {
  await ask("quit").catch(() => {});
  await until(() => family().length === 0, 60, "every Ardia process to end");
  await wait(1000);
  say("Ardia has quit and no process is left");
}
function kill() {
  if (windows) spawnSync("taskkill", ["/F", "/T", "/PID", String(app.pid)]);
  else {
    try { process.kill(-app.pid, "SIGKILL"); } catch {}
    for (const pid of family()) { try { process.kill(pid, "SIGKILL"); } catch {} }
  }
}
const clicker = join(root, "click.ps1");
writeFileSync(clicker, `param([int]$X, [int]$Y)
Add-Type -TypeDefinition 'using System; using System.Runtime.InteropServices; public static class Mouse { [DllImport("user32.dll")] public static extern bool SetProcessDPIAware(); [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y); [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint x, uint y, uint data, UIntPtr extra); }'
[void][Mouse]::SetProcessDPIAware()
[void][Mouse]::SetCursorPos($X, $Y)
Start-Sleep -Milliseconds 700
[Mouse]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
Start-Sleep -Milliseconds 60
[Mouse]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
Write-Output "clicked Delete Profile at $X,$Y"
`);
const click = (x, y) => new Promise((done) => {
  const made = spawn("powershell", ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", clicker, String(x), String(y)], { stdio: ["ignore", "pipe", "pipe"] });
  let said = "";
  for (const stream of [made.stdout, made.stderr]) stream.on("data", (chunk) => { said += chunk; });
  made.once("exit", () => done(said.trim()));
});
function shot(name) {
  const file = join(out, `${name}.png`);
  const grab = windows ? ["-f", "gdigrab", "-i", "desktop"] : ["-f", "x11grab", "-video_size", "1280x900", "-i", process.env.DISPLAY];
  spawnSync("ffmpeg", ["-v", "error", "-y", ...grab, "-frames:v", "1", file]);
}
const shown = new Map();
function caption() {
  const rows = [lines.at(-1) ?? ""];
  for (const [name, folder] of shown) {
    const path = join(engine, folder);
    const count = existsSync(path) ? `${readdirSync(path).length} entries` : "GONE";
    const cache = join(cacheRoot, "Chromium", folder);
    rows.push(`${name.padEnd(6)} ${folder.padEnd(28)} folder ${count.padEnd(12)}${windows ? "" : ` cache ${existsSync(cache) ? "there" : "GONE"}`}`);
  }
  const part = join(out, "caption.part");
  writeFileSync(part, rows.join("\n").replaceAll("%", " ").replaceAll("\\", "/"));
  renameSync(part, join(out, "caption.txt"));
}
setInterval(() => { try { caption(); } catch {} }, 200).unref();
let recorder = null;
function film(name) {
  try { caption(); } catch {}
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

function files(folder) {
  if (!existsSync(folder)) return [];
  return readdirSync(folder, { recursive: true, withFileTypes: true }).filter((entry) => entry.isFile()).map((entry) => join(entry.parentPath, entry.name)).sort();
}
function sums(folder) {
  return Object.fromEntries(files(folder).map((file) => [relative(folder, file), createHash("sha256").update(readFileSync(file)).digest("hex")]));
}
function rows(folder, name, sql) {
  const file = files(folder).find((one) => basename(one) === name);
  if (!file) return [];
  const copy = join(mkdtempSync(join(tmpdir(), "ardia-proof-db-")), name);
  copyFileSync(file, copy);
  const database = new DatabaseSync(copy);
  try { return database.prepare(sql).all(); } finally { database.close(); }
}
const visited = (folder) => rows(folder, "History", "select url from urls").map((row) => row.url);
const cookies = (folder) => rows(folder, "Cookies", "select host_key, name from cookies").map((row) => `${row.host_key} ${row.name}`);
const folders = () => readdirSync(engine).filter((name) => existsSync(join(engine, name, "Preferences")));
const folderOf = (name) => {
  const found = folders().filter((folder) => visited(join(engine, folder)).some((url) => url.endsWith(`/${name}`)));
  if (found.length !== 1) throw new Error(`${found.length} folders hold the history of ${name}: ${found}`);
  return found[0];
};
function list(when) {
  say(`profile folders ${when}:`);
  for (const name of folders()) say(`    ${name}: ${files(join(engine, name)).length} files, cache ${files(join(cacheRoot, "Chromium", name)).length} files`);
}
const listed = () => {
  const profiles = JSON.parse(readFileSync(join(engine, "Local State"), "utf8")).profiles ?? JSON.parse(readFileSync(join(engine, "Local State"), "utf8")).profile ?? {};
  return Object.entries(profiles).filter(([key]) => key.includes("deleted")).flatMap(([, value]) => value);
};
const gone = (folder) => !existsSync(join(engine, folder)) && !existsSync(join(cacheRoot, "Chromium", folder));
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

async function visit(name, keepOpen = false) {
  const made = name.startsWith("Personal") ? { id: "default" } : await ask("profiles.create", { name });
  const window = await ask("windows.create", { profile: made.id, url: `${site}/${name}` });
  await until(async () => (await ask("list_tabs")).some((tab) => tab.url.endsWith(`/${name}`) && tab.title === `Made-up ${name}` && !tab.loading), 45, `the page of ${name}`);
  await wait(4000);
  if (!keepOpen) await ask("windows.close", { window: window.id ?? window.window });
  await wait(1500);
  return made.id;
}
async function remove(id, label) {
  const answer = send("profiles.delete", { profile: id });
  await wait(2000);
  shot(`${label}-dialog`);
  if (windows) say(await click(538, 385));
  else {
    const [x, y] = [736, 490];
    spawnSync("xdotool", ["mousemove", String(x), String(y)]);
    await wait(700);
    spawnSync("xdotool", ["click", "1"]);
    say(`clicked Delete Profile at ${x},${y}`);
  }
  const reply = await Promise.race([answer, wait(20_000).then(() => ({ error: { message: "the dialog never answered" } }))]);
  say(`the dialog's answer: ${JSON.stringify(reply.result ?? reply.error)}`);
  return reply.result?.deleted === true;
}

try {
  film("1-delete");
  await start("first launch: make two profiles and visit a page in each");
  const work = await visit("Work");
  await visit("Home");
  await visit("Personal1");
  await quit();
  const [workFolder, homeFolder] = [folderOf("Work"), folderOf("Home")];
  shown.set("Work", workFolder).set("Home", homeFolder);
  list("before the deletion");
  for (const [name, folder] of [["Work", workFolder], ["Home", homeFolder]]) say(`${name} is in "${folder}": history ${JSON.stringify(visited(join(engine, folder)))}, cookies ${JSON.stringify(cookies(join(engine, folder)))}`);
  check(cookies(join(engine, workFolder)).length > 0 && cookies(join(engine, homeFolder)).length > 0, "both made-up profiles have a cookie and history on disk");
  const home = () => [sums(join(engine, homeFolder)), sums(join(cacheRoot, "Chromium", homeFolder))];
  const homeBefore = home();
  const compareHome = (when) => {
    const now = home();
    const changed = [0, 1].flatMap((part) => [...new Set([...Object.keys(now[part]), ...Object.keys(homeBefore[part])])].filter((file) => now[part][file] !== homeBefore[part][file]));
    check(changed.length === 0, `every file of Home and its cache is the same byte for byte ${when}`);
    if (changed.length) say(`    changed: ${changed.slice(0, 30).join(", ")}`);
    say(`    Home still has history ${JSON.stringify(visited(join(engine, homeFolder)))}, cookies ${JSON.stringify(cookies(join(engine, homeFolder)))}`);
  };
  say(`noted SHA-256 of ${Object.keys(homeBefore[0]).length} files of Home and ${Object.keys(homeBefore[1]).length} in its cache`);
  writeFileSync(join(out, "home-sha256.json"), JSON.stringify(homeBefore, null, 1));

  const workBefore = sums(join(engine, workFolder));
  await start("second launch: delete Work, which isn't loaded");
  check(same(sums(join(engine, workFolder)), workBefore), "Ardia runs and hasn't touched Work's folder: the profile isn't loaded");
  check(await remove(work, "work"), "Work is deleted through the dialog");
  const asked = Date.now();
  await until(() => gone(workFolder), 30, "Work's folder and cache to go").then(() => check(true, `Work's folder and cache are gone after ${((Date.now() - asked) / 1000).toFixed(1)} s, with Ardia still running`), (problem) => check(false, problem.message));
  await wait(5000);
  shot("work-after");
  await quit();
  list("after the deletion");
  check(gone(workFolder), "Work's folder and cache are still gone after quitting");
  compareHome("after the deletion");
  await cut();

  film("2-killed-halfway");
  await start("third launch: make a profile with many files");
  const big = await visit("Big");
  await visit("Personal2");
  await quit();
  const bigFolder = folderOf("Big");
  shown.delete("Work");
  shown.set("Big", bigFolder);
  const made = join(engine, bigFolder, "Made up");
  const each = windows ? 300 : 1000;
  for (let folder = 0; folder < 150; folder += 1) {
    mkdirSync(join(made, String(folder)), { recursive: true });
    for (let file = 0; file < each; file += 1) writeFileSync(join(made, String(folder), String(file)), "made up");
  }
  const madeLeft = () => {
    let count = 0;
    for (let folder = 0; folder < 150; folder += 1) { try { count += readdirSync(join(made, String(folder))).length; } catch {} }
    return count;
  };
  list("before the interrupted deletion");
  await start("fourth launch: delete Big and kill Ardia while its files are going");
  const answer = remove(big, "big");
  await until(() => madeLeft() < 150 * each, 60, "the files to start going", 5);
  kill();
  await answer.catch(() => {});
  await until(() => family().length === 0, 30, "every killed process to end");
  const left = files(join(engine, bigFolder)).length;
  say(`killed with ${left} files left in "${bigFolder}"; Chromium's list of deleted profiles on disk: ${JSON.stringify(listed())}`);
  check(left > 0, "the kill came halfway: part of the folder was still there");
  check(listed().includes(bigFolder), "the folder was saved for deletion before the kill");
  list("after the kill");
  await start("fifth launch: Ardia finishes the job");
  await until(() => gone(bigFolder), 60, "Big's folder and cache to go").then(() => check(true, "the next launch removed the rest of the folder and its cache"), (problem) => check(false, problem.message));
  await wait(4000);
  shot("big-after");
  say(`profiles Ardia lists now: ${(await ask("profiles.list")).map((profile) => profile.name).join(", ")}`);
  await quit();
  list("after the next launch");
  compareHome("after the interrupted deletion");
  await cut();

  film("3-loaded");
  await start("sixth launch: delete a profile while its page is open");
  const known = new Set(folders());
  const open = await visit("Open", true);
  const openFolder = await until(() => folders().find((folder) => !known.has(folder)), 40, "a folder for Open");
  shown.delete("Big");
  shown.set("Open", openFolder);
  await remove(open, "open");
  const went = await until(() => gone(openFolder), 25, "Open's folder to go").then(() => true, () => false);
  say(`with its page open, Open's folder ${went ? "went while Ardia was running" : "was still there after 25 s"}`);
  shot("open-after");
  await quit();
  if (!went) {
    await start("seventh launch: Ardia finishes the job");
    await until(() => gone(openFolder), 60, "Open's folder to go").catch(() => {});
    await quit();
  }
  check(gone(openFolder), "the folder and cache of the profile that was open are gone");
  list("at the end");
} catch (problem) {
  check(false, `stopped: ${problem.stack}`);
  shot("stopped");
} finally {
  await cut();
  if (app && app.exitCode === null) kill();
}
say(failures.length ? `${failures.length} checks failed` : "every check passed");
process.exit(failures.length ? 1 : 0);
