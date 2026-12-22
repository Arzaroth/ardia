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
  if (/^\/many/.test(url.pathname)) { seen?.many.push(url.pathname); return res.end("<!doctype html><title>many</title>many"); }
  if (!/^\/(first|offpage)$/.test(url.pathname)) return res.end("ok");
  if (seen) seen.asked[url.pathname] ??= Date.now();
  res.setHeader("Content-Type", "text/html");
  res.end(`<!doctype html><title>page</title><h1>page</h1><script>
Promise.all(${JSON.stringify(HOSTS)}.map((ad) => fetch("http://" + ad + ":" + location.port + "/ad", { cache: "no-store" }).then(() => ad, () => null)))
  .then((through) => fetch("/report?page=${url.pathname.slice(1)}&seen=" + encodeURIComponent(JSON.stringify({ through: through.filter(Boolean), mark: self.hkMark ?? null, fresh: self.hkNew ?? null }))));
</script>`);
});
await new Promise((ready) => server.listen(0, "127.0.0.1", ready));
const port = server.address().port, at = (path, host = "127.0.0.1") => `http://${host}:${port}/${path}`;
const targets = (cdp) => fetch(`http://127.0.0.1:${cdp}/json/list`, { signal: AbortSignal.timeout(4000) }).then((r) => r.json(), () => []);
const background = async (cdp) => (await targets(cdp)).find((one) => one.type === "background_page" && one.url.includes(UBO_ID));
const ask = async (cdp, expression) => { const target = await background(cdp); if (!target) return null; const page = await devtools(target, { connectTimeout: 4000 }); try { return await page.eval(expression, { timeout: 60_000 }); } finally { page.close(); } };
const STATE = `(async () => { const all = await new Promise((r) => chrome.storage.local.get(null, r)); const hash = async (v) => [...new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(typeof v === "string" ? v : JSON.stringify(v))))].slice(0, 5).map((b) => b.toString(16).padStart(2, "0")).join("");
  const compiled = {}; for (const key of Object.keys(all).filter((k) => k.startsWith("cache/compiled/")).sort()) compiled[key.slice(15)] = await hash(all[key]);
  return { ready: µBlock.readyToFilter === true, how: µBlock.supportStats?.allReadyAfter, version: all.version, lists: [...µBlock.selectedFilterLists].sort(), own: (await µBlock.loadUserFilters()).content, off: µBlock.trustedSites.toText ? µBlock.trustedSites.toText().split("\\n").filter((l) => /off\\.example/.test(l)) : all.netWhitelist, tooltips: µBlock.userSettings.tooltipsDisabled, imported: µBlock.userSettings.importedLists, counts: Object.values(µBlock.availableFilterLists).filter((l) => l.off !== true).reduce((n, l) => n + (l.entryCount || 0), 0), saved: Object.keys(all).filter((k) => /selfie\\/staticArdia2/.test(k)).length, compiled }; })()`;
const MAKE_REAL = `(async () => { const µ = µBlock; await µ.saveUserFilters("||own.example.com^\\n127.0.0.1##+js(set, hkMark, 1)"); µ.changeUserSettings("tooltipsDisabled", true); µ.trustedSites.fromText(µ.trustedSites.toText() + "\\noff.example.com"); µ.saveWhitelist();
  µ.applyFilterListSelection({ toSelect: [...µ.selectedFilterLists.filter((k) => k !== "plowe-0"), "DEU-0", "user-filters"], toImport: "${at("mylist.txt")}" }); await µ.loadFilterLists(); return true; })()`;
