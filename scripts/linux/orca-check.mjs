#!/usr/bin/env node
import { spawn, spawnSync } from "node:child_process";
import { randomBytes, randomUUID } from "node:crypto";
import { closeSync, existsSync, fstatSync, mkdirSync, mkdtempSync, openSync, readFileSync, readSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import http from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { CONTROL_PROTOCOL, FIELD_BOX, FIELD_COLOR, PAGE_COLOR, RUN_MARKER, SOCKET_NAME, XVFB_SCREEN, captureX11Frame, checkLayout, clickX11, encodePng, findPage, isTransientStartupTimeout, keysX11, latestViewport, pagePressAway, resolveAppLayout, seedSession, statusReady, tryConnectUnix, unpackPackage, watchProcessFamily } from "./smoke-gpui.mjs";

export const ORDERS = {
  "orca-first": { gates: true, orcaFirst: true },
  "ardia-first": { gates: false },
  "ardia-first-enabled": { gates: false, enabled: true },
  "forced-pages": { gates: false, forced: true },
};
export const DEFAULT_ORDERS = ["orca-first", "ardia-first"];

const USAGE = `usage: node scripts/linux/orca-check.mjs (--app DIR | --package FILE) --out DIR [--order NAME]... [--repeat N] [--no-sandbox]

Runs the real Orca screen reader against a packaged Ardia on X11 and checks what Orca says, read from its debug log.
Each order gets its own Xvfb, openbox, D-Bus session, accessibility bus, keyring and scratch home. Needs orca, openbox,
at-spi2-core, xvfb, x11-utils, gnome-keyring, libxtst6 and gdbus. Orca allows one copy per user, so orders run in turn.

Checks, each with the name and the role apart, on lines Orca wrote after the action:
  page-heading    h on a local page says a heading
  page-link       k on it says a link
  address-field   Ctrl+L says the address field
  address-again   closing it and pressing Ctrl+L again says it again
  toolbar-tab     Tab after a click on an empty part of the sidebar reaches a toolbar button and says it
  new-page        h says a heading on a page opened after both were running
  toolbar-button  an assistive client focuses the Hide Tabs button and Orca says it

  --order NAME    orca-first (the only order that can fail the run), ardia-first (nothing has turned accessibility on),
                  ardia-first-enabled (accessibility already on) or forced-pages (a diagnosis only: it starts Ardia with
                  --force-renderer-accessibility, which hides the bugs this looks for); default ${DEFAULT_ORDERS.join(" and ")}
  --repeat N      run every order N times and report how often each check passed

Writes results.json and, per run, Orca's log, both accessibility trees read by a fresh client with the address field open,
the objects reported gone (defunct.out) and a screenshot after each check to --out.`;

const STEP_MS = 6_000;
const TAB_MS = 1_000;
const TAB_PRESSES = 10;
const QUIET_MS = 700;
const START_MS = 90_000;
const BUTTONS = /^(Menu|Clear unpinned tabs|Hide Tabs|Close Tab and Go Back|Go Back|Go Forward|Refresh|Bookmarks|Extensions)\b/;
const HEADING = { label: /Harbor (timetable|closures)/, role: /\bheading\b/i };
const ADDRESS = { label: /Search or enter address/, role: /\b(entry|text|edit)\b/i };

export const CHECKS = {
  "page-heading": HEADING,
  "page-link": { label: /Read the (tide|ferry) notes/, role: /\blink\b/i },
  "address-field": ADDRESS,
  "address-again": ADDRESS,
  "toolbar-tab": { label: BUTTONS, role: /\bbutton\b/i },
  "new-page": HEADING,
  "toolbar-button": { label: /^Hide Tabs\b/, role: /\bbutton\b/i },
};

const css = (color) => `rgb(${color.join(",")})`;
export const FIXTURE_TITLE = "Orca fixture";
export const FIXTURE = `<!doctype html><html lang="en"><head><meta charset="utf-8"><title>${FIXTURE_TITLE}</title><style>
html, body { margin: 0; height: 100%; overflow: hidden; background: ${css(PAGE_COLOR)}; font: 14px sans-serif; }
input { position: fixed; left: ${FIELD_BOX.x}px; top: ${FIELD_BOX.y}px; width: ${FIELD_BOX.width}px; height: ${FIELD_BOX.height}px; box-sizing: border-box; padding: 0; border: 0; outline: none; background: ${css(FIELD_COLOR)}; }
main { position: fixed; left: 40px; top: 160px; } h1, h2 { font-size: 14px; }
</style></head><body><main><h1>Harbor timetable</h1><p><a href="#tide">Read the tide notes</a></p>
<h2>Harbor closures</h2><p><a href="#ferry">Read the ferry notes</a></p></main><input aria-label="Ferry number"><script>
const report = (params) => fetch("/event?" + new URLSearchParams(params), { cache: "no-store" }).catch(() => {});
const layout = () => report({ type: "ready", width: innerWidth, height: innerHeight, scale: devicePixelRatio });
addEventListener("click", () => report({ type: "click" }));
addEventListener("load", () => requestAnimationFrame(() => requestAnimationFrame(layout)));
addEventListener("resize", layout);
</script></body></html>`;

export function parseArgs(argv) {
  const options = { app: null, pkg: null, out: null, orders: [], repeat: 1, noSandbox: false };
  for (let i = 0; i < argv.length; i += 1) {
    const flag = argv[i];
    const value = () => {
      const next = argv[(i += 1)];
      if (next === undefined || next.startsWith("--")) throw new Error(`${flag} needs a value`);
      return next;
    };
    if (flag === "--app") options.app = resolve(value());
    else if (flag === "--package") options.pkg = resolve(value());
    else if (flag === "--out") options.out = resolve(value());
    else if (flag === "--order") options.orders.push(value());
    else if (flag === "--repeat") options.repeat = Number(value());
    else if (flag === "--no-sandbox") options.noSandbox = true;
    else throw new Error(`unknown argument ${flag}`);
  }
  if (Boolean(options.app) === Boolean(options.pkg)) throw new Error("pass exactly one of --app and --package");
  if (!options.out) throw new Error("--out is required");
  if (!Number.isInteger(options.repeat) || options.repeat < 1 || options.repeat > 20) throw new Error("--repeat must be 1 to 20");
  if (!options.orders.length) options.orders = [...DEFAULT_ORDERS];
  for (const order of options.orders) if (!Object.hasOwn(ORDERS, order)) throw new Error(`unknown order ${order}`);
  return options;
}

export function spoken(log) {
  return [...log.matchAll(/^(?:([\d:.]+) - )?SPEECH OUTPUT: '(.*?)'?(?= (?:\{|ACSS|\[|None)|\s*$)/gm)].map(([, at = "", text]) => ({ at, text }));
}

export function heard(lines, { label, role }) {
  const at = lines.findIndex(({ text }) => label.test(text));
  return { label: at >= 0, role: at >= 0 && lines.slice(at, at + 3).some(({ text }) => role.test(text.replace(label, ""))) };
}

export function clues(log) {
  const count = (pattern) => (log.match(pattern) ?? []).length;
  return {
    severalActiveWindows: count(/These windows all claim to be active/g),
    noActiveWindow: count(/Unable to find active window/g),
    windowActivations: count(/EVENT MANAGER: window:activate/g),
    documentLoads: count(/EVENT MANAGER: document:load-complete/g),
    scripts: [...new Set([...log.matchAll(/SCRIPT MANAGER: Mapped (.*)/g)].map(([, mapped]) => mapped))],
  };
}

export function excerpt(log, limit = 70) {
  return log.split("\n").filter((line) => /SPEECH OUTPUT|FOCUS MANAGER|SCRIPT MANAGER: (Setting|Mapped)|EVENT MANAGER: (window|document|object:state-changed:(focused|active)|Ignoring)|WEB: |STRUCTURAL|KEYBOARD|Traceback|Error/.test(line)).slice(-limit).map((line) => line.slice(0, 260));
}

export function sessionEnv({ scratch, marker, base = process.env }) {
  const env = { ...base, HOME: join(scratch, "home"), XDG_RUNTIME_DIR: join(scratch, "run"), XDG_CONFIG_HOME: join(scratch, "config"), XDG_DATA_HOME: join(scratch, "share"), XDG_CACHE_HOME: join(scratch, "cache"), XDG_STATE_HOME: join(scratch, "state"), XDG_SESSION_TYPE: "x11", GSETTINGS_BACKEND: "memory", LC_ALL: "C.UTF-8", ARDIA_DATA_DIR: join(scratch, "data"), RUST_LOG: "info", [RUN_MARKER]: marker };
  for (const name of ["DISPLAY", "XAUTHORITY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DBUS_SESSION_BUS_ADDRESS", "AT_SPI_BUS_ADDRESS", "GNOME_KEYRING_CONTROL", "ARDIA_BACKGROUND", "ARDIA_LOG", "ACCESSIBILITY_ENABLED", "GNOME_ACCESSIBILITY", "QT_ACCESSIBILITY", "NO_AT_BRIDGE", "CHROME_HEADLESS", "GTK_MODULES"]) delete env[name];
  return env;
}

export function tally(runs) {
  const rows = {};
  for (const { order, ms, checks } of runs) {
    const row = (rows[order] ??= { runs: 0, seconds: [], checks: {} });
    row.runs += 1;
    row.seconds.push(Math.round(ms / 100) / 10);
    for (const id of Object.keys(CHECKS)) {
      const seen = (row.checks[id] ??= { label: 0, role: 0 });
      if (checks[id]?.label) seen.label += 1;
      if (checks[id]?.role) seen.role += 1;
    }
  }
  return rows;
}

export function runFailed({ order, checks, error }) {
  return ORDERS[order].gates && Boolean(error || Object.keys(CHECKS).some((id) => !checks[id]?.label || !checks[id]?.role));
}

const ORCA_LINE_BUFFERED = "from orca import debug\nif debug.debugFile:\n    debug.debugFile.reconfigure(line_buffering=True)\n";
const FOCUS_BUTTON = `
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi
Atspi.init()
def nodes(node, depth=0):
    yield node
    for index in range(node.get_child_count() if depth < 12 else 0):
        child = node.get_child_at_index(index)
        if child is not None:
            yield from nodes(child, depth + 1)
desktop = Atspi.get_desktop(0)
apps = [desktop.get_child_at_index(index) for index in range(desktop.get_child_count())]
for app in apps:
    if app.get_toolkit_name() == "AccessKit":
        for node in nodes(app):
            if (node.get_name() or "").startswith("Hide Tabs"):
                print("focused", node.get_component_iface().grab_focus())
`;
const DUMP_TREES = `
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi
Atspi.init()
Atspi.set_timeout(1000, 3000)
STATES = [(Atspi.StateType.ACTIVE, "active"), (Atspi.StateType.FOCUSED, "focused"), (Atspi.StateType.SHOWING, "showing"), (Atspi.StateType.DEFUNCT, "defunct")]
def walk(node, depth, left):
    if node is None or depth > 40 or left[0] <= 0:
        return
    left[0] -= 1
    try:
        held = node.get_state_set()
        shown = " ".join(name for state, name in STATES if held.contains(state))
        print("  " * depth + node.get_role_name() + " " + repr((node.get_name() or "")[:80]) + " " + shown + " " + str(node.path))
        for index in range(min(node.get_child_count(), 80)):
            walk(node.get_child_at_index(index), depth + 1, left)
    except Exception as error:
        print("  " * depth + "unreadable: " + str(error))
desktop = Atspi.get_desktop(0)
for index in range(desktop.get_child_count()):
    app = desktop.get_child_at_index(index)
    try:
        print("APPLICATION", repr(app.get_name()), "toolkit", repr(app.get_toolkit_name()), "pid", app.get_process_id())
        walk(app, 1, [400])
    except Exception as error:
        print("APPLICATION unreadable:", error)
`;

function readFrom(path, offset) {
  if (!existsSync(path)) return "";
  const fd = openSync(path, "r");
  try {
    const bytes = Buffer.alloc(Math.max(0, fstatSync(fd).size - offset));
    return bytes.toString("utf8", 0, readSync(fd, bytes, 0, bytes.length, offset));
  } finally {
    closeSync(fd);
  }
}

async function until(what, ms, probe, alive = () => {}) {
  const deadline = Date.now() + ms;
  for (;;) {
    alive();
    const found = await probe();
    if (found) return found;
    if (Date.now() > deadline) throw new Error(`timed out after ${ms / 1000} s waiting for ${what}`);
    await sleep(100);
  }
}

function startServer() {
  const events = [];
  const server = http.createServer((req, res) => {
    const url = new URL(req.url, "http://127.0.0.1");
    if (url.pathname === "/event") events.push(Object.fromEntries(url.searchParams));
    res.writeHead(url.pathname === "/page" ? 200 : 204, { "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-store" });
    res.end(url.pathname === "/page" ? FIXTURE : undefined);
  });
  return new Promise((done, fail) => server.once("error", fail).listen(0, "127.0.0.1", () => done({ url: `http://127.0.0.1:${server.address().port}/page`, of: (type) => events.filter((event) => event.type === type), close: () => { server.close(); server.closeAllConnections(); } })));
}

async function runOrder(order, { layout, out, noSandbox, onFamily }) {
  const plan = ORDERS[order];
  const began = Date.now();
  mkdirSync(out, { recursive: true });
  const scratch = mkdtempSync(join(tmpdir(), "orca-"));
  const marker = randomUUID();
  const env = sessionEnv({ scratch, marker });
  for (const name of ["HOME", "XDG_RUNTIME_DIR", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME", "ARDIA_DATA_DIR"]) mkdirSync(env[name], { mode: 0o700 });
  const run = { order, checks: {}, notes: [] };
  const orcaLog = join(out, "orca.log");
  const exits = [];
  let family = null;
  let client = null;
  let server = null;
  const start = (name, command, args, { fd3 = false, cwd } = {}) => {
    const log = openSync(join(out, `${name}.out`), "a");
    const proc = spawn(command, args, { env, cwd, detached: true, stdio: ["ignore", log, log, ...(fd3 ? ["pipe"] : [])] });
    closeSync(log);
    proc.on("error", (error) => name !== "defunct" && exits.push(`${name} didn't start: ${error.message}`));
    proc.on("exit", (code, signal) => name !== "defunct" && exits.push(`${name} exited (code=${code}, signal=${signal})`));
    if (!family && proc.pid) onFamily((family = watchProcessFamily(proc.pid, { marker })));
    let answer = "";
    proc.stdio[3]?.on("data", (chunk) => (answer += chunk));
    return () => /^(.+)\n/.exec(answer)?.[1];
  };
  const alive = () => {
    if (exits.length) throw new Error(exits.join("; "));
  };
  const wait = (what, ms, probe) => until(what, ms, probe, alive);
  const tool = (command, args, input) => spawnSync(command, args, { env, input, encoding: "utf8", timeout: 20_000 });
  const status = (method, ...value) => tool("gdbus", ["call", "--session", "--dest", "org.a11y.Bus", "--object-path", "/org/a11y/bus", "--method", `org.freedesktop.DBus.Properties.${method}`, "org.a11y.Status", "IsEnabled", ...value]);
  try {
    env.DISPLAY = `:${await wait("Xvfb", 15_000, start("xvfb", "Xvfb", ["-displayfd", "3", "-screen", "0", `${XVFB_SCREEN.width}x${XVFB_SCREEN.height}x24`, "-nolisten", "tcp", "-noreset"], { fd3: true }))}`;
    env.DBUS_SESSION_BUS_ADDRESS = await wait("the D-Bus session", 10_000, start("dbus", "dbus-daemon", ["--session", "--nofork", "--print-address=3"], { fd3: true }));
    start("openbox", "openbox", ["--sm-disable"]);
    await wait("openbox", 10_000, () => /window id/.test(tool("xprop", ["-root", "_NET_SUPPORTING_WM_CHECK"]).stdout ?? ""));
    const keyring = tool("gnome-keyring-daemon", ["--unlock", "--components=secrets"], randomBytes(16).toString("hex"));
    if (keyring.status !== 0) run.notes.push(`the keyring didn't unlock: ${keyring.error?.message ?? keyring.stderr}`);
    if (plan.enabled || plan.forced) status("Set", "<true>");
    run.notes.push(`accessibility before either started: ${status("Get").stdout?.trim() || "no answer"}`);

    const bus = /'(.+)'/.exec(tool("gdbus", ["call", "--session", "--dest", "org.a11y.Bus", "--object-path", "/org/a11y/bus", "--method", "org.a11y.Bus.GetAddress"]).stdout ?? "")?.[1];
    if (bus) start("defunct", "dbus-monitor", ["--address", bus, "type='signal',interface='org.a11y.atspi.Event.Object',member='StateChanged',arg0='defunct'"]);

    const display = { DISPLAY: env.DISPLAY };
    const said = (offset) => spoken(readFrom(orcaLog, offset));
    const mark = () => (existsSync(orcaLog) ? sizeOf(orcaLog) : 0);
    const shoot = (name) => {
      const image = captureX11Frame(display, join(scratch, "frame.ppm"));
      writeFileSync(join(out, `${name}.png`), encodePng(image));
      return image;
    };
    const settle = async () => {
      let size = -1;
      let since = Date.now();
      const deadline = Date.now() + 15_000;
      while (Date.now() - since < QUIET_MS && Date.now() < deadline) {
        alive();
        if (mark() !== size) [size, since] = [mark(), Date.now()];
        await sleep(50);
      }
    };
    const startOrca = async () => {
      mkdirSync(join(env.XDG_DATA_HOME, "orca"), { recursive: true });
      writeFileSync(join(env.XDG_DATA_HOME, "orca/orca-customizations.py"), ORCA_LINE_BUFFERED);
      start("orca", "orca", [`--debug-file=${orcaLog}`]);
      await wait("Orca to say it is on", 40_000, () => said(0).some(({ text }) => /Screen reader on/.test(text)));
    };
    const startArdia = async () => {
      seedSession(env.ARDIA_DATA_DIR);
      writeFileSync(join(env.ARDIA_DATA_DIR, "telemetry.json"), JSON.stringify({ sharing: false, installId: null, decidedAt: 1, askDoneAt: 1 }));
      start("ardia", layout.launcher, ["--no-onboarding", "--ozone-platform=x11", ...(noSandbox ? ["--no-sandbox"] : []), ...(plan.forced ? ["--force-renderer-accessibility"] : [])], { cwd: layout.runtime });
      client = await wait("Ardia's control socket", START_MS, () => tryConnectUnix(join(env.ARDIA_DATA_DIR, SOCKET_NAME)).catch(() => null));
      let id = 0;
      const call = (method, params = {}) => client.request((id += 1), method, params);
      const early = (method, params) => call(method, params).catch((error) => (isTransientStartupTimeout(error) ? null : Promise.reject(error)));
      run.version = (await wait("hello", 30_000, () => early("hello", { protocol: CONTROL_PROTOCOL }))).version;
      await wait("a window", 30_000, async () => statusReady(await early("status")));
      return call;
    };
    const openPage = async (call) => {
      const clicks = server.of("click").length;
      const { tab } = await call("new_tab", { url: server.url });
      await wait("the page to load", 30_000, async () => (await call("list_tabs")).some((row) => row.id === tab && row.title === FIXTURE_TITLE && !row.loading));
      const frame = await wait("the page on screen", 30_000, () => {
        const viewport = latestViewport(server.of("ready"));
        const found = viewport && findPage(captureX11Frame(display, join(scratch, "frame.ppm")), viewport);
        return found?.ok ? found : null;
      });
      if (existsSync(orcaLog)) await settle();
      clickX11(display, pagePressAway(frame.page), 1);
      await wait("the page to take a click", 10_000, () => server.of("click").length > clicks);
      return frame.page;
    };
    const check = async (id, act, ms = STEP_MS) => {
      await settle();
      const from = mark();
      const started = Date.now();
      let result = heard([], CHECKS[id]);
      await act(async (budget) => {
        const deadline = Date.now() + (budget ?? ms);
        while (!(result.label && result.role) && Date.now() < deadline) {
          alive();
          await sleep(100);
          result = heard(said(from), CHECKS[id]);
        }
        return result.label && result.role;
      });
      run.checks[id] = { ...result, ms: Date.now() - started, said: said(from).slice(0, 60) };
      if (!result.label || !result.role) run.checks[id].log = excerpt(readFrom(orcaLog, from));
      shoot(id);
    };
    const press = (chord) => async (listen) => {
      keysX11(display, chord);
      await listen();
    };

    server = await startServer();
    let call;
    let page;
    if (plan.orcaFirst) {
      await startOrca();
      call = await startArdia();
      const from = mark();
      page = await openPage(call);
      await settle();
      run.notes.push(`said while the page opened: ${JSON.stringify(said(from).map(({ text }) => text))}`);
    } else {
      call = await startArdia();
      page = await openPage(call);
      await startOrca();
      await settle();
      run.notes.push(`said as Orca started: ${JSON.stringify(said(0).map(({ text }) => text))}`);
    }
    run.notes.push(`accessibility once both ran: ${status("Get").stdout?.trim() || "no answer"}`);
    await check("page-heading", press("h"));
    await check("page-link", press("k"));
    await check("address-field", press("ctrl+l"));
    keysX11(display, "Escape");
    await check("address-again", press("ctrl+l"));
    keysX11(display, "Escape");
    await settle();
    const clickSidebar = () => clickX11(display, { x: page.x - 96, y: page.y + page.height - 200 }, 1);
    clickSidebar();
    await check("toolbar-tab", async (listen) => {
      for (let presses = 0; presses < TAB_PRESSES; presses += 1) {
        keysX11(display, "Tab");
        if (await listen(TAB_MS)) return;
      }
    });
    await openPage(call);
    await check("new-page", press("h"));
    clickSidebar();
    await check("toolbar-button", async (listen) => {
      const asked = tool("python3", ["-I", "-c", FOCUS_BUTTON]);
      run.notes.push(`asked for focus on Hide Tabs: ${(asked.stdout || asked.stderr || "no button found").trim().slice(-300)}`);
      await listen();
    });
    run.clues = clues(readFrom(orcaLog, 0));
    keysX11(display, "ctrl+l");
    await settle();
    writeFileSync(join(out, "trees.txt"), tool("python3", ["-I", "-c", DUMP_TREES]).stdout ?? "");
  } catch (error) {
    run.error = error.message;
    run.log = excerpt(readFrom(orcaLog, 0));
    if (env.DISPLAY) writeFileSync(join(out, "trees.txt"), tool("python3", ["-I", "-c", DUMP_TREES]).stdout ?? "");
  } finally {
    client?.close();
    server?.close();
    await family?.stop();
    rmSync(scratch, { recursive: true, force: true });
  }
  run.ms = Date.now() - began;
  return run;
}

function sizeOf(path) {
  const fd = openSync(path, "r");
  try {
    return fstatSync(fd).size;
  } finally {
    closeSync(fd);
  }
}

function print(run) {
  const gates = ORDERS[run.order].gates;
  console.log(`\n== ${run.order}, ${(run.ms / 1000).toFixed(1)} s, Ardia ${run.version ?? "not started"}${ORDERS[run.order].forced ? " (diagnosis with pages forced on, never a pass)" : ""}`);
  if (run.error) console.log(`${gates ? "FAIL" : "INFO"}  ${run.error}`);
  for (const [id, result] of Object.entries(run.checks)) {
    const ok = result.label && result.role;
    console.log(`${ok ? "PASS" : gates ? "FAIL" : "INFO"}  ${id}: name ${result.label ? "said" : "missing"}, role ${result.role ? "said" : "missing"}, ${result.ms} ms`);
    for (const { at, text } of result.said.slice(0, 12)) console.log(`        ${at} '${text.slice(0, 160)}'`);
    for (const line of result.log ?? []) console.log(`      | ${line}`);
  }
  for (const note of run.notes) console.log(`NOTE  ${note.slice(0, 1200)}`);
  if (run.clues) console.log(`NOTE  ${JSON.stringify(run.clues)}`);
  for (const line of run.log ?? []) console.log(`      | ${line}`);
}

async function main(options) {
  mkdirSync(options.out, { recursive: true });
  const scratch = mkdtempSync(join(tmpdir(), "orca-package-"));
  let family = null;
  const stop = (signal) => (family?.stop() ?? Promise.resolve()).finally(() => process.exit(signal === "SIGINT" ? 130 : 143));
  process.once("SIGTERM", stop);
  process.once("SIGINT", stop);
  try {
    const layout = options.pkg ? unpackPackage(options.pkg, scratch) : resolveAppLayout(options.app);
    checkLayout(layout);
    const manifest = join(layout.runtime, "manifest.json");
    const engine = existsSync(manifest) ? JSON.parse(readFileSync(manifest, "utf8")).engine_key : null;
    const runs = [];
    for (let round = 1; round <= options.repeat; round += 1) {
      for (const order of options.orders) {
        const run = await runOrder(order, { layout, out: join(options.out, `${order}-${round}`), noSandbox: options.noSandbox, onFamily: (started) => (family = started) });
        runs.push(run);
        print(run);
      }
    }
    const totals = tally(runs);
    writeFileSync(join(options.out, "results.json"), JSON.stringify({ engine, totals, runs }, null, 2) + "\n");
    console.log(`\nengine ${engine ?? "unknown"}`);
    for (const [order, row] of Object.entries(totals)) {
      console.log(`${order}: ${Object.entries(row.checks).map(([id, seen]) => `${id} name ${seen.label}/${row.runs} role ${seen.role}/${row.runs}`).join(", ")}; seconds ${row.seconds.join(" ")}`);
    }
    return runs.some(runFailed) ? 1 : 0;
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  if (process.argv.includes("--help") || process.argv.includes("-h")) {
    console.log(USAGE);
  } else {
    let options;
    try {
      options = parseArgs(process.argv.slice(2));
    } catch (error) {
      console.error(`orca-check.mjs: ${error.message}\n\n${USAGE}`);
      process.exit(64);
    }
    process.exitCode = await main(options);
  }
}
