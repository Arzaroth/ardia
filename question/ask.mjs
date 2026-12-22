import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import net from "node:net";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";

const windows = process.platform === "win32";
const launcher = process.env.ARDIA_PROOF_APP;
const out = process.env.ARDIA_PROOF_OUT;
mkdirSync(out, { recursive: true });
const wait = (ms) => new Promise((done) => setTimeout(done, ms));
async function until(test, seconds, what) {
  const end = Date.now() + seconds * 1000;
  while (Date.now() < end) {
    const value = await test();
    if (value) return value;
    await wait(150);
  }
  throw new Error(`${what} didn't happen in ${seconds} s`);
}
const running = () => (windows
  ? spawnSync("powershell", ["-NoProfile", "-Command", "Get-Process -Name Ardia -ErrorAction SilentlyContinue | ForEach-Object { $_.Id }"], { encoding: "utf8" })
  : spawnSync("pgrep", ["-f", dirname(dirname(launcher))], { encoding: "utf8" })).stdout.trim();
function kill(app) {
  if (windows) spawnSync("taskkill", ["/F", "/T", "/PID", String(app.pid)]);
  else {
    try { process.kill(-app.pid, "SIGKILL"); } catch {}
    for (const pid of running().split("\n").filter(Boolean)) { try { process.kill(Number(pid), "SIGKILL"); } catch {} }
  }
}
function controlPath(data) {
  if (!windows) return existsSync(join(data, "ArdiaControl.sock")) ? join(data, "ArdiaControl.sock") : null;
  const file = join(data, "ardia.pipes");
  if (!existsSync(file)) return null;
  const slot = readFileSync(file, "utf8").split(/\r?\n/).map((line) => line.trim()).find((line) => line.length === 32);
  const pipe = slot && readdirSync("\\\\.\\pipe\\").find((one) => one.startsWith("ardia-control-") && one.endsWith(`-${slot}`));
  return pipe ? `\\\\.\\pipe\\${pipe}` : null;
}
const cases = {
  normal: { asked: "work", containers: true },
  default: { asked: "default", containers: true },
  "shared-with-containers": { asked: "work", shared: true, containers: true },
  "shared-without-containers": { asked: "work", shared: true, containers: false },
};

