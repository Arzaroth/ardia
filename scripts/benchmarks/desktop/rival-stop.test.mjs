import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { chmodSync, existsSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { isAlive } from "../../lib/pid.mjs";
import { stopApps } from "./rival-stop.mjs";

const PID_MODULE = new URL("../../lib/pid.mjs", import.meta.url);
const STOP_MODULE = new URL("./rival-stop.mjs", import.meta.url);
const PROCESSES_MODULE = new URL("./processes.mjs", import.meta.url);

const browser = `
  const fs = require("node:fs");
  process.on("SIGTERM", () => {
    if (process.argv[1] === "slow") setTimeout(() => process.exit(), 1000);
  });
  fs.writeFileSync("ready", "");
  setInterval(() => {}, 1000);
`;

const fixture = `
  import { execFileSync } from "node:child_process";
  import { existsSync, readFileSync, writeFileSync } from "node:fs";
  import { setTimeout } from "node:timers/promises";
  import { isAlive } from "${new URL("../../lib/pid.mjs", import.meta.url)}";
  import { onCancel, stopApps } from "${new URL("./rival-stop.mjs", import.meta.url)}";

  const mode = process.argv[1];
  execFileSync("sh", ["-c", '"$@" & echo $! > pid', "sh", process.execPath, "-e", ${JSON.stringify(browser)}, mode], { stdio: "inherit" });
  const pid = Number(readFileSync("pid"));
  onCancel(() => {
    let reads = 0;
    const app = { pid: mode === "reparented" ? 0 : pid, ownPids: () => {
      if (mode === "flaky" && ++reads <= 2) throw new Error("ps was interrupted");
      if (mode === "reparented" && ++reads > 1) return [];
      return isAlive(pid) ? [{ pid }] : [];
    } };
    try {
      stopApps([app], { termMs: mode === "slow" ? 3000 : 100, killMs: 2000, pollMs: 20 });
    } finally {
      writeFileSync("released", String(isAlive(pid)));
    }
  });
  while (!existsSync("ready")) await setTimeout(10);
  console.log("ready");
  setInterval(() => {}, 1000);
`;

for (const [signal, code, mode] of [["SIGHUP", 129, "slow"], ["SIGTERM", 143, "stubborn"], ["SIGINT", 130, "flaky"], ["SIGTERM", 143, "reparented"]]) {
  test(`${signal} waits for a ${mode} browser before releasing the lock`, { timeout: 10_000 }, async (t) => {
    const cwd = mkdtempSync(join(tmpdir(), "rival-stop-"));
    const child = spawn(process.execPath, ["--input-type=module", "-e", fixture, mode], { cwd, stdio: ["ignore", "pipe", "inherit"] });
    const pidFile = join(cwd, "pid");
    const pid = () => Number(readFileSync(pidFile));
    try {
      const exited = once(child, "exit", { signal: t.signal });
      await Promise.race([once(child.stdout, "data", { signal: t.signal }), exited]);
      child.kill(signal);
      assert.equal((await exited)[0], code);
      assert.equal(readFileSync(join(cwd, "released"), "utf8"), "false");
      assert.equal(isAlive(pid()), false);
    } finally {
      child.kill("SIGKILL");
      if (existsSync(pidFile) && isAlive(pid())) process.kill(pid(), "SIGKILL");
      rmSync(cwd, { recursive: true, force: true });
    }
  });
}

test("every bench that takes perflab cancels through rival-stop", () => {
  const root = new URL("../", import.meta.url);
  const takers = readdirSync(root, { recursive: true })
    .filter((file) => file.endsWith(".mjs") && !file.endsWith(".test.mjs"))
    .map((file) => [file, readFileSync(new URL(file, root), "utf8")])
    .filter(([, source]) => /["'`]perflab["'`],\s*["'`]--take["'`]|perflab --take/.test(source));
  for (const bench of ["desktop/energy.mjs", "desktop/xbench.mjs"]) assert.ok(takers.some(([file]) => file === bench), bench);
  for (const [, source] of takers) {
    assert.match(source, /^onCancel\(/m);
    assert.doesNotMatch(source, /process\.(?:on|once|addListener|prependListener|prependOnceListener)\(/);
    assert.match(source, /^onCancel\(\(\) => \{\n  try \{\n    stopApps\(live\);[\s\S]*?\} finally \{[^}]*releaseLock\(\);\n  \}\n\}\);/m);
    assert.match(source, /if \(lockHeld \|\| lockTaking\) releaseLock\(\);\n  \}\n\}\);/);
  }
});

