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
  const session = buildSessionSeed({ scenario: { route: "https://example.com/", seed: { settings: { addressBar: "toolbar" } } }, mode: "light" });
  writeFileSync(join(data, "session.json"), JSON.stringify(session));
  writeFileSync(join(data, "onboarding.json"), JSON.stringify({ version: 1, completedAt: 1 }));
  writeFileSync(join(data, "telemetry.json"), JSON.stringify({ sharing: false, installId: null, decidedAt: 1, askDoneAt: 1 }));
  const version = execFileSync("defaults", ["read", join(app, "Contents/Info"), "CFBundleShortVersionString"], { encoding: "utf8" }).trim();
  writeFileSync(join(data, "release-notes.json"), JSON.stringify({ version: 1, lastVersion: version, versionSource: "app" }));
}

async function filmed(name, seconds, act) {
  seed();
  try { execFileSync("sudo", ["-n", "purge"]); } catch { console.log("purge refused"); }
  const movie = join(out, `${side}-${name}.mov`);
  const camera = spawn("screencapture", ["-v", "-x", `-V${seconds}`, movie], { stdio: "inherit" });
  await wait(1500);
  const started = Date.now();
  const child = spawn(join(app, "Contents/MacOS", executable), [], { stdio: "ignore", env: { ...process.env, ARDIA_TEST_INPUT: "1" } });
  const ended = new Promise((resolve) => child.once("exit", resolve));
  let client = null;
  while (!client && Date.now() - started < 60_000) {
    try { client = await connectControlSocket(join(data, "ArdiaControl.sock")); } catch { await wait(10); }
  }
  let id = 1;
  const ask = (method, params = {}) => client.request(id++, method, params);
  await ask("hello", { protocol: CONTROL_PROTOCOL });
  while (!((await ask("status")).windows >= 1)) await wait(5);
  const note = (what) => console.log(`${side} ${name}: ${what} at ${Date.now() - started} ms`);
  note("first window");
  try { await act(ask, note); } catch (error) { console.log(`${side} ${name}: ${error.message}`); }
  await new Promise((resolve) => camera.once("exit", resolve));
  child.kill("SIGTERM");
  await Promise.race([ended, wait(8000)]);
  child.kill("SIGKILL");
  console.log(`${movie}: ${existsSync(movie)}`);
}

const key = (ask, value, window) => ask("input", { ...(window ? { window } : {}), actions: [{ type: "key", key: value }] });

await filmed("downloads", 14, async (ask, note) => {
  await key(ask, "cmd-j");
  note("downloads asked for");
  await wait(3000);
  await key(ask, "escape");
  await wait(1500);
  await key(ask, "cmd-j");
  note("downloads asked for again");
  await wait(2500);
});

const press = `
tell application "System Events"
  set theProcess to first process whose unix id is PID
  repeat with theWindow in windows of theProcess
    repeat with theItem in (entire contents of theWindow)
      try
        if (name of theItem is "Open Ardia at login" or description of theItem is "Open Ardia at login") and role of theItem is in {"AXCheckBox", "AXSwitch", "AXButton"} then
          perform action "AXPress" of theItem
          return "pressed " & (role of theItem) & " " & (value of theItem as text)
        end if
      end try
    end repeat
  end repeat
  return "not found"
end tell`;

await filmed("login", 30, async (ask, note) => {
  await wait(2500);
  await ask("open_url", { url: "ardia://settings/general" });
  await wait(2500);
  const pid = execFileSync("pgrep", ["-n", "-f", join(app, "Contents/MacOS", executable)], { encoding: "utf8" }).trim();
  for (const turn of ["on", "off"]) {
    note(`switch ${turn}: ${execFileSync("osascript", ["-e", press.replace("PID", pid)], { encoding: "utf8", timeout: 20_000 }).trim()}`);
    await wait(2000);
  }
});