const LATE_SAVE = `µBlock.saveUserFilters("||own.example.com^\\n127.0.0.1##+js(set, hkMark, 1)\\n||late.example.com^").then(() => true)`;
const copy = (from, to) => { rmSync(to, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 }); cpSync(from, to, { recursive: true, verbatimSymlinks: true }); };
const cpu = (folder) => { let sum = 0; for (const pid of readdirSync("/proc").filter((one) => /^\d+$/.test(one))) try { if (!readFileSync(`/proc/${pid}/cmdline`, "latin1").includes(folder)) continue; const stat = readFileSync(`/proc/${pid}/stat`, "latin1"); const f = stat.slice(stat.lastIndexOf(")") + 2).split(" ").map(Number); sum += (f[11] + f[12] + f[13] + f[14]) * 10; } catch {} return sum; };
async function launch(name, app, data, { act = null, killAfterAct = false, killAt = null, waitSaved = false, many = 0, stay = 0, offpage = true } = {}) {
  const folder = join(apps, app); mkdirSync(join(data, "home"), { recursive: true, mode: 0o700 });
  const tabs = [{ id: "t1", url: at("first") }, ...(offpage ? [{ id: "t2", url: at("offpage", "off.example.com"), windowId: "w2" }] : []), ...Array.from({ length: many }, (_, i) => ({ id: `m${i}`, url: at(`many-${i}`) }))];
  writeFileSync(join(data, "session.json"), JSON.stringify(session({ tabs, windows: offpage ? [{}, {}] : [{}], settings: { defaultProfileId: "default", onboardingCompleted: true, cliControl: true, restoreSession: true, warnBeforeQuitting: false, warnBeforeClosingWindow: false, warnBeforeClosingLastTab: false } })));
  const cdp = await freePort(), layout = smoke.resolveAppLayout(folder);
  const made = smoke.displayLaunch({ noSandbox: true, remoteDebuggingPort: cdp }, layout.launcher, { ...process.env, HOME: join(data, "home"), ARDIA_BACKGROUND: "1", ARDIA_DATA_DIR: data, ARDIA_LOG: "info" });
  const my = seen = { pages: {}, asked: {}, many: [], fetched: 0 }; let log = "", exit = null; const t0 = Date.now();
  const child = spawn(made.command, made.args, { cwd: layout.runtime, env: made.env, detached: true, stdio: ["ignore", "pipe", "pipe"] });
  child.on("exit", (code, signal) => (exit = `${code ?? signal}`));
  for (const stream of [child.stdout, child.stderr]) stream.setEncoding("utf8").on("data", (chunk) => (log += chunk));
  const kill = async () => { spawnSync("pkill", ["-9", "-f", folder]); for (let i = 0; i < 40 && !exit; i += 1) await sleep(100); };
  let state = null, problem = null, used = null;
  if (killAt) { await sleep(killAt); await kill(); seen = null; console.log(`KILLED ${name} after ${killAt} ms, first page had ${my.pages.first ? "reported" : my.asked["/first"] ? "started" : "not started"}`); return; }
  try {
    const until = async (what, test, ms) => { for (const end = Date.now() + ms; ; await sleep(100)) { if (exit) throw new Error(`ended (${exit})`); const found = await test().catch(() => null); if (found) return found; if (Date.now() > end) throw new Error(what); } };
    await until("no page report", async () => my.pages.first && (!offpage || my.pages.offpage), 60_000);
    state = await until("never ready", async () => { const s = await ask(cdp, STATE); return s?.ready && s.how ? s : null; }, 60_000);
    if (act) { const done = await ask(cdp, act); if (!done) throw new Error("the change failed"); if (killAfterAct) await sleep(1500); }
    if (waitSaved) { await sleep(5000); state = await until("never saved", async () => { const s = await ask(cdp, STATE); return s?.saved >= 3 ? s : null; }, 40_000); await sleep(3000); }
    if (stay) { while (Date.now() - t0 < stay) await sleep(100); used = cpu(folder); }
  } catch (error) { problem = error.message; }
  if (killAfterAct) await kill();
  else {
    const version = await fetch(`http://127.0.0.1:${cdp}/json/version`).then((r) => r.json(), () => null);
    if (version) await devtools({ url: "browser", webSocketDebuggerUrl: version.webSocketDebuggerUrl }).then((b) => b.send("Browser.close", {}, { timeout: 5000 })).catch(() => {});
    for (let i = 0; i < 40 && !exit; i += 1) await sleep(200);
    await kill();
  }
  seen = null; writeFileSync(join(out, `${name}.log`), log);
  const row = { name, problem, first: my.pages.first?.[0], offpage: my.pages.offpage?.[0]?.through, firstAsked: my.asked["/first"] ? my.asked["/first"] - t0 : null, reports: my.pages.first?.length, many: my.many, fetched: my.fetched, used, timedOut: /ended before it was ready/.test(log), state: state && { ...state, compiled: undefined } };
  writeFileSync(join(out, `${name}.json`), JSON.stringify({ ...row, state }, null, 1));
  const good = !problem && row.first && !["ib.adnxs.com", "own.example.com", "extra.example.com"].some((h) => row.first.through.includes(h)) && row.first.through.includes("plain.example.com") && row.offpage?.includes("ib.adnxs.com");
  console.log(`TRIAL ${name} ${offpage && !/^base|default/.test(name) ? (good ? "GOOD" : "BAD") : "-"} ${JSON.stringify(row)}`);
  return { ...row, state };
}
const p = (name) => join(work, name);
const b52 = await launch("base-default", "52", p("default52"), { waitSaved: true });
const fresh = await launch("fresh-default-noseed", "noseed", p("fresh"), { waitSaved: true });
const same = b52.state && fresh.state && Object.keys({ ...b52.state.compiled, ...fresh.state.compiled }).map((k) => [k, b52.state.compiled[k] === fresh.state.compiled[k]]);
console.log(`COMPILED ${JSON.stringify(same)}`);
copy(p("default52"), p("real52"));
await launch("base-real", "52", p("real52"), { act: MAKE_REAL, waitSaved: true });
copy(p("real52"), p("late52"));
await launch("base-late", "52", p("late52"), { act: LATE_SAVE, killAfterAct: true });
for (const app of ["7", "kept"]) {
  copy(p("real52"), p("d")); await launch(`real-${app}-first`, app, p("d"), { waitSaved: true }); await launch(`real-${app}-restart`, app, p("d"));
  copy(p("late52"), p("d")); await launch(`late-${app}`, app, p("d"));
}
copy(p("late52"), p("d")); await launch("late-52-no-update", "52", p("d"));
for (const when of [700, 1100, 1500, 1900, 2300, 2700, 3200, 5500, 6500]) { copy(p("real52"), p("d")); await launch(`kill-${when}`, "kept", p("d"), { killAt: when }); await launch(`after-kill-${when}`, "kept", p("d")); }
for (const round of [1, 2]) for (const app of ["7", "kept"]) { copy(p("default52"), p("d")); await launch(`default-cost-${app}-${round}`, app, p("d"), { many: 7, offpage: false, stay: 20_000 }); }
process.exit(0);
