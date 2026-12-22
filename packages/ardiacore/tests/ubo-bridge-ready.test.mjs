import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import vm from "node:vm";

import { OfflineError, patchedUblock } from "../../../scripts/lib/ublock-pinned.mjs";

const scripts = readFileSync(new URL("../../../crates/ardia-app/src/content_blocker/scripts.rs", import.meta.url), "utf8");
const ORIGIN = "chrome-extension://blockjmkbacgjkknlgpkjjiijinjdanf";
const PRELUDE = /const PRELUDE: &str = r#"([\s\S]*?)"#;/.exec(scripts)?.[1];
const HOLD_QUESTION = /pub const LISTS_SETTLED: &str = "(.*)";/.exec(scripts)?.[1];
const UBO_SCRIPT = new URL("../../../crates/ardia-app/resources/ubo.sh", import.meta.url);
const LEFT_MS = 5000;

function clock() {
  let now = 0;
  let next = 1;
  const timers = new Map();
  const settle = () => new Promise((done) => setImmediate(done));
  return {
    now: () => now,
    Date: { now: () => now },
    setTimeout: (run, ms = 0) => {
      const id = next++;
      timers.set(id, { at: now + Math.max(0, ms), id, run });
      return id;
    },
    clearTimeout: (id) => timers.delete(id),
    at: (ms, run) => {
      const id = next++;
      timers.set(id, { at: ms, id, run });
    },
    async runUntil(done) {
      for (let step = 0; step < 100000; step++) {
        await settle();
        if (done()) return;
        const due = [...timers.values()].sort((a, b) => a.at - b.at || a.id - b.id)[0];
        if (!due) return;
        timers.delete(due.id);
        now = Math.max(now, due.at);
        due.run();
      }
      throw new Error("the bridge kept polling past the step budget");
    },
  };
}

async function bridge(background, { leftMs = LEFT_MS, time = clock(), before = () => {}, blocking = false, stored = {}, reload = () => Promise.resolve({}), page = {} } = {}) {
  assert.ok(PRELUDE, "scripts.rs has PRELUDE");
  let reply;
  const messaging = {
    send: (channel, message) => message.what === "reloadAllFilters" ? reload() : Promise.resolve(message.what === "getWhitelist" ? { whitelist: ["example.com"] } : {}),
  };
  const chrome = {
    extension: { getBackgroundPage: () => background.page },
    runtime: { lastError: undefined },
    storage: {
      local: {
        get: (key, done) => done(key in stored ? { [key]: stored[key] } : {}),
        set: (value, done) => done(Object.assign(stored, value) && undefined),
        remove: (key, done) => done(delete stored[key] && undefined),
      },
    },
  };
  const context = vm.createContext({
    chrome,
    post: (kind, payload) => {
      reply = JSON.parse(payload);
    },
    location: { origin: ORIGIN, href: `${ORIGIN}/blank.html` },
    self: Object.assign(page, { vAPI: { messaging } }),
    vAPI: { messaging },
    setTimeout: time.setTimeout,
    clearTimeout: time.clearTimeout,
    Promise,
    Error,
    Date: time.Date,
    Math,
    JSON,
    String,
  });
  const code = PRELUDE.replace("%FAILING%", "false")
    .replace("%OFF%", '"/^(?:ardia-blocking-off|)/"')
    .replace("%ORIGIN%", JSON.stringify(ORIGIN))
    .replace("%LEFT%", String(leftMs))
    .replace("%RELOAD%", "4000")
    .replace("%BLOCKING%", String(blocking))
    .replace("%EXPRESSION%", blocking ? HOLD_QUESTION : "trusted().then((t) => t.whitelist)");
  before(time);
  vm.runInContext(code, context);
  await time.runUntil(() => reply !== undefined);
  assert.ok(reply, "the bridge posted a result");
  return { reply, at: time.now() };
}

const never = () => new Promise(() => {});