async function picture(language, kind) {
  const { asked, shared, containers } = cases[kind];
  const name = `${windows ? "windows" : "linux"}-${kind}-${language}`;
  const data = join(mkdtempSync(join(tmpdir(), "ardia-question-")), "data");
  mkdirSync(data, { recursive: true });
  writeFileSync(join(data, "session.json"), JSON.stringify({
    version: 2,
    profiles: {
      default: { id: "default", name: "Personal", color: "orange", icon: null, createdAt: 1 },
      work: {
        id: "work", name: "Work", color: "green", icon: null, createdAt: 2, ...(shared ? { dataId: "default" } : {}),
        containers: containers ? [{ id: "work-banking", name: "Banking", color: "green", icon: "symbol:creditcard.fill" }] : [],
      },
    },
    profileOrder: ["default", "work"],
    windows: [{ id: "w1", profileId: "default", incognito: false, sidebarOpen: true, frame: [8, 8, 1000, 680], createdAt: 1, tabIds: [], activeTabIds: {} }],
    windowOrder: ["w1"], focusedWindowId: "w1",
    tabs: [], groups: [], splits: [], closedTabs: [], closedWindows: [], closedGroups: [], cleanedTabs: [],
    settings: { defaultProfileId: "default", onboardingCompleted: true, cliControl: true, restoreSession: true, language, appearance: "light" },
  }));
  const env = { ...process.env, ARDIA_DATA_DIR: data, RUST_LOG: "info", ...(windows ? {} : { XDG_CONFIG_HOME: join(dirname(data), "config"), XDG_CACHE_HOME: join(dirname(data), "cache"), XDG_SESSION_TYPE: "x11" }) };
  delete env.ARDIA_BACKGROUND;
  const app = spawn(launcher, ["--no-onboarding", ...(windows ? [] : ["--ozone-platform=x11"])], { env, cwd: dirname(launcher), detached: !windows, stdio: ["ignore", "pipe", "pipe"] });
  const log = [];
  for (const stream of [app.stdout, app.stderr]) stream.on("data", (chunk) => { log.push(chunk); });
  try {
    const path = await until(() => controlPath(data), 90, "the control socket");
    const socket = await until(() => new Promise((done) => {
      const made = net.createConnection(path);
      made.once("connect", () => done(made));
      made.once("error", () => done(null));
    }), 30, "a control connection");
    socket.on("error", () => {});
    const waiting = new Map();
    let text = "";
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
    let requests = 0;
    const send = (method, params = {}) => new Promise((done) => {
      const id = ++requests;
      waiting.set(id, done);
      socket.write(`${JSON.stringify({ id, method, params })}\n`);
    });
    const ask = async (method, params) => {
      const reply = await Promise.race([send(method, params), wait(30_000).then(() => ({ error: { message: "no reply" } }))]);
      if (reply.error) throw new Error(`${method}: ${reply.error.message}`);
      return reply.result;
    };
    await ask("hello", { protocol: 4 });
    await until(async () => { const status = await ask("status"); return status.started && status.windows >= 1; }, 60, "a window");
    const containersNow = (await ask("profiles.containers", { profile: "work" })).containers.length;
    if (containersNow !== (containers ? 1 : 0)) throw new Error(`Work has ${containersNow} containers`);
    await wait(2500);
    let answered = null;
    send("profiles.delete", { profile: asked }).then((reply) => { answered = reply; });
    await wait(3500);
    if (answered) throw new Error(`the question was answered by itself: ${JSON.stringify(answered)}`);
    const shot = spawnSync("ffmpeg", ["-v", "error", "-y", ...(windows ? ["-f", "gdigrab", "-i", "desktop"] : ["-f", "x11grab", "-video_size", "1280x900", "-i", process.env.DISPLAY]), "-frames:v", "1", join(out, `${name}.png`)], { encoding: "utf8" });
    if (shot.status !== 0) throw new Error(`no picture: ${shot.stderr}`);
    if (windows) spawnSync("powershell", ["-NoProfile", "-Command", "(New-Object -ComObject WScript.Shell).SendKeys('{ESC}')"]);
    else spawnSync("xdotool", ["key", "Escape"]);
    await until(() => answered, 15, "the answer after Escape");
    if (answered.result?.deleted !== false) throw new Error(`Escape was answered with ${JSON.stringify(answered)}`);
    const listed = (await ask("profiles.list")).map((profile) => profile.id).sort();
    if (JSON.stringify(listed) !== JSON.stringify(["default", "work"])) throw new Error(`Ardia lists ${listed}`);
    await wait(2000);
    socket.destroy();
  } finally {
    writeFileSync(join(out, `${name}.log`), Buffer.concat(log).subarray(-60_000));
    kill(app);
    await until(() => !running(), 30, "the end of every Ardia process");
  }
  const saved = JSON.parse(readFileSync(join(data, "session.json"), "utf8"));
  const both = saved.profiles.default && saved.profiles.work;
  if (!both || saved.profileDataToDelete) throw new Error(`the saved session holds ${Object.keys(saved.profiles)} and notes ${JSON.stringify(saved.profileDataToDelete)}`);
  console.log(`took ${name}; both profiles are still listed and saved, and nothing is noted for deletion`);
}

let failed = 0;
for (const language of ["en", "zh-Hans"]) {
  for (const kind of Object.keys(cases)) {
    try {
      await picture(language, kind);
    } catch (problem) {
      failed += 1;
      console.log(`FAIL ${language} ${kind}: ${problem.stack}`);
    }
  }
}
process.exit(failed ? 1 : 0);
