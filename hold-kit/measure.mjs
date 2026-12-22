import { execFileSync, spawn, spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { homedir } from "node:os";
import { join, resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { devtools, freePort, session, UBO_ID } from "../scripts/lib/instance.mjs";

const [planFile, out] = process.argv.slice(2).map((one) => resolve(one));
const plan = JSON.parse(readFileSync(planFile, "utf8"));
const os = { darwin: "mac", win32: "windows", linux: "linux" }[process.platform];
const kit = import.meta.dirname;
const work = join(homedir(), "hk");
const budgetEnds = Date.now() + plan.budget * 1000;
const from = Date.now();
mkdirSync(out, { recursive: true });
mkdirSync(work, { recursive: true });
const smoke = os === "linux" ? await import("../scripts/linux/smoke-gpui.mjs") : null;
const ADS = ["ib.adnxs.com", "static.criteo.net", "cdn.taboola.com"];
const PLAIN = "plain.example.com";
let current = null;
const server = createServer((req, res) => {
  const url = new URL(req.url, "http://127.0.0.1");
  res.setHeader("Cache-Control", "no-store");
  res.setHeader("Access-Control-Allow-Origin", "*");
  const side = /off\.example/.test(`${req.headers.host} ${req.headers.origin ?? ""} ${req.headers.referer ?? ""}`) ? "second" : "first";
  if (current && url.pathname === "/first" && side === "second") current.secondRequest ??= Date.now();
  if (current && url.pathname === "/first" && side === "first") current.request ??= Date.now();
  const host = (req.headers.host ?? "").split(":")[0];
  if (current && url.pathname === "/ad" && ADS.includes(host)) { (current.adAt ??= []).push(Date.now()); (current.adBy ??= { first: [], second: [] })[side].push(Date.now()); }
  if (current && url.pathname === "/ad" && [...ADS, PLAIN].includes(host)) current.adsThrough.push(host);
  if (current && /^\/(second|third|other|many-\d)$/.test(url.pathname)) current.others[url.pathname.slice(1)] ??= Date.now();
  if (current && url.pathname === "/paint") current.paint = Number(url.searchParams.get("at"));
  if (current && url.pathname === "/report" && side === "second") current.secondPage = JSON.parse(url.searchParams.get("seen"));
  if (current && url.pathname === "/report" && side === "first") current.page = { ...JSON.parse(url.searchParams.get("seen")), at: Date.now() };
  if (/^\/(second|third|other|many-\d)$/.test(url.pathname)) { res.setHeader("Content-Type", "text/html"); return res.end("<!doctype html><title>other</title><h1>other</h1>"); }
  if (url.pathname !== "/first") return res.end("ok");
  res.setHeader("Content-Type", "text/html");
  res.end(`<!doctype html><title>first</title><h1>first</h1><script>
new PerformanceObserver((list) => { const seen = list.getEntries().find((one) => one.name === "first-contentful-paint"); if (seen) fetch("/paint?at=" + (performance.timeOrigin + seen.startTime)); }).observe({ type: "paint", buffered: true });
const ads = ${JSON.stringify([...ADS, PLAIN])};
setInterval(() => fetch("http://ib.adnxs.com:" + location.port + "/ad", { cache: "no-store" }).catch(() => null), 100);
Promise.all(ads.map((ad) => fetch("http://" + ad + ":" + location.port + "/ad", { cache: "no-store" }).then(() => null, () => ad)))
  .then((failed) => fetch("/report?seen=" + encodeURIComponent(JSON.stringify({ began: performance.timeOrigin, languages: navigator.languages, blocked: failed.filter(Boolean) }))));
</script>`);
});
await new Promise((ready) => server.listen(0, "127.0.0.1", ready));
const address = server.address().port;
const binaryIn = (app) => os === "mac"
  ? join(app, "Contents/MacOS", execFileSync("plutil", ["-extract", "CFBundleExecutable", "raw", join(app, "Contents/Info.plist")]).toString().trim())
  : join(app, "Ardia.exe");
const copy = (source, target) => {
  rmSync(target, { recursive: true, force: true });
  if (os === "mac") execFileSync("cp", ["-cR", source, target]);
  else cpSync(source, target, { recursive: true, verbatimSymlinks: true });
};
const CLOCK = `(async () => { const n = performance.getEntriesByType("navigation")[0] ?? {}; const keys = await new Promise((r) => chrome.storage.local.get(null, (all) => r(Object.keys(all)))); return {
  began: performance.timeOrigin, html: n.responseEnd, T0: self.vAPI?.T0, ready: self.µBlock?.readyToFilter ?? null, how: self.µBlock?.supportStats?.allReadyAfter ?? null,
  version: chrome.runtime.getManifest().version, languages: navigator.languages, ui: chrome.i18n.getUILanguage(),
  lists: self.µBlock?.selectedFilterLists ?? null, saved: keys.filter((key) => /selfie/.test(key)).length, mark: keys.includes("ardiaReloadPending"), cores: navigator.hardwareConcurrency }; })()`;
const HASHES = `(async () => { const all = await new Promise((r) => chrome.storage.local.get(null, r)); const out = {}; for (const [key, value] of Object.entries(all)) if (/^cache\\/(compiled|selfie)\\//.test(key)) { const bytes = new TextEncoder().encode(typeof value === "string" ? value : JSON.stringify(value)); out[key] = bytes.length + " " + [...new Uint8Array(await crypto.subtle.digest("SHA-256", bytes))].slice(0, 6).map((b) => b.toString(16).padStart(2, "0")).join(""); } return { out, net: µBlock.supportStats, counts: Object.fromEntries(Object.entries(µBlock.availableFilterLists).filter(([, l]) => l.off !== true).map(([k, l]) => [k, l.entryCount + "/" + l.entryUsedCount])) }; })()`;
const targets = (port) => fetch(`http://127.0.0.1:${port}/json/list`, { signal: AbortSignal.timeout(5000) }).then((r) => r.json(), () => []);
const ask = async (target, expression) => {
  const page = await devtools(target, { connectTimeout: 5000 });
  try { return await page.eval(expression, { timeout: 30_000 }); } finally { page.close(); }
};
const slower = (pid, folder, factor) => {
  const on = 20, off = Math.round(on * (factor - 1));
  if (os === "windows") {
    const stop = join(work, `stop-${Date.now()}`);
    const child = spawn("powershell", ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", join(kit, "slow.ps1"), "-Folder", folder, "-On", String(on), "-Off", String(off), "-StopFile", stop], { stdio: ["ignore", "pipe", "inherit"] });
    let said = ""; child.stdout.on("data", (chunk) => (said += chunk));
    const gone = new Promise((done) => child.on("exit", done));
    return { ready: async () => { while (!existsSync(`${stop}.ready`)) await sleep(20); }, stop: async () => { writeFileSync(stop, ""); await gone; return said.trim(); } };
  }
  const child = spawn(join(work, "slow"), [String(pid), String(on), String(off)], { stdio: "inherit" });
  const gone = new Promise((done) => child.on("exit", done));
  return { ready: async () => {}, stop: async () => { child.kill("SIGTERM"); await gone; return ""; } };
};
const WORKLOAD = "let t=process.hrtime.bigint(),x=0;for(let i=0;i<6e8;i++)x=(x*31+i)|0;console.log(Number(process.hrtime.bigint()-t)/1e6|0)";
const benchmark = async (factor) => {
  if (factor > 1 && os === "windows") {
    const folder = join(work, "bench"); mkdirSync(folder, { recursive: true }); cpSync(process.execPath, join(folder, "node.exe"));
    const brake = slower(0, folder, factor); await brake.ready();
    const said = spawnSync(join(folder, "node.exe"), ["-e", WORKLOAD], { encoding: "utf8" }).stdout; await brake.stop(); return Number(said);
  }
  const child = spawn(process.execPath, ["-e", WORKLOAD], { stdio: ["ignore", "pipe", "inherit"] });
  let said = ""; child.stdout.on("data", (chunk) => (said += chunk));
  const slow = factor > 1 ? slower(child.pid, "", factor) : null;
  await new Promise((done) => child.on("exit", done));
  await slow?.stop();
  return Number(said);
};
const endFamily = (app) => {
  if (os === "windows") spawnSync("powershell", ["-NoProfile", "-Command", `Get-Process | Where-Object { $_.Path -and $_.Path.StartsWith('${app}') } | Stop-Process -Force`]);
  else spawnSync("pkill", ["-9", "-f", app]);
};
async function launch({ name, app: appName, data, page = true, slow = 1, languages = null, use = false, limit = 60, blind = 0, two = false, bare = false, draw = false, more = false, many = 0 }) {
  const app = resolve(plan.apps[appName]);
  mkdirSync(data, { recursive: true, mode: 0o700 });
  const at = (path) => `http://127.0.0.1:${address}/${path}`;
  const tabs = page ? [{ id: "t1", url: at("first") }, ...(two ? [{ id: "tw", url: at("first").replace("127.0.0.1", "off.example.com"), windowId: "w2" }] : []), ...(more ? [{ id: "t2", url: at("second") }, { id: "t3", url: at("third") }, { id: "t4", url: at("other"), windowId: "w2" }] : []), ...Array.from({ length: many }, (_, i) => ({ id: `m${i}`, url: at(`many-${i}`) }))] : [];
  writeFileSync(join(data, "session.json"), JSON.stringify(session({ tabs, ...(two ? { profiles: ["Personal", "Work"] } : {}), windows: two ? [{}, { profileId: "work" }] : more ? [{}, {}] : [{}], settings: { defaultProfileId: "default", onboardingCompleted: true, cliControl: true, restoreSession: true, warnBeforeQuitting: false, warnBeforeClosingWindow: false, warnBeforeClosingLastTab: false } })));
  if (languages) {
    const folder = join(data, "Chromium", "Default");
    mkdirSync(folder, { recursive: true });
    writeFileSync(join(folder, "Preferences"), JSON.stringify({ intl: { accept_languages: languages, selected_languages: languages } }));
  }
  const port = await freePort();
  const env = { ...process.env, ARDIA_BACKGROUND: "1", ARDIA_DATA_DIR: data, ARDIA_LOG: "info,ardia_app=debug", ARDIA_REMOTE_DEBUGGING_PORT: String(port), ...(draw ? { LP_NUM_THREADS: "1" } : {}) };
  let [command, args, cwd, launchEnv] = [null, ["--no-onboarding"], undefined, env];
  if (os === "linux") {
    const layout = smoke.resolveAppLayout(app);
    const home = join(data, "home"); mkdirSync(home, { recursive: true });
    const made = smoke.displayLaunch({ noSandbox: true, remoteDebuggingPort: port }, layout.launcher, { ...env, HOME: home });
    [command, args, cwd, launchEnv] = [made.command, made.args, layout.runtime, made.env];
  } else command = binaryIn(app);
  const seen = current = { adsThrough: [], request: null, page: null, others: {}, paint: null };
  let log = "", exit = null;
  const early = slow > 1 && os === "windows" ? slower(0, app, slow) : null;
  await early?.ready();
  const t0 = Date.now();
  const child = spawn(command, args, { cwd, env: launchEnv, detached: os !== "windows", stdio: ["ignore", "pipe", "pipe"] });
  child.on("exit", (code, signal) => (exit = `${code ?? signal}`));
  const lines = [];
  for (const stream of [child.stdout, child.stderr]) stream.setEncoding("utf8").on("data", (chunk) => {
    log += chunk;
    for (const line of chunk.split("\n")) if (/navigation hold|navigations? for block|\[blocker\]/.test(line)) lines.push([Date.now() - t0, line.trim()]);
  });
  const brake = early ?? (slow > 1 ? slower(child.pid, app, slow) : null);
  let clock = null, problem = null;
  const ends = t0 + limit * 1000;
  if (blind) await sleep(blind);
  else try {
    while (page && (!seen.page || (two && !seen.secondPage))) {
      if (exit) throw new Error(`Ardia ended (${exit})`);
      if (Date.now() > ends) throw new Error("the page never reported");
      await sleep(50);
    }
    if (!page) await sleep(13_000);
    while (!bare && !clock?.how) {
      if (exit) throw new Error(`Ardia ended (${exit})`);
      if (Date.now() > ends) throw new Error(`uBlock Origin never got ready (${JSON.stringify(clock)?.slice(0, 300)})`);
      const background = (await targets(port)).find((one) => one.type === "background_page" && one.url.includes(UBO_ID));
      if (background) clock = await ask(background, CLOCK).catch(() => null);
      if (!clock?.how) await sleep(300);
    }
    if (two) for (;;) {
      const found = [];
      for (const target of (await targets(port)).filter((one) => one.type === "background_page" && one.url.includes(UBO_ID))) { const one = await ask(target, `(async () => ({ T0: vAPI.T0, how: µBlock.supportStats.allReadyAfter, second: (await new Promise((r) => chrome.tabs.query({}, r))).some((tab) => /off\\.example/.test(tab.url || tab.pendingUrl || "")) }))()`).catch(() => null); if (one && parseInt(one.how, 10)) found.push({ second: one.second, code: one.T0 - t0, ready: one.T0 - t0 + parseInt(one.how, 10) }); }
      if (found.length === 2) { seen.both = found; break; }
      if (Date.now() > ends) throw new Error(`only ${found.length} profiles got ready`);
      await sleep(300);
    }
    const said = await brake?.stop();
    if (said) lines.push([Date.now() - t0, said]);
    if (use) {
      for (const till = Date.now() + 60_000; Date.now() < till; await sleep(500)) {
        const background = (await targets(port)).find((one) => one.type === "background_page" && one.url.includes(UBO_ID));
        const now = background ? await ask(background, CLOCK).catch(() => null) : null;
        if (now) clock = { ...clock, saved: now.saved };
        if (now?.saved >= 3) break;
      }
      await sleep(20_000);
      const background = (await targets(port)).find((one) => one.type === "background_page" && one.url.includes(UBO_ID));
      const hashes = background ? await ask(background, HASHES).catch((error) => ({ error: error.message })) : null;
      writeFileSync(join(out, `${name}-hashes.json`), JSON.stringify(hashes, null, 1));
      console.log(`HASHES ${name} ${JSON.stringify(hashes)}`);
    }
  } catch (error) { problem = error.message; await brake?.stop(); }
  const version = await fetch(`http://127.0.0.1:${port}/json/version`).then((r) => r.json(), () => null);
  if (version) await devtools({ url: "browser", webSocketDebuggerUrl: version.webSocketDebuggerUrl }).then((browser) => browser.send("Browser.close", {}, { timeout: 5000 })).catch(() => {});
  for (let i = 0; i < 60 && !exit; i += 1) await sleep(250);
  const others = Object.fromEntries(Object.entries(seen.others).map(([path, when]) => [path, when - t0]));
  const quitAt = Date.now() - t0;
  const quit = exit ?? "had to be ended";
  endFamily(os === "linux" ? data : app);
  current = null;
  writeFileSync(join(out, `${name}.log`), log);
  const ms = (time) => time == null ? null : Math.round(time - t0);
  const ready = clock?.how ? clock.T0 + parseInt(clock.how, 10) : null;
  const ended = lines.find(([, line]) => /ended before it was ready/.test(line));
  const holdMs = Number(/(?:after|ready) (\d+) ms/.exec(lines.map(([, line]) => line).find((line) => /navigation hold|navigations for/.test(line)) ?? "")?.[1] ?? NaN);
  const pair = two ? [false, true].map((second) => { const one = seen.both?.find((x) => x.second === second); const ads = (seen.adBy?.[second ? "second" : "first"] ?? []).map((when) => when - t0).filter((when) => when < quitAt); return { profile: second ? "second" : "first", code: one?.code, ready: one?.ready, letGo: ms(second ? seen.secondRequest : seen.request), ads: ads.length, adsBeforeReady: ads.filter((when) => !one || when < one.ready).length }; }) : null;
  const holds = lines.map(([when, line]) => [when, /(?:after|ready) (\d+) ms/.exec(line)?.[1]]).filter(([, n]) => n).map(([when, n]) => when - Number(n));
  if (two) console.log(`PAIR ${name} holds began ${holds} ${JSON.stringify(pair)} ${problem ?? ""}`);
  const row = { name, os, pair, holds, app: appName, slow, page, problem, quit, pageAsked: ms(seen.page?.began), pageLoaded: ms(seen.request), waited: seen.page ? Math.round(seen.request - seen.page.began) : null,
    drawn: ms(seen.paint), others, draw, began: ms(clock?.began), code: ms(clock?.T0), ready: ms(ready), how: clock?.how ?? null, timedOut: !!ended, holdMs: Number.isNaN(holdMs) ? null : holdMs,
    quitAt, adAt: (seen.adAt ?? []).map(ms), unblocked: (seen.adAt ?? []).filter((when) => when - t0 < quitAt).length, adsThrough: seen.adsThrough.filter((host) => host !== PLAIN), plainThrough: seen.adsThrough.includes(PLAIN), bare, adsBlocked: seen.page?.blocked ?? null, languages: clock?.languages, ui: clock?.ui, build: clock?.version, lists: clock?.lists?.length ?? null, saved: clock?.saved, mark: clock?.mark, cores: clock?.cores, lines };
  writeFileSync(join(out, `${name}.json`), JSON.stringify(row, null, 1));
  console.log(`ROW ${JSON.stringify({ ...row, lines: lines.map(([at, line]) => `${at}: ${line.replace(/^.*?\] /, "").slice(0, 190)}`) })}`);
  return row;
}
const rows = [];
const speeds = [...new Set([1, ...plan.runs.map((one) => one.slow ?? 1)])].sort((a, b) => a - b);
for (const speed of speeds) console.log(`BENCH ${speed}x: ${await benchmark(speed)} ms`);
for (const base of plan.bases) {
  const data = join(work, `b-${base.id}`);
  if (base.from) copy(join(work, `b-${base.from}`), data);
  if (base.blind) { await launch({ name: `base-${base.id}`, app: base.app, data, blind: base.blind }); base.ok = existsSync(data); continue; }
  const row = await launch({ name: `base-${base.id}`, app: base.app, data, use: true, limit: 120, two: base.two === true });
  if (plan.look) console.log(execFileSync("find", [data, "-maxdepth", "3"]).toString().split("\n").slice(0, 40).join("\n"));
  base.ok = !row.problem && row.saved >= 3;
  const again = await launch({ name: `base-${base.id}-again`, app: base.app, data, use: true, limit: 120, two: base.two === true });
  console.log(`RESULT base ${base.id}: the next start ${/selfie/.test(again.how ?? "") ? "uses its saved engine" : "WRONG, compiles again"} (${again.how})`);
}
if (!plan.bases.some((one) => one.ok)) { console.log("RESULT stopped: no profile could be made"); process.exit(1); }
const spread = (values) => { const v = values.filter((x) => x != null).sort((a, b) => a - b); return v.length ? `n ${v.length}, median ${v[v.length >> 1]}, from ${v[0]} to ${v.at(-1)}, all ${v.join(" ")}` : "none"; };
for (const one of plan.normal ?? []) {
  const done = [];
  for (let n = 1; n <= one.times; n += 1) { const data = join(work, "d"); rmSync(data, { recursive: true, force: true, maxRetries: 10, retryDelay: 500 }); copy(join(work, `b-${one.base}`), data); done.push(await launch({ name: `normal-${one.id}-${n}`, app: one.app, data })); }
  console.log(`NORMAL ${one.id} drawn after app start: ${spread(done.map((row) => row.drawn))}`);
  console.log(`NORMAL ${one.id} page let go after app start: ${spread(done.map((row) => row.pageLoaded))}`);
}
for (let round = 1; round <= plan.rounds; round += 1) for (const run of plan.runs.map((_, i) => plan.runs[(i * 5 + round) % plan.runs.length])) {
  const name = `${run.id}-${run.slow ?? 1}x-${round}`;
  if (run.rounds && round > run.rounds) continue;
  if (Date.now() > budgetEnds) { console.log(`SKIPPED ${name}: no time left`); continue; }
  const data = join(work, "d");
  rmSync(data, { recursive: true, force: true, maxRetries: 10, retryDelay: 500 });
  if (run.base) {
    if (!plan.bases.find((one) => one.id === run.base).ok) { console.log(`SKIPPED ${name}: its first profile was never saved`); continue; }
    copy(join(work, `b-${run.base}`), data);
  }
  rows.push(await launch({ ...run, name, data }));
}
console.log("\nTABLE run | page asked | uBO page begins | uBO code | uBO ready | page let go | open before ready | waited ms | timed out | ads before quit | ads through of 3 | plain request | drawn after app start | other tabs | how");
for (const row of rows) console.log(`TABLE ${row.name} | ${row.pageAsked} | ${row.began} | ${row.code} | ${row.ready} | ${row.pageLoaded} | ${row.ready && row.pageLoaded ? Math.max(0, row.ready - row.pageLoaded) : null} | ${row.waited} | ${row.timedOut ? "TIMED OUT" : "no"} | ${row.unblocked} | ${row.page ? row.adsThrough.length : "-"} | ${row.plainThrough} | ${row.drawn} | ${JSON.stringify(row.others)} | ${row.how} ${row.problem ?? ""}`);
for (const id of [...new Set(rows.map((row) => row.name.replace(/-\d+$/, "")))]) { const all = rows.filter((row) => row.name.replace(/-\d+$/, "") === id); console.log(`CASE ${id}: unprotected ${all.filter((row) => row.unblocked > 0).length} of ${all.length}, timed out ${all.filter((row) => row.timedOut).length}, never loaded ${all.filter((row) => row.pageLoaded == null).length}, ready from hold ${all.map((row) => row.ready && row.holds?.length ? Math.round(row.ready - row.holds[0]) : "?").join(" ")}, open before ready ${all.map((row) => row.ready && row.pageLoaded ? Math.max(0, row.ready - row.pageLoaded) : "?").join(" ")}, ads before quit ${all.map((row) => row.unblocked).join(" ")}`); }
console.log(`RESULT ${rows.length} launches in ${Math.round((Date.now() - from) / 1000)} s, ${rows.filter((row) => row.problem).length} with a problem, ${rows.filter((row) => row.timedOut).length} timed out`);
writeFileSync(join(out, "rows.json"), JSON.stringify(rows, null, 1));
process.exit(0);