test("the bridge answers once uBlock Origin filters, even while its start sequence never finishes", async () => {
  const stalledAfterFiltering = { page: { "µBlock": { readyToFilter: true, isReadyPromise: never() } } };
  const { reply, at } = await bridge(stalledAfterFiltering);
  assert.deepEqual(reply, { value: ["example.com"] });
  assert.equal(at, 0, "no virtual time passes before it answers");
});

test("the bridge answers when uBlock Origin starts filtering partway through the wait", async () => {
  const ublock = { readyToFilter: false, isReadyPromise: never() };
  const { reply, at } = await bridge({ page: { "µBlock": ublock } }, {
    before: (time) => time.at(60, () => {
      ublock.readyToFilter = true;
    }),
  });
  assert.deepEqual(reply, { value: ["example.com"] });
  assert.ok(at >= 60 && at < 100, `answered at ${at} ms, one poll after uBO began filtering`);
});

test("the bridge follows a uBlock Origin that restarted into a new background page", async () => {
  const background = { page: { "µBlock": { readyToFilter: false, isReadyPromise: never() } } };
  const { reply, at } = await bridge(background, {
    before: (time) => time.at(60, () => {
      background.page = { "µBlock": { readyToFilter: false, isReadyPromise: Promise.resolve() } };
    }),
  });
  assert.deepEqual(reply, { value: ["example.com"] });
  assert.ok(at < LEFT_MS, `answered at ${at} ms, before the deadline`);
});

test("a uBlock Origin that never starts filtering still times out at the deadline instead of hanging", async () => {
  const neverReady = { page: { "µBlock": { readyToFilter: false, isReadyPromise: never() } } };
  const stalled = await bridge(neverReady, { leftMs: 80 });
  assert.deepEqual(stalled.reply, { error: "uBlock Origin: timed out" });
  assert.equal(stalled.at, 80);
  const missing = await bridge({ page: null }, { leftMs: 80 });
  assert.deepEqual(missing.reply, { error: "uBlock Origin: timed out" });
  assert.equal(missing.at, 80);
});

test("a uBlock Origin whose start failed before it could filter reports the failure", async () => {
  const failed = Promise.reject(new Error("start failed"));
  failed.catch(() => {});
  const broken = { page: { "µBlock": { readyToFilter: false, isReadyPromise: failed } } };
  const { reply, at } = await bridge(broken);
  assert.deepEqual(reply, { error: "start failed" });
  assert.equal(at, 0);
});

const filteringOnly = () => ({ readyToFilter: true, isReadyPromise: never(), supportStats: { allReadyAfter: "?" } });

test("settings answer once the filters are loaded, waiting pages once the start is complete", async () => {
  const page = { "µBlock": filteringOnly() };
  const settings = await bridge({ page });
  assert.deepEqual(settings.reply, { value: ["example.com"] });
  assert.equal(settings.at, 0);
  const pages = await bridge({ page }, { blocking: true, leftMs: 80 });
  assert.deepEqual(pages.reply, { value: true }, "filters loaded, start not complete");
  assert.equal(pages.at, 80);
  const starting = { "µBlock": { ...filteringOnly(), readyToFilter: false } };
  assert.deepEqual((await bridge({ page: starting }, { blocking: true, leftMs: 80 })).reply, { value: false });
  assert.deepEqual((await bridge({ page: null }, { blocking: true, leftMs: 80 })).reply, { value: false });
});

test("waiting pages go within one look after uBlock Origin completes its start", async () => {
  const ublock = filteringOnly();
  const { reply, at } = await bridge({ page: { "µBlock": ublock } }, {
    blocking: true,
    before: (time) => time.at(63, () => {
      ublock.supportStats.allReadyAfter = "63 ms";
    }),
  });
  assert.deepEqual(reply, { value: null });
  assert.ok(at >= 63 && at <= 73, `answered at ${at} ms`);
});

