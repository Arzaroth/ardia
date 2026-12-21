import { readFileSync } from "node:fs";
import { gpuiOps } from "./gpui-driver.mjs";

export const FEEL_PHASE = "feel";

export const FEEL = { tabs: 12, keys: 16, newTabs: 6, switches: 12, toggles: 8, swipes: 8, scrolls: 8, windowMs: 900, quietMs: 40, settleMs: 350 };

export const FEEL_ROWS = {
  key: "key press → pixels",
  newTab: "⌘T → pixels",
  tabSwitch: "tab switch → page shown",
  sidebar: "⌘S sidebar toggle → pixels",
  sidebarGap: "sidebar toggle: worst frame gap",
  swipe: "profile swipe → pixels",
  swipeGap: "profile swipe: worst frame gap",
  scroll: "page scroll → page moved",
  scrollGap: "page scroll: worst frame gap",
};

export const STALL_FLOORS_MS = [100, 250, 1000];

export function firstPresent(presents, at, { windowMs = FEEL.windowMs, quietMs = FEEL.quietMs } = {}) {
  if (presents.some((p) => p > at - quietMs && p <= at)) return { ms: NaN, noisy: true };
  const next = presents.find((p) => p > at);
  return { ms: next !== undefined && next - at <= windowMs * 10 ? next - at : NaN, noisy: false };
}

export function worstGap(times, at, windowMs = FEEL.windowMs) {
  const inside = times.filter((t) => t > at && t <= at + windowMs);
  if (inside.length < 3) return NaN;
  return inside.slice(1).reduce((worst, t, i) => Math.max(worst, t - inside[i]), 0);
}

export function stallsOf(turns, from) {
  const ms = turns.filter(([start]) => start >= from).map(([, length]) => length);
  return { longest: ms.length ? Math.max(...ms) : NaN, over: Object.fromEntries(STALL_FLOORS_MS.map((floor) => [floor, ms.filter((m) => m >= floor).length])) };
}

export function feelSamples({ actions, presents, turns, from }) {
  const samples = Object.fromEntries(Object.keys(FEEL_ROWS).map((k) => [k, []]));
  let noisy = 0;
  for (const action of actions) {
    if (Number.isFinite(action.ms)) samples[action.kind].push(action.ms);
    if (Number.isFinite(action.gap)) samples[`${action.kind}Gap`].push(action.gap);
    if (!action.presents) continue;
    const first = firstPresent(presents, action.at);
    if (first.noisy) noisy++;
    else samples[action.kind].push(first.ms);
    if (action.gaps) samples[`${action.kind}Gap`].push(worstGap(presents, action.at));
  }
  return { samples, noisy, lost: Object.values(samples).flat().filter((x) => !Number.isFinite(x)).length, stalls: stallsOf(turns, from) };
}

const RECORD_PAGE = `(() => { __ac.rafs = []; __ac.scrolls = []; addEventListener("scroll", () => __ac.scrolls.push(Date.now()), { capture: true, passive: true });
  (function next() { __ac.rafs.push(Date.now()); if (__ac.rafs.length < 20000) requestAnimationFrame(next); })(); return true; })()`;
const READ_PAGE = "JSON.stringify([__ac.scrolls, __ac.rafs])";

export async function feelRun({ Instance, freshDir, openTabs, tabIds, readTurns, sleep, log, loadavg }, side, i) {
  const app = new Instance(side, freshDir(side, `feel-${i}`));
  app.turns = true;
  app.presents = true;
  const actions = [];
  const key = async (kind, keys, extra = {}) => {
    const at = Date.now();
    await app.ctl.must("input", { actions: [{ type: "key", key: keys }] });
    actions.push({ kind, at, presents: true, ...extra });
  };
  const quiet = (keys) => app.ctl.must("input", { actions: [{ type: "key", key: keys }] });
  try {
    await app.launch();
    await app.pageState("id=seed", 60_000, (s) => s.fcp);
    await openTabs(app, 1, FEEL.tabs);
    await sleep(3000);
    const from = Date.now();
    const tabs = (await tabIds(app)).filter(([, url]) => url.includes("/static?id=t"));
    for (let k = 0; k < FEEL.switches; k++) {
      const [id, url] = tabs[(k * 5 + 2) % tabs.length];
      const marker = `id=${url.match(/id=(t\d+)/)[1]}`;
      const before = (await app.cdp.state(await app.cdp.find(marker)))?.shown?.length ?? 0;
      const at = await gpuiOps.switchTo(app.ctl, id);
      const shown = (await app.pageState(marker, 15_000, (s) => (s.shown?.length ?? 0) > before))?.shown.at(-1);
      actions.push({ kind: "tabSwitch", at, ms: shown ? shown[1] - at : NaN });
      await sleep(FEEL.settleMs);
    }
    const marker = `id=${(await gpuiOps.focusedWindow(app.ctl)).tabs.find((t) => t.active)?.url.match(/id=(t\d+)/)?.[1] ?? "seed"}`;
    const page = (await app.cdp.find(marker)) ?? (await app.cdp.find("id=seed"));
    await app.cdp.send(page, "Runtime.evaluate", { expression: RECORD_PAGE });
    for (let k = 0; k < FEEL.scrolls; k++) {
      const point = { type: "scroll", native: true, x: 900, y: 500, dx: 0 };
      const dy = k % 2 ? 60 : -60;
      const at = Date.now();
      await app.ctl.must("input", { actions: [{ ...point, dy, phase: "began" }, ...Array.from({ length: 8 }, () => ({ ...point, dy, phase: "changed" })), { ...point, dy: 0, phase: "ended" }] });
      actions.push({ kind: "scroll", at });
      await sleep(FEEL.windowMs);
    }
    const read = await app.cdp.send(page, "Runtime.evaluate", { expression: READ_PAGE, returnByValue: true });
    const [scrolls, rafs] = JSON.parse(read.result.value);
    for (const action of actions.filter((a) => a.kind === "scroll")) {
      action.ms = (scrolls.find((t) => t >= action.at) ?? NaN) - action.at;
      action.gap = worstGap(rafs, action.at);
    }
    for (let k = 0; k < FEEL.toggles; k++) {
      await key("sidebar", "cmd-s", { gaps: true });
      await sleep(FEEL.windowMs);
    }
    for (let k = 0; k < FEEL.swipes; k++) {
      const at = Date.now();
      await gpuiOps.swipeSidebar(app.ctl, k % 2 ? 300 : -300);
      actions.push({ kind: "swipe", at, presents: true, gaps: true });
      await sleep(FEEL.windowMs + 200);
    }
    for (let k = 0; k < FEEL.newTabs; k++) {
      await key("newTab", "cmd-t");
      await sleep(FEEL.settleMs * 2);
      if (k < FEEL.newTabs - 1) {
        await quiet("escape");
        await sleep(FEEL.settleMs);
      }
    }
    for (let k = 0; k < FEEL.keys; k++) {
      await key("key", "abcdefgh"[k % 8]);
      await sleep(FEEL.settleMs);
    }
    const turns = await readTurns(app);
    const presents = readFileSync(`${app.dataDir}/bench-turns.txt.presents`, "utf8").split("\n").filter(Boolean).map(Number);
    const run = { ...feelSamples({ actions, presents, turns, from }), load: Math.round(loadavg()[0] * 10) / 10 };
    log(`${side.tag}feel ${i}:`, JSON.stringify({ longest: run.stalls.longest, over: run.stalls.over, noisy: run.noisy, lost: run.lost, load: run.load }));
    side.results.feel.push(run);
  } finally {
    await app.done();
  }
}
