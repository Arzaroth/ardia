import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, openSync, readFileSync, readlinkSync, rmSync, rmdirSync, unlinkSync, writeFileSync } from "node:fs";
import http from "node:http";
import { homedir } from "node:os";
import { basename, dirname, join } from "node:path";
import { createInterface } from "node:readline";
import { buildSessionSeed, CONTROL_PROTOCOL, connectControlSocket } from "../scripts/agent/film-flow-lib.mjs";

const [label, app, helper, watcher, rounds, seen, out, framework] = process.argv.slice(2);
const hidden = seen !== "visible";
const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const say = (text) => console.log(`${label}: ${text}`);
const data = mkdtempSync(join(homedir(), ".f6d-"));
const port = 9400 + Math.floor(Math.random() * 400);
const watch = join(out, `${label}-watch`);
mkdirSync(watch, { recursive: true });
writeFileSync(join(data, "session.json"), JSON.stringify(buildSessionSeed({ scenario: { route: "about:blank" }, mode: "light" })));
writeFileSync(join(data, "onboarding.json"), JSON.stringify({ version: 1, completedAt: 1 }));
writeFileSync(join(data, "telemetry.json"), JSON.stringify({ sharing: false, installId: null, decidedAt: 1, askDoneAt: 1 }));

const screens = spawn(helper, [], { stdio: ["pipe", "pipe", "inherit"] });
const replies = [];
createInterface({ input: screens.stdout }).on("line", (line) => replies.shift()?.(JSON.parse(line)));
const display = (command) => new Promise((resolve) => { replies.push(resolve); screens.stdin.write(`${command}\n`); });

const server = http.createServer((_, reply) => reply.end("<!doctype html><title>moving</title><body><canvas id=c width=600 height=300></canvas><script>let n=0;const g=c.getContext('2d');(function f(){n++;g.fillStyle=`hsl(${n%360},80%,50%)`;g.fillRect(n%500,50,90,90);requestAnimationFrame(f)})()</script>"));
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const executable = execFileSync("defaults", ["read", join(app, "Contents/Info"), "CFBundleExecutable"], { encoding: "utf8" }).trim();
const logPath = join(data, "f6-app.log");
const log = openSync(logPath, "w");
const child = spawn(join(app, "Contents/MacOS", executable), ["--no-onboarding", "--use-mock-keychain", "--data-dir", data, ...(hidden ? ["--background"] : [])], {
  stdio: ["ignore", log, log],
  env: { ...process.env, ARDIA_DATA_DIR: data, ARDIA_TEST_INPUT: "1", ARDIA_REMOTE_DEBUGGING_PORT: String(port), DYLD_INSERT_LIBRARIES: watcher, F6_WATCH: watch, ...(hidden ? { ARDIA_BACKGROUND: "1" } : {}), ...(framework ? { ARDIACORE_FRAMEWORK: framework } : {}) },
});
let exited = null, lock = null, failed = 0;
child.once("exit", (code, signal) => { exited = `${code ?? signal}`; });

async function until(what, probe, ms = 30_000) {
  const end = Date.now() + ms;
  let last = "";
  while (Date.now() < end) {
    if (exited !== null) throw new Error(`the app ended (${exited}) before ${what}`);
    try { const value = await probe(); if (value) return value; } catch (error) { last = error.message; }
    await wait(20);
  }
  throw new Error(`${what}: not within ${ms} ms ${last}`);
}
const counts = () => { const bytes = readFileSync(join(watch, "counts")); return { builds: Number(bytes.readBigUInt64LE(0)), notices: Number(bytes.readBigUInt64LE(8)) }; };
const middle = ({ x, y, w, h }) => ({ x: x + w / 2, y: y + h / 2 });
const holds = (screen, at) => at.x >= screen.x && at.x < screen.x + screen.w && at.y >= screen.y && at.y < screen.y + screen.h;