test("the answer for waiting pages goes out before any timer that runs after uBlock Origin's start", async () => {
  let started;
  const ublock = { ...filteringOnly(), isReadyPromise: new Promise((done) => { started = done; }) };
  const { reply, at } = await bridge({ page: { "µBlock": ublock } }, {
    blocking: true,
    before: (time) => time.at(63, () => {
      ublock.supportStats.allReadyAfter = "63 ms";
      started();
    }),
  });
  assert.deepEqual(reply, { value: null });
  assert.equal(at, 63, "no timer ran between the start and the answer");
});

test("waiting pages also wait for a filter-list reload that an earlier start left open", async () => {
  const ublock = { ...filteringOnly(), supportStats: { allReadyAfter: "5 ms" } };
  const stored = { ardiaReloadPending: "from the start before" };
  const { reply } = await bridge({ page: { "µBlock": ublock } }, { blocking: true, stored });
  assert.deepEqual(reply, { value: null });
  assert.deepEqual(stored, {}, "it answered while the reload was still open");
});

async function startWithAnOpenReload(reloadMs, { samePage }) {
  const pieceMs = Number(/pub const BLOCKING_ASKED_FOR_MS: u64 = (\d+);/.exec(scripts)?.[1]);
  const pauseMs = 250;
  const time = clock();
  const stored = { ardiaReloadPending: "from the start before" };
  const ublock = { ...filteringOnly(), supportStats: { allReadyAfter: "5 ms" } };
  let running = null;
  let reloads = 0;
  const reload = () => {
    running ??= new Promise((done) => {
      reloads += 1;
      time.setTimeout(() => {
        running = null;
        done({});
      }, reloadMs);
    });
    return running;
  };
  const shared = {};
  while (time.now() < 45_000) {
    const { reply } = await bridge({ page: { "µBlock": ublock } }, { blocking: true, leftMs: pieceMs, time, stored, reload, page: samePage ? shared : {} });
    if (reply.value === null) return { reloads, stored, at: time.now() };
    assert.deepEqual(reply, { value: true });
    let rested = false;
    time.setTimeout(() => {
      rested = true;
    }, pauseMs);
    await time.runUntil(() => rested);
  }
  return { reloads, stored, at: Infinity };
}

test("asking in pieces takes up an open reload once, whatever it takes", async () => {
  for (const samePage of [true, false]) {
    for (let reloadMs = 1000; reloadMs < 16_000; reloadMs += 250) {
      const { reloads, stored, at } = await startWithAnOpenReload(reloadMs, { samePage });
      assert.equal(reloads, 1, `${reloads} reloads for one of ${reloadMs} ms`);
      assert.deepEqual(stored, {}, `the mark of a reload of ${reloadMs} ms stayed`);
      assert.ok(at >= reloadMs && at < reloadMs + 1000, `a reload of ${reloadMs} ms ended the wait at ${at} ms`);
    }
  }
});

test("the pinned uBlock Origin looks at requests before it reports its start, and nothing waits in between", { timeout: 180_000 }, async (t) => {
  let built;
  try {
    built = await patchedUblock(UBO_SCRIPT);
  } catch (error) {
    if (error instanceof OfflineError) return t.skip(error.message);
    throw error;
  }
  try {
    const source = (file) => readFileSync(new URL(`js/${file}`, built.ext), "utf8");
    assert.match(source("background.js"), /\ballReadyAfter: '\?',/, "allReadyAfter starts as '?'");
    const start = source("start.js");
    const listens = start.indexOf("\n    webRequest.start();\n");
    const reports = start.indexOf("\n    µb.supportStats.allReadyAfter = ");
    const ends = start.indexOf("\n})();", listens);
    assert.ok(start.indexOf("\n    µb.readyToFilter = true;\n") < listens, "it filters before it looks at requests");
    assert.ok(listens > 0 && listens < reports && reports < ends, "it reports its start after it looks at requests");
    assert.equal(start.split("allReadyAfter = ").length, 2, "it reports its start in one place");
    assert.doesNotMatch(start.slice(listens, ends), /\bawait\b/, "its start ends in the turn it reports");
  } finally {
    built.remove();
  }
});
