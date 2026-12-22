import { spawn, spawnSync } from "node:child_process";
import { cpSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { homedir } from "node:os";
import { join, resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { devtools, freePort, session, UBO_ID } from "../scripts/lib/instance.mjs";
import * as smoke from "../scripts/linux/smoke-gpui.mjs";
const [apps, out] = process.argv.slice(2).map((one) => resolve(one));
mkdirSync(out, { recursive: true });
const work = join(homedir(), "hk");
const HOSTS = ["ib.adnxs.com", "own.example.com", "late.example.com", "extra.example.com", "plain.example.com"];
let seen = null;
const server = createServer((req, res) => {
  const url = new URL(req.url, "http://127.0.0.1"), host = (req.headers.host ?? "").split(":")[0];
  res.setHeader("Cache-Control", "no-store"); res.setHeader("Access-Control-Allow-Origin", "*");
  if (url.pathname === "/mylist.txt") { if (seen) seen.fetched += 1; res.setHeader("Content-Type", "text/plain"); return res.end("! Title: Mine\n||extra.example.com^\n"); }
  if (url.pathname === "/report") { if (seen) (seen.pages[url.searchParams.get("page")] ??= []).push({ ...JSON.parse(url.searchParams.get("seen")), at: Date.now() }); return res.end("ok"); }
  if (seen && url.pathname === "/ad" && host !== "plain.example.com") { seen.hits[host] = (seen.hits[host] ?? 0) + 1; if (host === "ib.adnxs.com") { seen.adAt.push(Date.now()); const from = /off\.example/.test(req.headers.origin ?? req.headers.referer ?? "") ? "offpage" : "first"; (seen.adBy ??= {})[from] = [...(seen.adBy[from] ?? []), Date.now()]; } }
  if (seen && url.pathname === "/ping") { seen.pings.push(Date.now()); return res.end("ok"); }
  if (seen && url.pathname === "/first") seen.loads.push(Date.now());
  if (/^\/many/.test(url.pathname)) { seen?.many.push(url.pathname); return res.end("<!doctype html><title>many</title>many"); }
  if (!/^\/(first|offpage)$/.test(url.pathname)) return res.end("ok");
  if (seen) seen.asked[url.pathname] ??= Date.now();
  res.setHeader("Content-Type", "text/html");
  res.end(`<!doctype html><title>page</title><h1>page</h1><div class="hk-box">box</div><script>self.hkRedir = "none"; self.hkFail = () => { self.hkRedir = "blocked"; }; self.hkLoad = () => { self.hkRedir = "replaced"; };</script><script src="http://redir.example.com:${port}/x.js" onload="hkLoad()" onerror="hkFail()"></script><script>
if (/^\\/(first|offpage)$/.test(location.pathname)) { setInterval(() => fetch("/ping", { cache: "no-store" }).catch(() => null), 100); setInterval(() => fetch("http://ib.adnxs.com:" + location.port + "/ad", { cache: "no-store" }).catch(() => null), 100); }
Promise.all(${JSON.stringify(HOSTS)}.map((ad) => fetch("http://" + ad + ":" + location.port + "/ad", { cache: "no-store" }).then(() => ad, () => null)))
  .then((through) => fetch("/report?page=${url.pathname.slice(1)}&seen=" + encodeURIComponent(JSON.stringify({ through: through.filter(Boolean), mark: self.hkMark ?? null, box: getComputedStyle(document.querySelector(".hk-box")).display, redir: self.hkRedir, fresh: self.hkNew ?? null }))));
</script>`);
});
await new Promise((ready) => server.listen(0, "127.0.0.1", ready));
const port = server.address().port, at = (path, host = "127.0.0.1") => `http://${host}:${port}/${path}`;
const targets = (cdp) => fetch(`http://127.0.0.1:${cdp}/json/list`, { signal: AbortSignal.timeout(4000) }).then((r) => r.json(), () => []);
const background = async (cdp) => (await targets(cdp)).find((one) => one.type === "background_page" && one.url.includes(UBO_ID));
const ask = async (cdp, expression) => { const target = await background(cdp); if (!target) return null; const page = await devtools(target, { connectTimeout: 4000 }); try { return await page.eval(expression, { timeout: 60_000 }); } finally { page.close(); } };
const STATE = `(async () => { const all = await new Promise((r) => chrome.storage.local.get(null, r)); const hash = async (v) => [...new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(typeof v === "string" ? v : JSON.stringify(v))))].slice(0, 5).map((b) => b.toString(16).padStart(2, "0")).join("");
  const compiled = {}; for (const key of Object.keys(all).filter((k) => k.startsWith("cache/compiled/")).sort()) compiled[key.slice(15)] = await hash(all[key]);
  const raw = {}; for (const key of Object.keys(all).filter((k) => /^cache\\/(?!compiled|selfie)/.test(k)).sort()) raw[key.slice(6)] = await hash(all[key]);
  const fields = Object.keys(all).filter((k) => !k.startsWith("cache/")).sort();
  return { ready: µBlock.readyToFilter === true, steps: self.hkSteps ?? null, T0: vAPI.T0, readStorage: all.versionUpdateTime ?? null, began: performance.timeOrigin, html: performance.getEntriesByType("navigation")[0]?.responseEnd ?? null, scripts: Math.max(0, ...performance.getEntriesByType("resource").filter((one) => /\\.js$/.test(one.name)).map((one) => one.responseEnd)), packaged: µBlock.ardiaPackaged === true, refused: µBlock.ardiaRefused ?? null, unpacked: µBlock.ardiaUnpackedIn ?? null, times: µBlock.ardiaTimes ?? null, marked: "ardiaPackagedEngine" in all, dynamic: all.dynamicFilteringString ?? null, url: all.urlFilteringString ?? null, switches: all.hostnameSwitchesString ?? null, hidden: all.hiddenSettings ?? null, how: µBlock.supportStats?.allReadyAfter, version: all.version, lists: [...µBlock.selectedFilterLists].sort(), own: (await µBlock.loadUserFilters()).content, off: µBlock.trustedSites.toText ? µBlock.trustedSites.toText().split("\\n").filter((l) => /off\\.example/.test(l)) : all.netWhitelist, tooltips: µBlock.userSettings.tooltipsDisabled, imported: µBlock.userSettings.importedLists, counts: Object.values(µBlock.availableFilterLists).filter((l) => l.off !== true).reduce((n, l) => n + (l.entryCount || 0), 0), saved: Object.keys(all).filter((k) => /selfie\\/staticArdia2/.test(k)).length, compiled, raw, fields, per: Object.fromEntries(Object.entries(µBlock.availableFilterLists).filter(([, l]) => l.off !== true).map(([k, l]) => [k, l.entryCount])) }; })()`;
const MAKE_REAL = `(async () => { const µ = µBlock; await µ.saveUserFilters("||own.example.com^\\n127.0.0.1##+js(set, hkMark, 1)\\n127.0.0.1##.hk-box\\n||redir.example.com^$script,redirect=noopjs"); µ.changeUserSettings("tooltipsDisabled", true); µ.trustedSites.fromText(µ.trustedSites.toText() + "\\noff.example.com"); µ.saveWhitelist();
  µ.applyFilterListSelection({ toSelect: [...µ.selectedFilterLists.filter((k) => k !== "plowe-0"), "DEU-0", "user-filters"], toImport: "${at("mylist.txt")}" }); await µ.loadFilterLists(); return true; })()`;
const LATE_SAVE = `µBlock.saveUserFilters("||own.example.com^\\n127.0.0.1##+js(set, hkMark, 1)\\n127.0.0.1##.hk-box\\n||redir.example.com^$script,redirect=noopjs\\n||late.example.com^").then(() => true)`;
const copy = (from, to) => { rmSync(to, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 }); cpSync(from, to, { recursive: true, verbatimSymlinks: true }); };
const memory = (folder) => { let sum = 0; for (const pid of readdirSync("/proc").filter((one) => /^\d+$/.test(one))) try { if (!readFileSync(`/proc/${pid}/cmdline`, "latin1").includes(folder)) continue; sum += Number(/^Pss:\s+(\d+)/m.exec(readFileSync(`/proc/${pid}/smaps_rollup`, "utf8"))?.[1] ?? 0); } catch {} return Math.round(sum / 1024); };
const cpu = (folder) => { let sum = 0; for (const pid of readdirSync("/proc").filter((one) => /^\d+$/.test(one))) try { if (!readFileSync(`/proc/${pid}/cmdline`, "latin1").includes(folder)) continue; const stat = readFileSync(`/proc/${pid}/stat`, "latin1"); const f = stat.slice(stat.lastIndexOf(")") + 2).split(" ").map(Number); sum += (f[11] + f[12] + f[13] + f[14]) * 10; } catch {} return sum; };
async function launch(name, app, data, { act = null, killAfterAct = false, killAt = null, waitSaved = false, many = 0, stay = 0, offpage = true, slow = 1, rebuilt = false, blind = 0, again = false, quitAfter = 0, tabsFor = 0, two = false, small = false, limit = 60, env: more = {} } = {}) {
  const folder = join(apps, app); mkdirSync(join(data, "home"), { recursive: true, mode: 0o700 });
  const tabs = [{ id: "t1", url: at("first") }, ...(offpage ? [{ id: "t2", url: at("offpage", "off.example.com"), windowId: "w2" }] : []), ...Array.from({ length: many }, (_, i) => ({ id: `m${i}`, url: at(`many-${i}`) }))];
  writeFileSync(join(data, "session.json"), JSON.stringify(session({ tabs, ...(two ? { profiles: ["Personal", "Work"] } : {}), windows: small ? [{ frame: [80, 80, 420, 320] }] : two ? [{}, { profileId: "work" }] : offpage ? [{}, {}] : [{}], settings: { defaultProfileId: "default", onboardingCompleted: true, cliControl: true, restoreSession: true, warnBeforeQuitting: false, warnBeforeClosingWindow: false, warnBeforeClosingLastTab: false } })));
  const cdp = await freePort(), layout = smoke.resolveAppLayout(folder);
  const made = smoke.displayLaunch({ noSandbox: true, remoteDebuggingPort: cdp }, layout.launcher, { ...process.env, HOME: join(data, "home"), ARDIA_BACKGROUND: "1", ARDIA_DATA_DIR: data, ARDIA_LOG: "info", ...more });
  const my = seen = { pages: {}, asked: {}, many: [], fetched: 0, hits: {}, adAt: [], pings: [], loads: [] }; let log = "", exit = null; const t0 = Date.now();
  const child = spawn(made.command, [...made.args, ...(/-later|-to-|^two-/.test(name) ? ["--enable-logging=stderr", "--vmodule=ac_desktop_ruleset_hold=1"] : [])], { cwd: layout.runtime, env: made.env, detached: true, stdio: ["ignore", "pipe", "pipe"] });
  child.on("exit", (code, signal) => (exit = `${code ?? signal}`));
  for (const stream of [child.stdout, child.stderr]) stream.setEncoding("utf8").on("data", (chunk) => (log += chunk));
  const seenAt = {}; const watch = setInterval(() => { if (seenAt.renderer) return; for (const pid of readdirSync("/proc").filter((one) => /^\d+$/.test(one))) try { const cmd = readFileSync(`/proc/${pid}/cmdline`, "latin1"); if (cmd.includes(folder) && cmd.includes("--extension-process")) { seenAt.renderer = Date.now() - t0; return; } } catch {} }, 50);
  const heard = { without: null, with: null, page: null };
  const listen = async () => {
    let target = null; while (!target && !exit && !heard.stop) { target = await background(cdp); if (!target) await sleep(50); }
    if (!target) return; heard.page = Date.now() - t0;
    const page = await devtools(target, { connectTimeout: 10_000 });
    try { while (!heard.with && !exit && !heard.stop) { const [now, has] = await page.eval("[Date.now(), chrome?.webRequest?.onBeforeRequest?.hasListeners?.() === true]", { timeout: 60_000 }); if (has) heard.with = now - t0; else { heard.without = now - t0; await sleep(40); } } } finally { page.close(); }
  };
  const listening = /-later|-to-/.test(name) ? listen().catch((error) => { heard.error = error.message; }) : null;
  const brake = slow > 1 ? spawn(join(work, "slow"), [String(child.pid), "20", String(20 * (slow - 1))]) : null;
  const kill = async () => { spawnSync("pkill", ["-9", "-f", folder]); for (let i = 0; i < 40 && !exit; i += 1) await sleep(100); };
  let state = null, problem = null, used = null;
  if (killAt) { await sleep(killAt); await kill(); seen = null; console.log(`KILLED ${name} after ${killAt} ms, first page had ${my.pages.first ? "reported" : my.asked["/first"] ? "started" : "not started"}`); return; }
  if (blind) { await sleep(blind); console.log(`BLIND ${name}: page let go ${my.asked["/first"] - t0}, ads through ${my.pages.first?.[0]?.through.includes("ib.adnxs.com")}, late ${my.adAt.length}`); }
  else try {
    const until = async (what, test, ms) => { for (const end = Date.now() + ms; ; await sleep(100)) { if (exit) throw new Error(`ended (${exit})`); const found = await test().catch(() => null); if (found) return found; if (Date.now() > end) throw new Error(what); } };
    await until("no page report", async () => my.pages.first && (!offpage || my.pages.offpage), limit * 1000);
    state = await until("never ready", async () => { const s = await ask(cdp, STATE); return s?.ready && parseInt(s.how, 10) ? s : null; }, limit * 1000);
    if (act) { const done = await ask(cdp, act); if (/why/.test(name)) console.log(`WHY ${name} ${JSON.stringify(done)}`); if (!done) throw new Error("the change failed"); if (killAfterAct) await sleep(1500); }
    if (waitSaved) { await sleep(5000); state = await until("never saved", async () => { const s = await ask(cdp, STATE); return s?.saved >= 3 ? s : null; }, 40_000); await sleep(3000); }
    if (rebuilt) state = await until("never rebuilt", async () => { const s = await ask(cdp, STATE); return s?.times?.saved ? s : null; }, 150_000);
    if (quitAfter) { const wait = state.T0 + parseInt(state.how, 10) + quitAfter - Date.now(); if (wait > 0) await sleep(wait); }
    if (again) { const target = (await targets(cdp)).find((one) => one.type === "page" && one.url === at("first")); const page = await devtools(target); await page.send("Page.navigate", { url: at("first") }); page.close(); await until("no second report", async () => my.pages.first.length > 1, 30_000); }
    if (two) {
      my.both = await until("both profiles never ready", async () => { const found = []; for (const target of (await targets(cdp)).filter((one) => one.type === "background_page" && one.url.includes(UBO_ID))) { const page = await devtools(target, { connectTimeout: 4000 }); try { found.push(await page.eval(`(async () => ({ steps: self.hkSteps ?? null, T0: vAPI.T0, began: performance.timeOrigin, how: µBlock.supportStats.allReadyAfter, ready: µBlock.readyToFilter, lists: µBlock.selectedFilterLists.length, second: (await new Promise((r) => chrome.tabs.query({}, r))).some((tab) => /offpage/.test(tab.url || tab.pendingUrl || "")) }))()`, { timeout: 60_000 })); } finally { page.close(); } } return found.length === 2 && found.every((one) => one.ready && parseInt(one.how, 10)) && found; }, limit * 1000);
    }
    if (tabsFor) {
      const client = await smoke.tryConnectUnix(join(data, smoke.SOCKET_NAME)); await client.request(1, "hello", { protocol: smoke.CONTROL_PROTOCOL }); my.tabs = []; my.memory = [];
      for (let n = 0; Date.now() - t0 < tabsFor; n += 1) { const asked = Date.now(); await client.request(n + 2, "new_tab", { url: at(`first?tab=${n}`) }, 60_000); const had = my.pages.first.length; await until(`tab ${n}`, async () => my.pages.first.length > had, 60_000); my.tabs.push([asked - t0, Date.now() - asked]); my.memory.push([Date.now() - t0, memory(folder)]); await sleep(Math.max(0, 5000 - (Date.now() - asked))); }
      state = await ask(cdp, STATE); used = cpu(folder); client.close?.();
    }
    if (stay) { while (Date.now() - t0 < stay) await sleep(100); used = cpu(folder); state.memory = memory(folder); }
  } catch (error) { problem = error.message; }
  brake?.kill("SIGTERM"); clearInterval(watch); heard.stop = true; await Promise.race([listening, sleep(1000)]);
  const quitAt = Date.now() - t0;
  if (killAfterAct) await kill();
  else {
    const version = await fetch(`http://127.0.0.1:${cdp}/json/version`).then((r) => r.json(), () => null);
    if (version) await devtools({ url: "browser", webSocketDebuggerUrl: version.webSocketDebuggerUrl }).then((b) => b.send("Browser.close", {}, { timeout: 5000 })).catch(() => {});
    for (let i = 0; i < 40 && !exit; i += 1) await sleep(200);
    await kill();
  }
  seen = null; writeFileSync(join(out, `${name}.log`), log);
  const said = (text) => { const line = log.split("\n").find((one) => one.includes(text)); const at = /^\[(\S+Z)/.exec(line ?? "")?.[1]; return at ? Date.parse(at) - t0 : null; };
  const holds = log.split("\n").map((line) => /^\[\d+:\d+:(\d\d)(\d\d)\/(\d\d)(\d\d)(\d\d)\.(\d+):.*(?:after|ready) (\d+) ms/.exec(line)).filter(Boolean).map((m) => { const at = Date.UTC(new Date(t0).getUTCFullYear(), m[1] - 1, m[2], m[3], m[4], m[5], Math.round(Number(`0.${m[6]}`) * 1000)) - t0; return { began: at - Number(m[7]), ended: at }; });
  const row = { name, problem, holds, both: my.both?.map((one) => ({ second: one.second, code: Math.round(one.T0 - t0), ready: Math.round(one.T0 - t0 + parseInt(one.how, 10)), how: one.how, lists: one.lists, steps: (one.steps ?? []).map(([what, a, b, which]) => [what, Math.round(a - t0), Math.round(b - t0), which]) })), offpageAsked: my.asked["/offpage"] ? my.asked["/offpage"] - t0 : null, offpageAd: my.pages.offpage?.[0]?.through.includes("ib.adnxs.com"), heard, renderer: seenAt.renderer ?? null, booted: said("session from"), hold: log.split("\n").filter((one) => /navigation hold|navigations for|after the hold began/.test(one)).map((one) => one.replace(/^.*?Ardia: /, "").replace(/blockjm\w+/, "uBO").slice(0, 150)).join("; ") || null, windows: said("window::") ?? said("Selected GPU adapter"), second: my.pages.first?.[1], tabs: my.tabs, memories: my.memory, first: my.pages.first?.[0], offpage: my.pages.offpage?.[0]?.through, firstAsked: my.asked["/first"] ? my.asked["/first"] - t0 : null, reports: my.pages.first?.length, loads: my.loads.map((when) => when - t0), hits: my.hits, adBy: Object.fromEntries(Object.entries(my.adBy ?? {}).map(([k, v]) => [k, v.map((t) => t - t0)])), quitAt, goneAt: Date.now() - t0, adAt: my.adAt.map((when) => when - t0), lastPing: (my.pings.at(-1) ?? t0) - t0, gaps: my.pings.map((when, i) => [my.pings[i - 1] ?? when, when]).filter(([a, b]) => b - a > 400).map(([a, b]) => [a - t0, b - a]), many: my.many, t0, fetched: my.fetched, used, timedOut: /ended before it was ready/.test(log), state: state && { ...state, compiled: undefined, raw: undefined } };
  writeFileSync(join(out, `${name}.json`), JSON.stringify({ ...row, state }, null, 1));
  const good = !problem && row.first && !["ib.adnxs.com", "own.example.com", "extra.example.com"].some((h) => row.first.through.includes(h)) && row.first.through.includes("plain.example.com") && row.offpage?.includes("ib.adnxs.com");
  console.log(`TRIAL ${name} ${offpage && !/^base|default/.test(name) ? (good ? "GOOD" : "BAD") : "-"} ${JSON.stringify(row)}`);
  return { ...row, state };
}
const p = (name) => join(work, name);
const part = process.argv[4];
const show = (row) => console.log(`SHOW ${row.name} | first page let go ${row.firstAsked} | uBO ${row.state?.how} | packaged ${row.state?.packaged} | timed out ${row.timedOut} | loads ${row.loads} | ad hits ${JSON.stringify(row.hits)} | ad at ${row.adAt} | quit asked ${row.quitAt} | last page request ${row.lastPing} | gone ${row.goneAt} | pauses ${JSON.stringify(row.gaps)} | rebuild ${JSON.stringify(row.state?.times && Object.fromEntries(Object.entries(row.state.times).map(([k, v]) => [k, v > 1e12 ? v - row.t0 : v])))} | marked ${row.state?.marked} | filters ${row.state?.counts} | ${row.problem ?? ""}`);
const go = async (name, app, from, options = {}) => { if (from) copy(p(from), p("d")); const row = await launch(name, app, p("d"), { offpage: false, ...options }); if (row) show(row); return row; };
await launch("base-default", "52", p("default52"), { waitSaved: true, offpage: false });
if (part === "time") {
  for (const round of [1, 2, 3]) { await go(`default-engine-1x-${round}`, "engine", "default52"); await go(`default-engine-4x-${round}`, "engine", "default52", { slow: 4 }); }
  const today = await go("default-today-saved", "7", "default52", { waitSaved: true });
  const done = await go("default-engine-rebuilt", "engine", "default52", { rebuilt: true, many: 7 });
  await go("default-engine-restart", "engine", null);
  console.log(`COMPILED ${JSON.stringify(Object.keys({ ...today.state?.compiled, ...done.state?.compiled }).map((k) => [k, today.state?.compiled[k] === done.state?.compiled[k]]))}`);
  await go("default-engine-rebuilt-4x", "engine", "default52", { rebuilt: true, slow: 4 });
}
if (part === "offline") { const row = await go("offline-rebuilt", "engine", "default52", { rebuilt: true }); await go("offline-restart", "engine", null); }
if (part === "changes") {
  const save = "await new Promise((r) => setTimeout(r, 500)); return true; })()";
  const CHANGES = {
    ownfilter: `(async () => { await µBlock.saveUserFilters("||own.example.com^"); await µBlock.loadFilterLists(); ${save}`,
    offsite: `(async () => { µBlock.trustedSites.fromText(µBlock.trustedSites.toText() + "\\noff.example.com"); µBlock.saveWhitelist(); ${save}`,
    dynamic: `(async () => { chrome.storage.local.set({ dynamicFilteringString: µBlock.dynamicFilteringDefault.join("\\n") + "\\n* late.example.com * block" }); ${save}`,
    urlrule: `(async () => { chrome.storage.local.set({ urlFilteringString: "* http://late.example.com * block" }); ${save}`,
    switchrule: `(async () => { chrome.storage.local.set({ hostnameSwitchesString: µBlock.hostnameSwitchesDefault.join("\\n") + "\\nno-remote-fonts: example.org true" }); ${save}`,
    advanced: `(async () => { µBlock.hiddenSettings.toolbarWarningTimeout = 61; µBlock.saveHiddenSettings(); ${save}`,
    setting: `(async () => { µBlock.changeUserSettings("tooltipsDisabled", true); ${save}`,
    extralist: `(async () => { µBlock.applyFilterListSelection({ toSelect: [...µBlock.selectedFilterLists, "DEU-0"] }); await µBlock.loadFilterLists(); ${save}`,
    listoff: `(async () => { µBlock.applyFilterListSelection({ toSelect: µBlock.selectedFilterLists.filter((k) => k !== "plowe-0") }); await µBlock.loadFilterLists(); ${save}`,
    imported: `(async () => { µBlock.applyFilterListSelection({ toSelect: µBlock.selectedFilterLists.slice(), toImport: "${at("mylist.txt")}" }); await µBlock.loadFilterLists(); ${save}`,
    unreadable: `(async () => { chrome.storage.local.set({ selectedFilterLists: "broken" }); ${save}`,
  };
  for (const [kind, act] of Object.entries(CHANGES)) {
    copy(p("default52"), p(`c-${kind}`));
    const before = await launch(`change-${kind}`, "52", p(`c-${kind}`), { act, offpage: false });
    if (before.problem) { console.log(`CHANGE ${kind} couldn't be made: ${before.problem}`); continue; }
    const after = await go(`after-${kind}`, "engine", `c-${kind}`);
    const s = after.state ?? {};
    console.log(`CHANGE ${kind}: packaged engine used ${s.packaged}, ready ${s.how}, first page let through ${after.first?.through}, own "${(s.own ?? "").trim()}", lists ${s.lists?.length}, imported ${s.imported}, off ${s.off}, dynamic ${s.dynamic?.split("\n").at(-1)}, url ${s.url}, switches ${s.switches?.split("\n").at(-1)}, hidden ${JSON.stringify(s.hidden)}, tooltips ${s.tooltips}`);
  }
}
if (part === "quit") for (let n = 1; n <= 8; n += 1) for (const app of ["7", "engine"]) await go(`quit-${app}-${n}`, app, "default52", { stay: 8000 });
if (part === "usedtime") {
  copy(p("default52"), p("used"));
  const UPDATE = `(async () => { const had = () => new Promise((r) => chrome.storage.local.get(null, (all) => r(Object.keys(all).filter((k) => /^cache\\/(easylist|easyprivacy|ublock-filters|urlhaus-1)$/.test(k)).length))); µBlock.scheduleAssetUpdater({ now: true, fetchDelay: 100 }); for (let i = 0; i < 50 && await had() < 4; i += 1) await new Promise((r) => setTimeout(r, 1000)); await new Promise((r) => setTimeout(r, 6000)); return "downloaded " + await had(); })()`;
  await launch("used-update", "52", p("used"), { act: UPDATE, offpage: false });
  const used = await launch("used-last", "52", p("used"), { waitSaved: true, offpage: false }); show(used);
  for (const n of [1, 2, 3]) { await go(`fresh-today-${n}`, "7", "default52"); await go(`used-today-${n}`, "7", "used"); await go(`used-engine-${n}`, "engine", "used"); }
}
if (part === "old") {
  const said = (row) => { show(row); console.log(`PER ${row.name} ${JSON.stringify(row.state?.per)} first page ads ${row.first?.through.includes("ib.adnxs.com")}`); };
  await launch("old-51", "51", p("old"), { blind: 45_000, offpage: false });
  for (const n of [1, 2]) said(await launch(`old-52-${n}`, "52", p("old"), { waitSaved: n === 2, offpage: false }));
  for (const n of [1, 2, 3]) { copy(p("default52"), p("d")); said(await launch(`fresh-7-${n}`, "7", p("d"), { offpage: false })); copy(p("old"), p("d")); said(await launch(`old-7-${n}`, "7", p("d"), { waitSaved: n === 1, offpage: false })); if (n === 1) copy(p("d"), p("old7")); copy(p("old7"), p("d")); said(await launch(`old-again-7-${n}`, "7", p("d"), { offpage: false })); }
}
if (part === "why") {
  const WHY = `(async () => ({ why: self.hkWhy ?? null, how: µBlock.supportStats.allReadyAfter }))()`;
  for (const app of ["52", "5", "7"]) { if (app !== "52") await launch(`base-${app}`, app, p(`default${app}`), { waitSaved: true, offpage: false });
    for (const n of [1, 2]) { copy(p(`default${app}`), p("d")); await launch(`dump-why-${app}-${n}`, "why", p("d"), { act: WHY, offpage: false }); } }
}
if (part === "fresh" || part === "older") {
  const say = (row) => console.log(`WAY ${row.name} | page let go ${row.firstAsked} | uBO ${row.state?.how} | packaged ${row.state?.packaged} | unpacked in ${row.state?.unpacked} | timed out ${row.timedOut} | first page ad ${row.first?.through.includes("ib.adnxs.com")} | ad at ${row.adAt} | quit ${row.quitAt} | filters ${row.state?.counts} | cpu ${row.used} | memory ${row.state?.memory} | rebuilt ${row.state?.times?.swapped ? row.state.times.swapped - row.t0 : null} | pauses ${JSON.stringify(row.gaps)} | ${row.problem ?? ""}`);
  const way = async (name, app, from, options = {}) => { copy(p(from), p("d")); say(await launch(name, app, p("d"), { offpage: false, limit: 90, ...options })); };
  const cases = [];
  if (part === "fresh") {
    copy(p("default52"), p("used"));
    const UPDATE = `(async () => { const had = () => new Promise((r) => chrome.storage.local.get(null, (all) => r(Object.keys(all).filter((k) => /^cache\\/(easylist|easyprivacy|ublock-filters|urlhaus-1)$/.test(k)).length))); µBlock.scheduleAssetUpdater({ now: true, fetchDelay: 100 }); for (let i = 0; i < 50 && await had() < 4; i += 1) await new Promise((r) => setTimeout(r, 1000)); await new Promise((r) => setTimeout(r, 6000)); return "downloaded " + await had(); })()`;
    await launch("used-update", "52", p("used"), { act: UPDATE, offpage: false }); await launch("used-last", "52", p("used"), { waitSaved: true, offpage: false });
    cases.push(["default52", "7"], ["default52", "own"], ["used", "7"], ["used", "engine2"], ["used", "own"]);
  } else {
    await launch("old-51", "51", p("old"), { blind: 45_000, offpage: false }); await launch("old-52", "52", p("old"), { waitSaved: true, offpage: false });
    cases.push(["old", "kept"], ["old", "7"], ["old", "engine2"], ["old", "own"]);
  }
  for (const n of [1, 2, 3]) for (const [from, app] of cases) for (const slow of [1, 4]) await way(`${from}-${app}-${slow}x-${n}`, app, from, { slow });
  for (const [from, app] of cases.slice(-3)) await way(`cost-${from}-${app}`, app, from, { many: 7, stay: 90_000 });
}
const brief = (row) => { const f = (one) => one ? `ad ${one.through.includes("ib.adnxs.com")}, own ${!one.through.includes("own.example.com")}, late ${!one.through.includes("late.example.com")}, extra ${!one.through.includes("extra.example.com")}, scriptlet ${one.mark === 1}/new ${one.fresh === 1}, hidden ${one.box === "none"}, script ${one.redir}` : "-"; const st = row.state ?? {}; console.log(`OWN ${row.name} | page let go ${row.firstAsked} | uBO ${st.how} | own engine ${st.packaged} | refused ${st.refused} | timed out ${row.timedOut} | first: ${f(row.first)} | after: ${f(row.second)} | ad at ${row.adAt} quit ${row.quitAt} | off site ${row.offpage?.includes("ib.adnxs.com")} | filters ${st.counts} | marked ${st.marked} | swapped ${st.times?.swapped ? st.times.swapped - row.t0 : null} | ${row.problem ?? ""}`); return row; };
const real = async () => { copy(p("default52"), p("real")); brief(await launch("real-52", "52", p("real"), { act: MAKE_REAL, waitSaved: true })); };
const run = async (name, app, from, options = {}) => { if (from) copy(p(from), p("d")); const row = await launch(name, app, p("d"), options); return row && brief(row); };
if (part === "fits") {
  await real();
  copy(p("real"), p("late")); await launch("late-52", "52", p("late"), { act: LATE_SAVE, killAfterAct: true });
  for (const n of [1, 2, 3]) for (const slow of [1, 4]) for (const app of ["7", "own2"]) await run(`real-${app}-${slow}x-${n}`, app, "real", { slow });
  await run("real-own2-swap", "own2", "real", { rebuilt: true, again: true }); await run("real-own2-after-restart", "own2", null);
  await run("late-own2", "own2", "late"); await run("late-7", "7", "late");
}
if (part === "early") {
  for (const quitAfter of [1000, 3000, 5000, 7000, 9000, 12000]) { rmSync(p("early"), { recursive: true, force: true }); await launch(`first-start-quit-${quitAfter}`, "52", p("early"), { offpage: false, quitAfter }); await run(`early-${quitAfter}`, "own2", "early", { offpage: false }); }
}
if (part === "swapkills1" || part === "swapkills2") {
  await real();
  const all = [1000, 1800, 2600, 5500, 6500, 7500, 8500, 9500, 10500, 12000, 14000, 16000];
  for (const when of part === "swapkills1" ? all.slice(0, 6) : all.slice(6)) { copy(p("real"), p("d")); await launch(`kill-${when}`, "own2fast", p("d"), { killAt: when }); await run(`after-kill-${when}`, "own2fast", null, { rebuilt: true, again: true }); }
}
if (part === "cost") {
  await real();
  for (const n of [1, 2]) for (const app of ["7", "own2"]) { const row = await run(`cost-4x-${app}-${n}`, app, "real", { slow: 4, tabsFor: 100_000, limit: 150 }); console.log(`COST ${row.name} | tabs ${JSON.stringify(row.tabs)} | memory ${JSON.stringify(row.memories)} | cpu ${row.used} | swapped ${row.state?.times?.swapped ? row.state.times.swapped - row.t0 : null}`); }
}
if (part === "draw") {
  const rel = (row, when) => when ? Math.round(when - row.t0) : null;
  const tell = (row) => { const st = row.state ?? {}; const html = st.began ? rel(row, st.began + st.html) : null, code = rel(row, st.T0), ready = code && parseInt(st.how, 10) ? code + parseInt(st.how, 10) : null; console.log(`DRAW ${row.name} | HTML ${html} | first code ${code} | HTML TO CODE ${html && code ? code - html : null} | listener ${row.heard?.with} | ready ${ready} | READY FROM HOLD ${row.holds?.[0] && ready ? ready - row.holds[0].began : null} | page let go ${row.firstAsked} | UNPROTECTED ${(row.adAt ?? []).some((t) => t < row.quitAt)} | ${row.problem ?? ""}`); };
  await launch("old-51", "51", p("old51"), { blind: 45_000, offpage: false }); copy(p("old51"), p("old")); await launch("old-52", "52", p("old"), { waitSaved: true, offpage: false }); copy(p("old"), p("old7")); await launch("old-7-made", "7", p("old7"), { waitSaved: true, offpage: false });
  for (const n of [1, 2, 3]) for (const [name, options] of [["seven-later-normal-window", {}], ["seven-later-small-window", { small: true }], ["seven-later-one-thread-normal-window", { draw: 1 }], ["seven-later-one-thread-small-window", { draw: 1, small: true }]]) { copy(p("old7"), p("d")); tell(await launch(`${name}-${n}`, "7", p("d"), { offpage: false, slow: 4, limit: 120, small: options.small, env: options.draw ? { LP_NUM_THREADS: "1" } : {} })); }
}
if (/^turn/.test(part)) {
  const rel = (row, when) => when ? Math.round(when - row.t0) : null;
  const slowDraw = part === "turnb";
  const tell = (row, file) => { const st = row.state ?? {}; const html = st.began ? rel(row, st.began + st.html) : null, code = rel(row, st.T0), ready = code && parseInt(st.how, 10) ? code + parseInt(st.how, 10) : null; let pauses = 0, frames = 0; try { for (const line of readFileSync(file, "utf8").split("\n")) { if (line.startsWith("H")) pauses += 1; if (line.startsWith("D")) frames += 1; } } catch {} console.log(`TURN ${row.name} | HTML ${html} | first code ${code} | HTML TO CODE ${html && code ? code - html : null} | listener ${row.heard?.with} | ready ${ready} | READY FROM HOLD ${row.holds?.[0] && ready ? ready - row.holds[0].began : null} | page let go ${row.firstAsked} | UNPROTECTED ${(row.adAt ?? []).some((t) => t < row.quitAt)} | timed out ${row.timedOut} | frames ${frames} | pauses for Chromium ${pauses} | ${row.problem ?? ""}`); };
  await launch("old-51", "51", p("old51"), { blind: 45_000, offpage: false }); copy(p("old51"), p("old")); await launch("old-52", "52", p("old"), { waitSaved: true, offpage: false }); copy(p("old"), p("old7")); await launch("old-7-made", "7", p("old7"), { waitSaved: true, offpage: false });
  for (const n of [1, 2, 3]) for (const [kind, from] of [["later", "old7"], ["update", "old"]]) for (const side of n % 2 ? ["off", "on"] : ["on", "off"]) { const file = join(out, `turns-${kind}-${side}-${n}.txt`); copy(p(from), p("d")); tell(await launch(`fix-${side}-${kind}-later-${n}`, "fix", p("d"), { offpage: false, slow: 4, limit: 120, env: { ARDIA_TURNS: file, ...(side === "off" ? { ARDIA_NO_HOST_TURN: "1" } : {}), ...(slowDraw ? { LP_NUM_THREADS: "1" } : {}) } }), file); }
}
if (part === "whyold") {
  const WHY = `(async () => ({ why: self.hkWhy ?? null, how: µBlock.supportStats.allReadyAfter }))()`;
  const REGISTERED = `(async () => { const ready = vAPI.T0 + parseInt(µBlock.supportStats.allReadyAfter, 10); let kept = null; for (let i = 0; i < 300; i += 1) { const all = await new Promise((r) => chrome.storage.local.get(["assetCacheRegistry", "cache/selfie/staticArdia2Main"], r)); if (kept === null && all["cache/selfie/staticArdia2Main"]) kept = Date.now() - ready; const text = JSON.stringify(all.assetCacheRegistry ?? ""); if (/staticArdia2Net/.test(text) && /staticArdia2Main/.test(text) && /staticArdia2Ext/.test(text)) return { savedAfterReady: kept, registeredAfterReady: Date.now() - ready }; await new Promise((r) => setTimeout(r, 200)); } return { savedAfterReady: kept, registeredAfterReady: null }; })()`;
  await launch("old-51", "51", p("old51"), { blind: 45_000, offpage: false });
  copy(p("old51"), p("late")); await launch("why-registered-old", "52", p("late"), { offpage: false, act: REGISTERED, limit: 90 });
  copy(p("default52"), p("again")); await launch("why-registered-fresh-later", "7", p("again"), { offpage: false, act: REGISTERED, limit: 90 });
  for (const app of ["why", "own2"]) for (const n of [1, 2]) { copy(p("late"), p("d")); const row = await launch(`why-old-registered-${app}-${n}`, app, p("d"), { offpage: false, act: WHY }); brief(row); }
  for (const quitAfter of [6000, 10_000]) { copy(p("old51"), p("early")); await launch(`quit-${quitAfter}`, "52", p("early"), { offpage: false, quitAfter }); brief(await launch(`why-old-quit-${quitAfter}`, "own2", p("early"), { offpage: false, act: WHY })); }
}
const sums = (steps, ready) => { const total = (what) => steps.filter((one) => one[0] === what).reduce((n, one) => n + one[2] - one[1], 0); const at = (what) => steps.find((one) => one[0] === what); return `compile ${total("compile")} build ${total("build")} finish ${total("finish")} | can block at ${at("can block")?.[1]} | save ${JSON.stringify(at("save, first part")?.slice(1, 3))} all ${JSON.stringify(at("save, all")?.slice(1, 3))} | page request ${JSON.stringify(at("page request seen")?.slice(1, 3))} answer ${JSON.stringify(at("page answer seen")?.slice(1, 3))}`; };
if (part === "slowtwo" || part === "slowone") {
  const two = part === "slowtwo";
  await launch("old-51", "51", p("old51"), { blind: 45_000, offpage: false }); copy(p("old51"), p("old")); await launch("old-52", "52", p("old"), { waitSaved: true, offpage: false });
  if (two) { await launch("two-old-52", "52", p("old"), { two: true, stay: 60_000 }); copy(p("old"), p("old7")); await launch("two-old-7", "steps", p("old7"), { two: true, stay: 75_000 }); await launch("two-old-7b", "steps", p("old7"), { two: true, stay: 45_000 }); }
  const tell = (row) => { const st = row.state ?? {}; for (const second of two ? [false, true] : [false]) { const one = two ? row.both?.find((x) => x.second === second) : { code: st.T0 ? st.T0 - row.t0 : null, ready: st.T0 && parseInt(st.how, 10) ? st.T0 - row.t0 + parseInt(st.how, 10) : null, steps: (st.steps ?? []).map(([what, a, b, which]) => [what, Math.round(a - row.t0), Math.round(b - row.t0), which]) }; const hold = row.holds?.[second ? 1 : 0]; const ads = ((row.adBy ?? {})[second ? "offpage" : "first"] ?? []).filter((t) => t < row.quitAt); console.log(`SLOW ${row.name} ${second ? "SECOND" : "FIRST"} | hold ${hold?.began} code ${one?.code} ready ${one?.ready} READY FROM HOLD ${one?.ready && hold ? one.ready - hold.began : null} | page let go ${second ? row.offpageAsked : row.firstAsked} | ads before ready ${ads.filter((t) => !one?.ready || t < one.ready).length} of ${ads.length} | ${one ? sums(one.steps ?? []) : ""} | ${row.problem ?? ""}`); } };
  for (const n of two ? [1, 2, 3, 4, 5] : [1, 2, 3]) for (const [kind, app, from] of two ? [["update", "steps", "old"], ["later", "steps", "old7"]] : [["today", "steps", "old"], ["own-lists", "keptsteps", "old"]]) { copy(p(from), p("d")); tell(await launch(two ? `two-slow-${kind}-${n}` : `one-slow-later-${kind}-${n}`, app, p("d"), { two, offpage: two, slow: 4, limit: 150 })); }
}
if (/^twofix/.test(part)) {
  const update = /u$/.test(part), final = /^twofixfinal/.test(part);
  const side = (row, second) => { const one = row.both?.find((x) => x.second === second); const ends = (row.adBy ?? {})[second ? "offpage" : "first"] ?? []; const before = ends.filter((t) => t < row.quitAt); const hold = row.holds?.[second ? 1 : 0]; return `${second ? "SECOND" : "FIRST"}: hold ${hold?.began} code ${one?.code} ready ${one?.ready} READY FROM HOLD ${one && hold ? one.ready - hold.began : null} page let go ${second ? row.offpageAsked : row.firstAsked} ads before ready ${before.filter((t) => !one || t < one.ready).length} of ${before.length}`; };
  const tell = (row, file) => { let pauses = 0, frames = 0; const turns = []; try { for (const line of readFileSync(file, "utf8").split("\n")) { const [kind, from, to] = line.split(" "); if (kind === "H") pauses += 1; if (kind === "D") frames += 1; if (kind === "T" && Number(from) / 1000 - row.t0 < 10_000) turns.push((Number(to) - Number(from)) / 1000); } } catch {} turns.sort((a, b) => a - b); const at = (share) => turns.length ? turns[Math.min(turns.length - 1, Math.floor(turns.length * share))].toFixed(1) : "-"; console.log(`TWOFIX ${row.name} | ${side(row, false)} | ${side(row, true)} | frames ${frames} pauses ${pauses} | turns in the first 10 s: ${turns.length}, half under ${at(0.5)} ms, 90% under ${at(0.9)} ms, longest ${at(1)} ms, 8 ms or more: ${turns.filter((t) => t >= 8).length} | ${row.problem ?? ""}`); };
  copy(p("default52"), p("two")); await launch("two-made", "52", p("two"), { two: true, stay: 60_000 });
  if (!update) { copy(p("two"), p("two7")); await launch("two-made-7", "fix", p("two7"), { two: true, stay: 70_000 }); await launch("two-made-7b", "fix", p("two7"), { two: true, stay: 40_000 }); }
  for (const n of [1, 2, 3, 4, 5]) for (const fix of final ? [["off", "on", "always"], ["on", "always", "off"], ["always", "off", "on"]][n % 3] : n % 2 ? ["off", "on"] : ["on", "off"]) { const file = join(out, `turns-two-${fix}-${n}.txt`); copy(p(update ? "two" : "two7"), p("d")); tell(await launch(`two-${update ? "update" : "later"}-${fix}-${n}`, "fix", p("d"), { two: true, limit: 120, env: { ARDIA_TURNS: file, ...(fix === "off" ? { ARDIA_NO_HOST_TURN: "1" } : fix === "always" ? { ARDIA_ALWAYS_HOST_TURN: "1" } : {}) } }), file); }
}
if (part === "two") {
  const tell = (row) => console.log(`TWO ${row.name} | holds ${JSON.stringify(row.holds)} | default ${JSON.stringify(row.both?.find((one) => !one.second))} page let go ${row.firstAsked} ad ${row.first?.through.includes("ib.adnxs.com")} | second ${JSON.stringify(row.both?.find((one) => one.second))} page let go ${row.offpageAsked} ad ${row.offpageAd} | ads before quit ${(row.adAt ?? []).filter((t) => t < row.quitAt).length} | ${row.problem ?? ""}`);
  copy(p("default52"), p("two")); await launch("two-made", "52", p("two"), { two: true, stay: 60_000 }); tell(await launch("two-52-again", "52", p("two"), { two: true, stay: 25_000 }));
  for (const n of [1, 2, 3]) { copy(p("two"), p("d")); tell(await launch(`two-1x-${n}`, "7", p("d"), { two: true })); }
  for (const n of [1, 2, 3, 4, 5]) { copy(p("two"), p("d")); tell(await launch(`two-4x-${n}`, "7", p("d"), { two: true, slow: 4, limit: 150 })); }
}
if (/^gap/.test(part)) {
  const bench = async (slow) => { const child = spawn(process.execPath, ["-e", "let t=process.hrtime.bigint(),x=0;for(let i=0;i<6e8;i++)x=(x*31+i)|0;console.log(Number(process.hrtime.bigint()-t)/1e6|0)"], { stdio: ["ignore", "pipe", "inherit"] }); let said = ""; child.stdout.on("data", (c) => (said += c)); if (slow > 1) spawn(join(work, "slow"), [String(child.pid), "20", String(20 * (slow - 1))]); await new Promise((done) => child.on("exit", done)); return said.trim(); };
  const deep = /^gapdeep/.test(part) ? Number(part.slice(7, 9)) : 4;
  console.log(`GAP speed: ${await bench(1)} ms, slowed ${await bench(deep)} ms`);
  const rel = (row, when) => when ? Math.round(when - row.t0) : null;
  const tell = (row) => { const s = row.state ?? {}; console.log(`GAP ${row.name} | booted ${row.booted} | extension process ${row.renderer} | its page begins ${rel(row, s.began)} | has HTML ${s.began ? rel(row, s.began + s.html) : null} | first code ${rel(row, s.T0)} | scripts in ${s.began ? rel(row, s.began + s.scripts) : null} | LISTENER ${row.heard?.with} (not yet at ${row.heard?.without}) ${row.heard?.error ?? ""} | storage read ${s.readStorage > row.t0 ? rel(row, s.readStorage) : "-"} | ready ${s.T0 && parseInt(s.how, 10) ? rel(row, s.T0 + parseInt(s.how, 10)) : null} | page let go ${row.firstAsked} | first ad asked ${(row.adAt ?? [])[0] ?? null} | hold ${row.hold} | quit ${row.quitAt} | limit ${/wasn.t ready in time/.test(row.hold ?? "") ? "app" : /\(timed out\)/.test(row.hold ?? "") ? "engine" : "none"} | UNPROTECTED ${(row.adAt ?? []).some((t) => t < row.quitAt)} | FIRST PAGE AD ${row.first?.through.includes("ib.adnxs.com")} | ads before quit ${(row.adAt ?? []).filter((t) => t < row.quitAt).length} | timed out ${row.timedOut} | ${row.problem ?? ""}`); };
  await launch("old-51", "51", p("old51"), { blind: 45_000, offpage: false });
  copy(p("old51"), p("old")); await launch("old-52", "52", p("old"), { waitSaved: true, offpage: false });
  copy(p("old"), p("old7")); await launch("old-7-made", "7", p("old7"), { waitSaved: true, offpage: false });
  copy(p("default52"), p("new7")); await launch("new-7-made", "7", p("new7"), { waitSaved: true, offpage: false });
  const cases = [["older-51-to-52", "old51", "52"], ["older-52-later", "old", "52"], ["older-52-to-7", "old", "7"], ["older-7-later", "old7", "7"], ["fresh-52-to-7", "default52", "7"], ["fresh-7-later", "new7", "7"]];
  for (const [name, from, app] of deep === 4 ? cases : []) { copy(p(from), p("d")); tell(await launch(`${name}-1x`, app, p("d"), { offpage: false })); }
  const rounds = deep !== 4 ? [1, 2, 3] : part === "gapa" || part === "gapb" ? [1, 2, 3] : [1, 2];
  for (const n of rounds) for (const [name, from, app] of (deep === 4 ? cases : cases.slice(0, 4)).map((_, i, all) => all[(i + n + part.charCodeAt(part.length - 1)) % all.length])) { copy(p(from), p("d")); tell(await launch(`${name}-4x-${n}`, app, p("d"), { offpage: false, slow: deep, limit: deep === 4 ? 75 : 140 })); }
}
if (part === "used") {
  const same = (a, b) => { const keys = Object.keys({ ...a, ...b }); return `${keys.filter((k) => a?.[k] === b?.[k]).length} of ${keys.length} the same`; };
  const report = (kind, before, after) => console.log(`USED ${kind}: packaged engine used ${after?.state?.packaged}, ready ${after?.state?.how}, own fields before ${before?.state?.fields}, lists ${before?.state?.lists}, downloaded ${Object.keys(before?.state?.raw ?? {})}, kept after ${same(before?.state?.raw, after?.state?.raw)} ${after?.problem ?? ""}`);
  copy(p("default52"), p("used"));
  for (const n of [1, 2]) await launch(`used-start-${n}`, "52", p("used"));
  const UPDATE = `(async () => { const had = () => new Promise((r) => chrome.storage.local.get(null, (all) => r(Object.keys(all).filter((k) => /^cache\\/(easylist|easyprivacy|ublock-filters)$/.test(k)).length))); µBlock.scheduleAssetUpdater({ now: true, fetchDelay: 100 }); for (let i = 0; i < 50 && await had() < 3; i += 1) await new Promise((r) => setTimeout(r, 1000)); await new Promise((r) => setTimeout(r, 6000)); return "downloaded " + await had(); })()`;
  await launch("used-update", "52", p("used"), { act: UPDATE });
  const used = await launch("used-last", "52", p("used"), { waitSaved: true });
  report("used, first page", used, await go("used-engine", "engine", "used"));
  report("used, after the rebuild", used, await go("used-engine-rebuilt", "engine", "used", { rebuilt: true }));
  const wait = "await new Promise((r) => setTimeout(r, 1500)); return true; })()";
  const BACK = {
    "site off and on": `(async () => { const µ = µBlock, was = µ.trustedSites.toText(); µ.trustedSites.fromText(was + "\\noff.example.com"); µ.saveWhitelist(); await new Promise((r) => setTimeout(r, 500)); µ.trustedSites.fromText(was); µ.saveWhitelist(); ${wait}`,
    "filter saved and deleted": `(async () => { await µBlock.saveUserFilters("||own.example.com^"); await µBlock.loadFilterLists(); await µBlock.saveUserFilters(""); await µBlock.loadFilterLists(); ${wait}`,
    "list added and removed": `(async () => { const was = µBlock.selectedFilterLists.slice(); µBlock.applyFilterListSelection({ toSelect: [...was, "DEU-0"] }); await µBlock.loadFilterLists(); µBlock.applyFilterListSelection({ toSelect: was }); await µBlock.loadFilterLists(); ${wait}`,
    "blocking off and on": `(async () => { const µ = µBlock, was = µ.trustedSites.toText(); µ.trustedSites.fromText(was + "\\n/^(?:ardia-blocking-off|)/"); µ.saveWhitelist(); µ.changeUserSettings("autoUpdate", false); await new Promise((r) => setTimeout(r, 500)); µ.trustedSites.fromText(was); µ.saveWhitelist(); µ.changeUserSettings("autoUpdate", true); ${wait}`,
  };
  for (const [kind, act] of Object.entries(BACK)) {
    copy(p("default52"), p("back")); await launch(`back-${kind.replaceAll(" ", "-")}`, "52", p("back"), { act });
    const before = await launch(`back-again`, "52", p("back"));
    report(kind, before, await go("back-engine", "engine", "back"));
  }
  const old = await launch("old-51", "51", p("old"), { waitSaved: true });
  report("began with 0.2.51, straight to the new one", old, await go("old-51-engine", "engine", "old"));
  copy(p("old"), p("old52")); const middle = await launch("old-51-52", "52", p("old52"), { waitSaved: true });
  report("began with 0.2.51, then 0.2.52", middle, await go("old-51-52-engine", "engine", "old52"));
}
if (part === "kills") for (const when of [500, 800, 1100, 1500, 9500, 10500, 11500, 12500, 13500, 15000]) {
  copy(p("default52"), p("d")); await launch(`kill-${when}`, "engine", p("d"), { killAt: when, offpage: false });
  await go(`after-kill-${when}`, "engine", null);
}
process.exit(0);