test("a bench registers its browser before open and never blocks on the perflab take", () => {
  for (const bench of ["energy.mjs", "xbench.mjs"]) {
    const source = readFileSync(new URL(bench, import.meta.url), "utf8");
    const registered = source.indexOf("live.add(this)");
    assert.ok(registered !== -1 && registered < source.indexOf('execFileSync("open"'), `${bench} registers after open`);
    assert.doesNotMatch(source, /spawnSync\([^;]*"--take"/, `${bench} takes perflab with a blocking spawnSync`);
  }
});

const lateBrowser = `
  require("node:fs").writeFileSync("pid", String(process.pid));
  setTimeout(() => process.exit(), 15000);
`;

const launching = `
  import { spawn } from "node:child_process";
  import { existsSync, readFileSync, writeFileSync } from "node:fs";
  import { isAlive } from "${PID_MODULE}";
  import { onCancel, stopApps } from "${STOP_MODULE}";

  spawn("sh", ["-c", '(sleep 1; exec "$0" -e "$1") &', process.execPath, ${JSON.stringify(lateBrowser)}], { stdio: "ignore" });
  const app = { launching: true, ownPids: () => (existsSync("pid") ? [{ pid: Number(readFileSync("pid")) }] : []) };
  onCancel(() => {
    try {
      stopApps([app], { termMs: 2000, killMs: 1000, pollMs: 20, launchMs: 4000 });
    } finally {
      writeFileSync("released", existsSync("pid") ? String(isAlive(Number(readFileSync("pid")))) : "never appeared");
    }
  });
  console.log("ready");
  setInterval(() => {}, 1000);
`;

const reapers = new Map();

function scratch(t, prefix) {
  const cwd = mkdtempSync(join(tmpdir(), prefix));
  t.after(() => {
    reapers.get(cwd)?.kill("SIGKILL");
    for (const file of ["pid", "grandchild"]) {
      const path = join(cwd, file);
      if (existsSync(path) && isAlive(Number(readFileSync(path)))) process.kill(Number(readFileSync(path)), "SIGKILL");
    }
    reapers.delete(cwd);
    rmSync(cwd, { recursive: true, force: true });
  });
  return cwd;
}

function reap(cwd, child) {
  reapers.set(cwd, child);
}

test("a browser that is still launching when the cancel arrives is stopped once it shows up", { timeout: 15_000 }, async (t) => {
  const cwd = scratch(t, "rival-launching-");
  const child = spawn(process.execPath, ["--input-type=module", "-e", launching], { cwd, stdio: ["ignore", "pipe", "inherit"] });
  reap(cwd, child);
  const exited = once(child, "exit", { signal: t.signal });
  await Promise.race([once(child.stdout, "data", { signal: t.signal }), exited]);
  child.kill("SIGTERM");
  assert.equal((await exited)[0], 143);
  assert.equal(readFileSync(join(cwd, "released"), "utf8"), "false");
});

test("a pid that now belongs to another process is not signalled", { timeout: 15_000 }, async (t) => {
  const cwd = scratch(t, "rival-reuse-");
  const stranger = spawn(process.execPath, ["-e", `
    process.on("SIGTERM", () => require("node:fs").appendFileSync("signals", "TERM\\n"));
    console.log("ready");
    setInterval(() => {}, 1000);
  `], { cwd, stdio: ["ignore", "pipe", "inherit"] });
  t.after(() => stranger.kill("SIGKILL"));
  await once(stranger.stdout, "data", { signal: t.signal });
  const origin = 1_700_000_000_000;
  let reads = 0;
  const table = () => [{ pid: stranger.pid, ppid: 1, started: origin + (++reads > 1 ? 60_000 : 0), command: "browser" }];
  const left = stopApps([{ ownPids: () => [{ pid: stranger.pid }] }], { termMs: 300, killMs: 300, pollMs: 20, table });
  assert.deepEqual(left, []);
  const died = await once(stranger, "exit", { signal: AbortSignal.timeout(500) }).then(() => true, () => false);
  assert.equal(died, false);
  assert.equal(readFileSync(join(cwd, "signals"), "utf8"), "TERM\n");
});

const slowLock = `#!/bin/sh
case "$*" in
  *--take*) sleep 60 & echo $! > grandchild; wait ;;
  *--release*) echo "$*" >> released ;;
esac
`;

const pendingTake = `
  import { spawnSync } from "node:child_process";
  import { existsSync } from "node:fs";
  import { setTimeout } from "node:timers/promises";
  import { onCancel, runCancellable, stopApps } from "${STOP_MODULE}";

  let lockHeld = false;
  let lockTaking = false;
  onCancel(() => {
    try {
      stopApps([]);
    } finally {
      if (lockHeld || lockTaking) spawnSync("./locked", ["perflab", "--release", "bench"]);
    }
  });
  lockTaking = true;
  const taken = runCancellable("./locked", ["perflab", "--take", "bench", "--wait", "590"]);
  while (!existsSync("grandchild")) await setTimeout(10);
  console.log("ready");
  lockHeld = (await taken).status === 0;
  lockTaking = false;
`;

test("a cancel while perflab is being taken ends the take at once and gives back what it may have granted", { timeout: 15_000 }, async (t) => {
  const cwd = scratch(t, "rival-take-");
  writeFileSync(join(cwd, "locked"), slowLock);
  chmodSync(join(cwd, "locked"), 0o755);
  const child = spawn(process.execPath, ["--input-type=module", "-e", pendingTake], { cwd, stdio: ["ignore", "pipe", "inherit"] });
  reap(cwd, child);
  const exited = once(child, "exit", { signal: t.signal });
  await Promise.race([once(child.stdout, "data", { signal: t.signal }), exited]);
  const sent = Date.now();
  child.kill("SIGTERM");
  assert.equal((await exited)[0], 143);
  assert.ok(Date.now() - sent < 3000, `the cancel took ${Date.now() - sent} ms`);
  assert.match(readFileSync(join(cwd, "released"), "utf8"), /perflab --release bench/);
  assert.equal(isAlive(Number(readFileSync(join(cwd, "grandchild")))), false);
});

const hungPs = `#!/bin/sh
exec sleep 30
`;

function withHungPs(t, prefix) {
  const cwd = scratch(t, prefix);
  writeFileSync(join(cwd, "ps"), hungPs);
  chmodSync(join(cwd, "ps"), 0o755);
  return { cwd, env: { ...process.env, PATH: `${cwd}:${process.env.PATH}` } };
}

test("a ps that never answers fails its read instead of holding the caller", { timeout: 20_000 }, (t) => {
  const { cwd, env } = withHungPs(t, "rival-ps-");
  const probe = `
    import { processRows, processTable } from "${PROCESSES_MODULE}";
    const started = Date.now();
    let threw = false;
    try {
      processRows({ timeoutMs: 300 });
    } catch {
      threw = true;
    }
    const table = processTable({ timeoutMs: 300 });
    console.log(JSON.stringify({ threw, table, ms: Date.now() - started }));
  `;
  const run = spawnSync(process.execPath, ["--input-type=module", "-e", probe], { cwd, env, encoding: "utf8", timeout: 10_000 });
  assert.equal(run.status, 0, run.stderr || "ps blocked the read");
  const result = JSON.parse(run.stdout);
  assert.deepEqual([result.threw, result.table], [true, []]);
  assert.ok(result.ms < 5000, `${result.ms} ms`);
});

const hungCancel = `
  import { execFileSync } from "node:child_process";
  import { existsSync, readFileSync, writeFileSync } from "node:fs";
  import { setTimeout } from "node:timers/promises";
  import { isAlive } from "${PID_MODULE}";
  import { processRows } from "${PROCESSES_MODULE}";
  import { onCancel, stopApps } from "${STOP_MODULE}";

  execFileSync("sh", ["-c", '"$@" & echo $! > pid', "sh", process.execPath, "-e", ${JSON.stringify(browser)}, "slow"], { stdio: "inherit" });
  const pid = Number(readFileSync("pid"));
  const app = { pid, ownPids: () => processRows({ timeoutMs: 300 }).filter((row) => row.pid === pid) };
  onCancel(() => {
    try {
      stopApps([app], { termMs: 3000, killMs: 2000, pollMs: 20 });
    } finally {
      writeFileSync("released", String(isAlive(pid)));
    }
  });
  while (!existsSync("ready")) await setTimeout(10);
  console.log("ready");
  setInterval(() => {}, 1000);
`;

test("a cancel with a hung ps still stops the browser and finishes", { timeout: 20_000 }, async (t) => {
  const { cwd, env } = withHungPs(t, "rival-hung-");
  const child = spawn(process.execPath, ["--input-type=module", "-e", hungCancel], { cwd, env, stdio: ["ignore", "pipe", "inherit"] });
  reap(cwd, child);
  const exited = once(child, "exit", { signal: t.signal });
  await Promise.race([once(child.stdout, "data", { signal: t.signal }), exited]);
  const sent = Date.now();
  child.kill("SIGINT");
  assert.equal((await exited)[0], 130);
  assert.ok(Date.now() - sent < 10_000, `the cancel took ${Date.now() - sent} ms`);
  assert.equal(readFileSync(join(cwd, "released"), "utf8"), "false");
});
