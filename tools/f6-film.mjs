import { execFileSync, spawn } from "node:child_process";
import { cpSync, existsSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { buildSessionSeed, CONTROL_PROTOCOL, connectControlSocket } from "../scripts/agent/film-flow-lib.mjs";

const [side, app, out] = process.argv.slice(2);
const data = join(homedir(), "Library/Application Support/com.ardia.browser");
const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const executable = execFileSync("defaults", ["read", join(app, "Contents/Info"), "CFBundleExecutable"], { encoding: "utf8" }).trim();

function seed() {
  rmSync(data, { recursive: true, force: true });
  mkdirSync(data, { recursive: true, mode: 0o700 });
  const session = buildSessionSeed({ scenario: { route: "https://example.com/", seed: { settings: { addressBar: "toolbar", addressBarButtons: "always" } } }, mode: "light" });
  writeFileSync(join(data, "session.json"), JSON.stringify(session));
  writeFileSync(join(data, "onboarding.json"), JSON.stringify({ version: 1, completedAt: 1 }));
  writeFileSync(join(data, "telemetry.json"), JSON.stringify({ sharing: false, installId: null, decidedAt: 1, askDoneAt: 1 }));
  const version = execFileSync("defaults", ["read", join(app, "Contents/Info"), "CFBundleShortVersionString"], { encoding: "utf8" }).trim();
  writeFileSync(join(data, "release-notes.json"), JSON.stringify({ version: 1, lastVersion: version, versionSource: "app" }));
}

async function filmed(name, seconds, act, { delay = 0, record = true } = {}) {
  seed();
  try { execFileSync("sudo", ["-n", "purge"]); } catch { console.log("purge refused"); }
  const movie = join(out, `${side}-${name}.mov`);
  const camera = record ? spawn("screencapture", ["-v", "-x", `-V${seconds}`, movie], { stdio: "inherit" }) : null;
  const filmedAll = camera && new Promise((resolve) => camera.once("exit", resolve));
  if (record) await wait(1500);
  const started = Date.now();
  const slow = delay ? { DYLD_INSERT_LIBRARIES: process.env.F6_SLOW_LIBRARY, F6_LOAD_DELAY_MS: String(delay) } : {};
  const child = spawn(join(app, "Contents/MacOS", executable), [], { stdio: "ignore", env: { ...process.env, ARDIA_TEST_INPUT: "1", ...slow } });
  const ended = new Promise((resolve) => child.once("exit", resolve));
  let client = null;
  while (!client && Date.now() - started < 60_000) {
    try { client = await connectControlSocket(join(data, "ArdiaControl.sock")); } catch { await wait(10); }
  }
  const note = (what) => console.log(`${side} ${name}: ${what} at ${Date.now() - started} ms`);
  let answer = null;
  try {
    let id = 1;
    const ask = (method, params = {}) => client.request(id++, method, params);
    await ask("hello", { protocol: CONTROL_PROTOCOL });
    while (!((await ask("status")).windows >= 1)) await wait(5);
    note("first window");
    answer = await act(ask, note, child.pid);
  } catch (error) {
    console.log(`${side} ${name}: ${error.message}`);
  }
  if (filmedAll) await filmedAll;
  child.kill("SIGTERM");
  await Promise.race([ended, wait(8000)]);
  child.kill("SIGKILL");
  if (record) console.log(`${movie}: ${existsSync(movie)}`);
  return answer;
}

const input = (ask, ...actions) => ask("input", { actions });
const key = (ask, value) => input(ask, { type: "key", key: value });

const find = `
on run argv
  set thePid to (item 1 of argv) as integer
  set theLabel to item 2 of argv
  set thePress to item 3 of argv
  tell application "System Events"
    set theProcess to first process whose unix id is thePid
    repeat with theWindow in windows of theProcess
      set {wx, wy} to position of theWindow
      repeat with theItem in (entire contents of theWindow)
        try
          if (name of theItem is theLabel or description of theItem is theLabel) and role of theItem is in {"AXCheckBox", "AXSwitch", "AXButton", "AXPopUpButton", "AXMenuButton"} then
            if thePress is "press" then perform action "AXPress" of theItem
            set {x, y} to position of theItem
            set {w, h} to size of theItem
            return ((x - wx + w / 2) as text) & " " & ((y - wy + h / 2) as text) & " " & (role of theItem)
          end if
        end try
      end repeat
    end repeat
    return "missing"
  end tell
end run`;
const look = (pid, label, press = "look") =>
  execFileSync("osascript", ["-e", find, String(pid), label, press], { encoding: "utf8", timeout: 40_000 }).trim();

const button = await filmed("look", 0, async (ask, note, pid) => {
  await wait(4000);
  await input(ask, { type: "move", x: 640, y: 24 });
  await wait(600);
  const found = look(pid, "Site Controls");
  note(`site controls button: ${found}`);
  return found;
}, { record: false });

const open = {
  downloads: (ask) => key(ask, "cmd-j"),
  site: async (ask) => {
    const [x, y] = button.split(" ").map(Number);
    await input(ask, { type: "move", x, y }, { type: "click", x, y });
  },
};

for (const what of ["downloads", "site"]) {
  if (what === "site" && !/^\d/.test(button ?? "")) {
    console.log(`${side}: no site controls button to click`);
    continue;
  }
  for (const [speed, delay] of [["normal", 0], ["slow", 1000]]) {
    await filmed(`${what}-${speed}`, 11, async (ask, note) => {
      const sent = Date.now();
      await open[what](ask);
      note(`${what} asked for, answered after ${Date.now() - sent} ms`);
      const next = Date.now();
      await ask("status");
      note(`next answer after ${Date.now() - next} ms`);
      await wait(2500);
      await key(ask, "escape");
      await wait(900);
      await open[what](ask);
      note(`${what} asked for again`);
      await wait(1500);
    }, { delay });
  }
}

await filmed("login", 26, async (ask, note, pid) => {
  await wait(2500);
  await ask("open_url", { url: "ardia://settings/general" });
  await wait(2500);
  for (const turn of ["on", "off"]) {
    note(`switch ${turn}: ${look(pid, "Open Ardia at login", "press")}`);
    await wait(1500);
  }
});