let finishing = false;
async function finish() {
  if (finishing) return;
  finishing = true;
  if (screens.exitCode === null) {
    display("remove").catch(() => {});
    screens.stdin.end();
    for (let i = 0; i < 50 && screens.exitCode === null; i += 1) await wait(100);
    if (screens.exitCode === null) screens.kill("SIGKILL");
  }
  if (exited === null) child.kill("SIGTERM");
  for (let i = 0; i < 80 && exited === null; i += 1) await wait(100);
  if (exited === null) child.kill("SIGKILL");
  await wait(500);
  writeFileSync(join(out, `${label}-app.log`), readFileSync(logPath));
  say(readFileSync(logPath, "utf8").split("\n").find((line) => line.includes("Chromium from"))?.replace(/^.*Chromium from/, "engine:") ?? "engine: not named in the log");
  if (lock && /^(com|dev)\.ardia\.browser\.\w{6}$/.test(basename(lock))) {
    for (const name of ["SingletonCookie", "SingletonSocket"]) try { unlinkSync(join(lock, name)); } catch {}
    try { rmdirSync(lock); } catch {}
  }
  rmSync(data, { recursive: true, force: true });
  server.close();
}

async function stop(why) {
  say(`FAILED ${why}`);
  await finish();
  process.exit(1);
}
for (const signal of ["SIGINT", "SIGTERM", "SIGHUP"]) process.on(signal, () => stop(signal));
setTimeout(() => stop("gave up after 400 s"), 400_000).unref();
screens.stdin.on("error", () => {});
screens.once("exit", (code, signal) => { if (!finishing) stop(`the display helper ended (${code ?? signal})`); });

