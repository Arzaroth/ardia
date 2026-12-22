#!/usr/bin/env node
import { spawn, spawnSync } from "node:child_process";
import { randomBytes, randomUUID } from "node:crypto";
import { closeSync, existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import http from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { pathToFileURL } from "node:url";
import { COMMAND_BAR_MIN_POINTS, CONTROL_PROTOCOL, FIELD_BOX, FIELD_COLOR, PAGE_COLOR, RUN_MARKER, SOCKET_NAME, XVFB_SCREEN, captureX11Frame, checkLayout, clickX11, coveredPagePixels, encodePng, findPage, isTransientStartupTimeout, keysX11, latestViewport, pagePressAway, resolveAppLayout, seedSession, statusReady, tryConnectUnix, unpackPackage, watchProcessFamily } from "./smoke-gpui.mjs";

const USAGE = `usage: node scripts/linux/orca-check.mjs (--app DIR | --package FILE) --out DIR [--order NAME]... [--no-sandbox]

Runs the real Orca screen reader against a packaged Ardia on X11 and checks what Orca says, read from its debug log. Each
check wants the name and the role, on lines written after its action. Needs orca, openbox, at-spi2-core, xvfb, x11-utils,
gnome-keyring, libxtst6 and gdbus. Orca allows one copy per user, so the orders run in turn, each in its own session:
orca-first, ardia-first (accessibility is off until Orca starts) and ardia-first-enabled.

A check with an open issue is reported as GAP and doesn't fail the run. Writes results.json and, per order, Orca's log and
a screenshot after each check to --out.`;

const LATE_PAGES = { "page-heading": 13606, "page-link": 13606, "new-page": 13606 };
export const ORDERS = {
  "orca-first": { gaps: { "toolbar-tab": 13607 } },
  "ardia-first": { gaps: { "toolbar-tab": 13607, ...LATE_PAGES } },
  "ardia-first-enabled": { gaps: { "toolbar-tab": 13607 }, enabled: true },
};
const HEADING = { label: /Harbor (timetable|closures)/, role: /\bheading\b/i };
const ADDRESS = { label: /Search or enter address/, role: /\bentry\b/i };
const POPOVER = { label: /Search Tabs/, role: /\bentry\b/i };
export const CHECKS = {
  "page-heading": HEADING,
  "page-link": { label: /Read the (tide|ferry) notes/, role: /\blink\b/i },
  "address-field": ADDRESS,
  "address-again": ADDRESS,
  popover: POPOVER,
  "popover-again": POPOVER,
  "toolbar-tab": { label: /^(Menu|Clear unpinned tabs|Hide Tabs|Close Tab and Go Back|Go Back|Go Forward|Refresh|Bookmarks|Extensions)\b/, role: /\bbutton\b/i },
  "new-page": HEADING,
  "toolbar-button": { label: /^Hide Tabs\b/, role: /\bbutton\b/i },
};

const STEP_MS = 6_000;
const QUIET_MS = 700;
const FIXTURE_TITLE = "Orca fixture";
const css = (color) => `rgb(${color.join(",")})`;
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

const ORCA_LINE_BUFFERED = "from orca import debug\nif debug.debugFile:\n    debug.debugFile.reconfigure(line_buffering=True)\n";
const FOCUS_BUTTON = `
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi
def focus(node, depth=0):
    if (node.get_name() or "").startswith("Hide Tabs"):
        node.get_component_iface().grab_focus()
    for index in range(node.get_child_count() if depth < 12 else 0):
        focus(node.get_child_at_index(index), depth + 1)
Atspi.init()
desktop = Atspi.get_desktop(0)
for index in range(desktop.get_child_count()):
    app = desktop.get_child_at_index(index)
    if app.get_toolkit_name() == "AccessKit":
        focus(app)
`;

export function parseArgs(argv) {
  const options = { app: null, pkg: null, out: null, orders: [], noSandbox: false };
  for (let i = 0; i < argv.length; i += 1) {
    const flag = argv[i];
    if (flag === "--no-sandbox") {
      options.noSandbox = true;
      continue;
    }
    const value = argv[(i += 1)];
    if (value === undefined || value.startsWith("--")) throw new Error(`${flag} needs a value`);
    if (flag === "--app") options.app = resolve(value);
    else if (flag === "--package") options.pkg = resolve(value);
    else if (flag === "--out") options.out = resolve(value);
    else if (flag === "--order" && Object.hasOwn(ORDERS, value)) options.orders.push(value);
    else throw new Error(`unknown argument ${flag} ${value}`);
  }
  if (Boolean(options.app) === Boolean(options.pkg) || !options.out) throw new Error("pass --out and exactly one of --app and --package");
  if (!options.orders.length) options.orders = Object.keys(ORDERS);
  return options;
}

export function spoken(log) {
  return [...log.matchAll(/^(?:[\d:.]+ - )?SPEECH OUTPUT: '(.*?)'?(?= (?:\{|ACSS|\[|None)|\s*$)/gm)].map(([, text]) => text);
}

export function heard(lines, { label, role }) {
  const at = lines.findIndex((text) => label.test(text));
  return { name: at >= 0, role: at >= 0 && lines.slice(at, at + 3).some((text) => role.test(text.replace(label, ""))) };
}

export function verdict(order, id, { name, role }) {
  const issue = ORDERS[order].gaps[id];
  if (name && role) return issue ? `FIXED #${issue}, remove its gap` : "PASS";
  return issue ? `GAP  #${issue}` : "FAIL";
}

export function sessionEnv({ scratch, marker, base = process.env }) {
  const env = { ...base, HOME: join(scratch, "home"), XDG_RUNTIME_DIR: join(scratch, "run"), XDG_CONFIG_HOME: join(scratch, "config"), XDG_DATA_HOME: join(scratch, "share"), XDG_CACHE_HOME: join(scratch, "cache"), XDG_STATE_HOME: join(scratch, "state"), XDG_SESSION_TYPE: "x11", GSETTINGS_BACKEND: "memory", LC_ALL: "C.UTF-8", ARDIA_DATA_DIR: join(scratch, "data"), RUST_LOG: "info", [RUN_MARKER]: marker };
  for (const name of ["DISPLAY", "XAUTHORITY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DBUS_SESSION_BUS_ADDRESS", "AT_SPI_BUS_ADDRESS", "GNOME_KEYRING_CONTROL", "ARDIA_BACKGROUND", "ARDIA_LOG", "ACCESSIBILITY_ENABLED", "GNOME_ACCESSIBILITY", "QT_ACCESSIBILITY", "NO_AT_BRIDGE", "CHROME_HEADLESS", "GTK_MODULES"]) delete env[name];
  return env;
}

function startServer() {
  const events = [];
  const server = http.createServer((req, res) => {
    const url = new URL(req.url, "http://127.0.0.1");
    if (url.pathname === "/event") events.push(Object.fromEntries(url.searchParams));
    res.writeHead(url.pathname === "/page" ? 200 : 204, { "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-store" });
    res.end(url.pathname === "/page" ? FIXTURE : undefined);
  });
  const of = (type) => events.filter((event) => event.type === type);
  return new Promise((done, fail) => server.once("error", fail).listen(0, "127.0.0.1", () => done({ url: `http://127.0.0.1:${server.address().port}/page`, of, close: () => server.close() && server.closeAllConnections() })));
}

async function runOrder(order, { layout, out, noSandbox, onFamily }) {
  mkdirSync(out, { recursive: true });
  const scratch = mkdtempSync(join(tmpdir(), "orca-"));
  const marker = randomUUID();
  const env = sessionEnv({ scratch, marker });
  for (const name of ["HOME", "XDG_RUNTIME_DIR", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME", "ARDIA_DATA_DIR"]) mkdirSync(env[name], { mode: 0o700 });
  const orcaLog = join(out, "orca.log");
  const log = () => (existsSync(orcaLog) ? readFileSync(orcaLog, "utf8") : "");
  const run = { order, checks: {} };
  const began = Date.now();
  const exits = [];
  let family = null;
  let client = null;
  let server = null;
  const start = (name, command, args, { answers = false, cwd } = {}) => {
    const output = openSync(join(out, `${name}.out`), "a");
    const proc = spawn(command, args, { env, cwd, detached: true, stdio: ["ignore", output, output, ...(answers ? ["pipe"] : [])] });
    closeSync(output);
    proc.on("error", (error) => exits.push(`${name} didn't start: ${error.message}`));
    proc.on("exit", (code, signal) => exits.push(`${name} exited (code=${code}, signal=${signal})`));
    if (!family && proc.pid) onFamily((family = watchProcessFamily(proc.pid, { marker })));
    let answer = "";
    proc.stdio[3]?.on("data", (chunk) => (answer += chunk));
    return () => /^(.+)\n/.exec(answer)?.[1];
  };
  const wait = async (what, ms, probe) => {
    for (const deadline = Date.now() + ms; ; await sleep(100)) {
      if (exits.length) throw new Error(exits.join("; "));
      const found = await probe();
      if (found) return found;
      if (Date.now() > deadline) throw new Error(`timed out after ${ms / 1000} s waiting for ${what}`);
    }
  };
  const settle = () => {
    let last = { size: -1, at: 0 };
    return wait("Orca to go quiet", 20_000, () => {
      const { length } = log();
      if (length !== last.size) last = { size: length, at: Date.now() };
      return Date.now() - last.at >= QUIET_MS;
    });
  };
  const tool = (command, args, input) => spawnSync(command, args, { env, input, encoding: "utf8", timeout: 20_000 });
  try {
    const screen = `${XVFB_SCREEN.width}x${XVFB_SCREEN.height}x24`;
    env.DISPLAY = `:${await wait("Xvfb", 15_000, start("xvfb", "Xvfb", ["-displayfd", "3", "-screen", "0", screen, "-nolisten", "tcp", "-noreset"], { answers: true }))}`;
    env.DBUS_SESSION_BUS_ADDRESS = await wait("the D-Bus session", 10_000, start("dbus", "dbus-daemon", ["--session", "--nofork", "--print-address=3"], { answers: true }));
    start("openbox", "openbox", ["--sm-disable"]);
    await wait("openbox", 10_000, () => /window id/.test(tool("xprop", ["-root", "_NET_SUPPORTING_WM_CHECK"]).stdout));
    tool("gnome-keyring-daemon", ["--unlock", "--components=secrets"], randomBytes(16).toString("hex"));
    if (ORDERS[order].enabled) tool("gdbus", ["call", "--session", "--dest", "org.a11y.Bus", "--object-path", "/org/a11y/bus", "--method", "org.freedesktop.DBus.Properties.Set", "org.a11y.Status", "IsEnabled", "<true>"]);
    const display = { DISPLAY: env.DISPLAY };
    const capture = () => captureX11Frame(display, join(scratch, "frame.ppm"));
    server = await startServer();

    const startOrca = async () => {
      mkdirSync(join(env.XDG_DATA_HOME, "orca"));
      writeFileSync(join(env.XDG_DATA_HOME, "orca/orca-customizations.py"), ORCA_LINE_BUFFERED);
      start("orca", "orca", [`--debug-file=${orcaLog}`]);
      await wait("Orca to say it is on", 40_000, () => spoken(log()).some((text) => /Screen reader on/.test(text)));
    };
    let id = 0;
    const call = (method, params = {}) => client.request((id += 1), method, params);
    const early = (method, params) => call(method, params).catch((error) => (isTransientStartupTimeout(error) ? null : Promise.reject(error)));
    const startArdia = async () => {
      seedSession(env.ARDIA_DATA_DIR);
      writeFileSync(join(env.ARDIA_DATA_DIR, "telemetry.json"), JSON.stringify({ sharing: false, installId: null, decidedAt: 1, askDoneAt: 1 }));
      start("ardia", layout.launcher, ["--no-onboarding", "--ozone-platform=x11", ...(noSandbox ? ["--no-sandbox"] : [])], { cwd: layout.runtime });
      client = await wait("Ardia's control socket", 90_000, () => tryConnectUnix(join(env.ARDIA_DATA_DIR, SOCKET_NAME)).catch(() => null));
      run.version = (await wait("hello", 30_000, () => early("hello", { protocol: CONTROL_PROTOCOL }))).version;
      await wait("a window", 30_000, async () => statusReady(await early("status")));
    };
    const openPage = async () => {
      const clicks = server.of("click").length;
      const { tab } = await call("new_tab", { url: server.url });
      await wait("the page to load", 30_000, async () => (await call("list_tabs")).some((row) => row.id === tab && row.title === FIXTURE_TITLE && !row.loading));
      const { page } = await wait("the page on screen", 30_000, () => {
        const viewport = latestViewport(server.of("ready"));
        const found = viewport && findPage(capture(), viewport);
        return found?.ok && found;
      });
      await settle();
      clickX11(display, pagePressAway(page), 1);
      await wait("the page to take a click", 10_000, () => server.of("click").length > clicks);
      return page;
    };
    const check = async (name, act, { tries = 1, ms = STEP_MS } = {}) => {
      await settle();
      const from = log().length;
      const result = () => heard(spoken(log().slice(from)), CHECKS[name]);
      const done = () => result().name && result().role;
      let attempts = 0;
      for (; attempts < tries && !done(); attempts += 1) {
        act();
        await wait(name, ms, done).catch((error) => {
          if (exits.length) throw error;
        });
      }
      const written = log().slice(from);
      run.checks[name] = { ...result(), attempts, said: spoken(written) };
      if (!done()) run.checks[name].log = written.split("\n").filter((line) => /SPEECH OUTPUT|Ignoring|claim to be active|Changing locus|Setting active|Traceback/.test(line)).slice(-40);
      writeFileSync(join(out, `${name}.png`), encodePng(capture()));
    };
    const press = (keys) => () => keysX11(display, keys);
    const pageTries = "page-heading" in ORDERS[order].gaps ? 1 : 3;
    const twice = async (page, first, second, { open, close, before = () => {} }) => {
      const shown = () => coveredPagePixels(capture(), page) >= COMMAND_BAR_MIN_POINTS;
      for (const name of [first, second]) {
        before();
        await check(name, press(open));
        if (!shown()) throw new Error(`${name}: ${open} opened nothing over the page`);
        keysX11(display, close);
        await wait(`${close} to close ${name}`, STEP_MS, () => !shown());
      }
    };

    if (order === "orca-first") await startOrca();
    await startArdia();
    const page = await openPage();
    if (order !== "orca-first") await startOrca();
    const clickSidebar = () => clickX11(display, { x: page.x - 96, y: page.y + page.height - 200 }, 1);
    await check("page-heading", press("h"), { tries: pageTries });
    await check("page-link", press("k"), { tries: pageTries });
    await twice(page, "address-field", "address-again", { open: "ctrl+l", close: "ctrl+l" });
    await twice(page, "popover", "popover-again", { open: "ctrl+shift+a", close: "Escape", before: clickSidebar });
    clickSidebar();
    await check("toolbar-tab", press("Tab"), { tries: 10, ms: 1_000 });
    await openPage();
    await check("new-page", press("h"), { tries: pageTries });
    clickSidebar();
    await check("toolbar-button", () => tool("python3", ["-I", "-c", FOCUS_BUTTON]));
  } catch (error) {
    run.error = error.message;
  } finally {
    client?.close();
    server?.close();
    await family?.stop();
    rmSync(scratch, { recursive: true, force: true });
  }
  run.seconds = Math.round((Date.now() - began) / 100) / 10;
  return run;
}

export function report({ order, version, seconds, error, checks }) {
  const lines = [`== ${order}, ${seconds} s, Ardia ${version ?? "not started"}`];
  for (const [name, result] of Object.entries(checks)) {
    lines.push(`${verdict(order, name, result)}  ${name}: name ${result.name ? "said" : "missing"}, role ${result.role ? "said" : "missing"}, ${result.attempts} tries: ${JSON.stringify(result.said.slice(0, 8)).slice(0, 300)}`);
    if (verdict(order, name, result) === "FAIL") lines.push(...result.log.map((line) => `      | ${line.slice(0, 260)}`));
  }
  if (error) lines.push(`FAIL  ${error}`);
  return lines;
}

async function main(options) {
  mkdirSync(options.out, { recursive: true });
  const scratch = mkdtempSync(join(tmpdir(), "orca-package-"));
  let family = null;
  for (const [signal, code] of [["SIGTERM", 143], ["SIGINT", 130]]) process.once(signal, () => (family?.stop() ?? Promise.resolve()).finally(() => process.exit(code)));
  try {
    const layout = options.pkg ? unpackPackage(options.pkg, scratch) : resolveAppLayout(options.app);
    checkLayout(layout);
    const runs = [];
    for (const order of options.orders) {
      runs.push(await runOrder(order, { ...options, layout, out: join(options.out, order), onFamily: (started) => (family = started) }));
      console.log(report(runs.at(-1)).join("\n"));
    }
    writeFileSync(join(options.out, "results.json"), JSON.stringify(runs, null, 2) + "\n");
    process.exitCode = runs.some((run) => report(run).some((line) => line.startsWith("FAIL"))) ? 1 : 0;
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(realpathSync(process.argv[1])).href) {
  let options = null;
  try {
    options = parseArgs(process.argv.slice(2));
  } catch (error) {
    const help = process.argv.includes("--help") || process.argv.includes("-h");
    console.log(help ? USAGE : `orca-check.mjs: ${error.message}\n\n${USAGE}`);
    process.exitCode = help ? 0 : 64;
  }
  if (options) await main(options);
}
