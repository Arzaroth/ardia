import { execFileSync, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, openSync, readFileSync, readlinkSync, rmSync, rmdirSync, unlinkSync, writeFileSync } from "node:fs";
import http from "node:http";
import { homedir } from "node:os";
import { basename, dirname, join } from "node:path";
import { buildSessionSeed, CONTROL_PROTOCOL, connectControlSocket } from "../scripts/agent/film-flow-lib.mjs";

const [app, framework] = process.argv.slice(2);
const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const data = mkdtempSync(join(homedir(), ".f6s-"));
const port = 9400 + Math.floor(Math.random() * 400);
mkdirSync(data, { recursive: true, mode: 0o700 });
writeFileSync(join(data, "session.json"), JSON.stringify(buildSessionSeed({ scenario: { route: "about:blank" }, mode: "light" })));
writeFileSync(join(data, "onboarding.json"), JSON.stringify({ version: 1, completedAt: 1 }));
writeFileSync(join(data, "telemetry.json"), JSON.stringify({ sharing: false, installId: null, decidedAt: 1, askDoneAt: 1 }));

const rows = Array.from({ length: 80 }, (_, i) => `<div style="height:40px;background:linear-gradient(90deg,hsl(${i * 7},70%,60%),hsl(${i * 13},60%,40%))">row ${i}</div>`).join("");
const server = http.createServer((_, reply) => reply.end(`<!doctype html><meta charset=utf-8><title>tall</title><body style="margin:0;width:1280px">${rows}`));
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const page = `http://127.0.0.1:${server.address().port}/`;

const executable = execFileSync("defaults", ["read", join(app, "Contents/Info"), "CFBundleExecutable"], { encoding: "utf8" }).trim();
const logPath = process.env.F6_LOG ?? join(data, "f6-app.log");
const log = openSync(logPath, "w");
const child = spawn(join(app, "Contents/MacOS", executable), ["--background", "--data-dir", data], {
  stdio: ["ignore", log, log],
  env: { ...process.env, ARDIA_BACKGROUND: "1", ARDIA_DATA_DIR: data, ARDIA_REMOTE_DEBUGGING_PORT: String(port), ...(framework ? { ARDIACORE_FRAMEWORK: framework } : {}) },
});
let exited = null;
child.once("exit", (code, signal) => { exited = `${code ?? signal}`; });
const giveUp = setTimeout(() => { console.log("gave up after 90 s"); child.kill("SIGKILL"); forgetLock(); rmSync(data, { recursive: true, force: true }); process.exit(1); }, 90_000);

async function until(what, probe) {
  for (;;) {
    if (exited) throw new Error(`the app ended (${exited}) before ${what}`);
    try { const value = await probe(); if (value) return value; } catch {}
    await wait(100);
  }
}

class Page {
  constructor(socket) {
    this.socket = socket; this.id = 0; this.waiting = new Map(); this.order = [];
    socket.onmessage = ({ data: text }) => {
      const message = JSON.parse(text);
      if (!message.id) return;
      this.order.push(message.id);
      this.waiting.get(message.id)?.(message);
    };
    socket.onclose = () => { for (const done of this.waiting.values()) done({ error: { message: "closed" } }); };
  }
  static async open(url) {
    const target = await (await fetch(`http://127.0.0.1:${port}/json/new?${encodeURIComponent(url)}`, { method: "PUT" })).json();
    const socket = new WebSocket(target.webSocketDebuggerUrl);
    await new Promise((resolve, reject) => { socket.onopen = resolve; socket.onerror = reject; });
    const made = new Page(socket);
    made.target = target.id;
    await until("the page loaded", async () => (await made.send("Runtime.evaluate", { expression: "document.readyState === 'complete' && document.body.scrollHeight > 3000" })).result?.result?.value);
    return made;
  }
  send(method, params = {}) {
    const id = ++this.id;
    return new Promise((resolve) => { this.waiting.set(id, resolve); this.socket.send(JSON.stringify({ id, method, params })); });
  }
  shot(format) {
    return this.send("Page.captureScreenshot", { format, captureBeyondViewport: true, clip: { x: 0, y: 0, width: 1280, height: 3000, scale: 1 } });
  }
}
const mark = (text) => createHash("sha256").update(text).digest("hex").slice(0, 16);
const memory = () => Number(execFileSync("ps", ["-o", "rss=", "-p", String(child.pid)], { encoding: "utf8" })) / 1024;