try {
  if (!(await display("check")).class) throw new Error("macOS has no CGVirtualDisplay");
  await until("remote debugging answered", async () => (await fetch(`http://127.0.0.1:${port}/json/version`)).ok);
  const control = await until("the control socket answered", () => connectControlSocket(join(data, "ArdiaControl.sock")));
  let asked = 1;
  const ask = (method, params = {}) => control.request(asked++, method, params, 60_000);
  await ask("hello", { protocol: CONTROL_PROTOCOL });
  await until("a window opened", async () => (await ask("status")).windows >= 1);
  lock = dirname(readlinkSync(join(data, "Chromium/SingletonSocket")));
  const window = "w1";
  await ask("open_url", { url: `http://127.0.0.1:${server.address().port}/` });
  const target = await until("the page opened", async () => (await (await fetch(`http://127.0.0.1:${port}/json`)).json()).find((one) => one.title === "moving"));
  const socket = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => { socket.onopen = resolve; socket.onerror = reject; });
  const open = new Map();
  let sent = 0;
  socket.onmessage = ({ data: text }) => { const message = JSON.parse(text); open.get(message.id)?.(message.result?.result?.value); open.delete(message.id); };
  const page = (expression) => new Promise((resolve) => { open.set(++sent, resolve); socket.send(JSON.stringify({ id: sent, method: "Runtime.evaluate", params: { expression, returnByValue: true } })); setTimeout(() => resolve(undefined), 3000); });
  await wait(1500);

  const mainThread = async () => (await ask("profile")).main_thread;
  const frames = async () => (await ask("profile")).frames.main.frames;
  const problem = (round, what) => { failed += 1; say(`WRONG round ${round}: ${what}`); };
  const askedBefore = (await display("asking")).length;
  async function sound(round, step, { onOurs } = {}) {
    const asking = await display("asking");
    if (asking.length > askedBefore) {
      writeFileSync(join(out, "macos-asked"), asking.join("\n"));
      throw new Error(`macOS is asking something (${asking.join(", ")}); stopped without touching it`);
    }
    try {
      const where = await until(`${step}: window on a visible screen`, async () => {
        const list = await display("list");
        const mine = (await display(`windows ${child.pid}`)).find((one) => one.shown);
        const on = mine && list.find((screen) => holds(screen, middle(mine)));
        return on && (onOurs === undefined || on.ours === onOurs) && { on, mine };
      }, 4000);
      const from = await page("n");
      await until(`${step}: page draws`, async () => (await page("n")) > from + 2, 4000);
      const drawn = await frames();
      let nudge = 0;
      await until(`${step}: window draws`, async () => {
        nudge += 1;
        await ask("input", { window, actions: [{ type: "move", x: 100, y: 200 + (nudge % 8) * 30 }] });
        return (await frames()) > drawn;
      }, 4000);
      await until(`${step}: the page knows its screen`, async () => {
        const [w, h, scale] = (await page("[screen.width,screen.height,devicePixelRatio]")) ?? [];
        if (w === where.on.w && h === where.on.h && scale === where.on.scale) return true;
        throw new Error(`page says ${w}x${h} at ${scale}, screen is ${where.on.w}x${where.on.h} at ${where.on.scale}`);
      }, 4000);
    } catch (error) {
      if (exited !== null) throw error;
      problem(round, error.message);
    }
  }
  const moveTo = async (screen) => {
    const primary = (await display("list")).find((one) => one.main);
    const w = Math.min(1000, screen.w - 80), h = Math.min(640, screen.h - 120);
    await ask("windows.setFrame", { window, frame: [Math.round(screen.x + 40), Math.round(primary.h - (screen.y + 60 + h)), w, h] });
  };
  const did = async (command) => { const answer = await display(command); if (answer.error) throw new Error(`${command}: ${answer.error}`); return answer; };
  const ours = () => until("the virtual screen is active", async () => (await display("list")).find((one) => one.ours), 6000);

  await sound(0, "at rest", { onOurs: false });
  const start = counts(), calm = await mainThread(), perRound = [], ids = new Set(), began = Date.now();
  for (let round = 1; round <= Number(rounds); round += 1) {
    const before = counts().builds;
    const [w, h, sharp] = round % 2 ? [1920, 1080, 0] : [1280, 720, 1];
    ids.add((await did(`attach 7 ${w} ${h} ${sharp}`)).id);
    let extra = await ours();
    await sound(round, "attached", {});
    await moveTo(extra);
    await sound(round, "window on the virtual screen", { onOurs: true });
    if (round % 4 === 1) {
      await did(`size ${round % 8 === 1 ? "1600 900 0" : "2560 1440 0"}`);
      await wait(200);
      await sound(round, "resized", { onOurs: true });
    }
    if (round % 4 === 2) {
      await did("main 1");
      await wait(200);
      await sound(round, "virtual screen is the main one", {});
      await did("main 0");
      await wait(200);
      extra = await ours();
      await moveTo(extra);
    }
    const full = !hidden && round % 4 === 3;
    if (full) {
      await ask("windows.setFullScreen", { window, on: true });
      await until("full screen", async () => (await ask("windows.geometry", { window })).fullScreen, 6000);
    }
    await did("remove");
    await until("the virtual screen is gone", async () => !(await display("list")).some((one) => one.ours), 6000);
    await sound(round, full ? "removed in full screen" : "removed", { onOurs: false });
    if (full && (await ask("windows.geometry", { window })).fullScreen) {
      await ask("windows.setFullScreen", { window, on: false });
      await until("full screen ended", async () => !(await ask("windows.geometry", { window })).fullScreen, 6000);
    }
    perRound.push(counts().builds - before);
  }
  const end = counts(), busy = await mainThread();
  say(`RESULT ${rounds} rounds in ${((Date.now() - began) / 1000).toFixed(0)} s, ${failed} wrong, display ID ${[...ids].join(" ")}, ${hidden ? "hidden, no full screen" : "visible"}`);
  say(`RESULT displays built: ${end.builds - start.builds}, per round ${perRound.join(" ")}; screen notices ${end.notices - start.notices}`);
  say(`RESULT main thread before: ${JSON.stringify(calm)}`);
  say(`RESULT main thread after:  ${JSON.stringify(busy)}`);
} catch (error) {
  failed += 1;
  say(`FAILED ${error.message}`);
}
await finish();
say(`app ended: ${exited}`);
process.exit(failed ? 1 : 0);