let lock = null;
function forgetLock() {
  if (!lock || !/^(com|dev)\.ardia\.browser\.\w{6}$/.test(basename(lock))) return;
  for (const name of ["SingletonCookie", "SingletonSocket"]) try { unlinkSync(join(lock, name)); } catch {}
  try { rmdirSync(lock); } catch {}
}
let failed = false;
try {
  await until("remote debugging answered", async () => (await fetch(`http://127.0.0.1:${port}/json/version`)).ok);
  const control = await until("the control socket answered", () => connectControlSocket(join(data, "ArdiaControl.sock")));
  try { lock = dirname(readlinkSync(join(data, "Chromium/SingletonSocket"))); } catch {}
  let asked = 1;
  await control.request(asked++, "hello", { protocol: CONTROL_PROTOCOL });
  const tall = await Page.open(page);
  for (const format of ["png", "jpeg", "webp"]) {
    const marks = [], times = [];
    for (let i = 0; i < 3; i += 1) {
      const start = performance.now();
      const answer = await tall.shot(format);
      times.push((performance.now() - start).toFixed(0));
      marks.push(answer.result ? mark(answer.result.data) : JSON.stringify(answer.error));
    }
    console.log(`RESULT ${format}: ${marks.join(" ")}, ${times.join(" ")} ms`);
  }
  const before = memory();
  const stalls = async () => (await control.request(asked++, "profile", {})).main_thread;
  const calm = await stalls();
  let peak = before, running = true;
  const watching = (async () => {
    while (running) {
      peak = Math.max(peak, memory());
      await wait(40);
    }
  })();
  const first = tall.id + 1, seen = tall.order.length, began = performance.now();
  const shots = await Promise.all(Array.from({ length: 20 }, () => tall.shot("png")));
  const took = performance.now() - began;
  running = false;
  await watching;
  const order = tall.order.slice(seen);
  console.log(`RESULT 20 at once: ${shots.filter((shot) => shot.result).length} pictures in ${took.toFixed(0)} ms, ${new Set(shots.map((shot) => mark(shot.result?.data ?? ""))).size} different, answers in order ${order.every((id, i) => id === first + i)}`);
  await wait(300);
  const busy = await stalls();
  console.log(`RESULT main thread before: ${JSON.stringify(calm)}`);
  console.log(`RESULT main thread after:  ${JSON.stringify(busy)}`);
  console.log(`RESULT memory: ${before.toFixed(0)} MB before, ${peak.toFixed(0)} MB at most`);
  await wait(3000);
  console.log(`RESULT memory 3 s later: ${memory().toFixed(0)} MB`);
  const closing = await Page.open(page);
  const pending = [closing.shot("png"), closing.shot("png"), closing.shot("png")];
  await wait(30);
  await fetch(`http://127.0.0.1:${port}/json/close/${closing.target}`);
  const ends = await Promise.all(pending.map((shot) => Promise.race([shot.then((answer) => answer.result ? "picture" : answer.error.message), wait(5000).then(() => "no answer")])));
  await control.request(asked++, "status", {});
  console.log(`RESULT tab closed while encoding: ${ends.join(", ")}; the app still answers`);
} catch (error) {
  failed = true;
  console.log(`FAILED ${error.message}`);
}
clearTimeout(giveUp);
child.kill("SIGTERM");
for (let i = 0; i < 80 && exited === null; i += 1) await wait(100);
if (exited === null) child.kill("SIGKILL");
await wait(500);
const lines = readFileSync(logPath, "utf8").split("\n");
console.log(lines.find((line) => line.includes("Chromium from"))?.replace(/^.*Chromium from/, "engine:") ?? "engine: not named in the log");
if (failed) console.log(lines.slice(-25).join("\n"));
rmSync(data, { recursive: true, force: true });
forgetLock();
console.log(`app ended: ${exited}; lock folder ${lock ?? "not found"}`);
server.close();
process.exit(failed ? 1 : 0);
