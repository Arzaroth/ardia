#!/usr/bin/env node
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, readFileSync, rmSync, statfsSync, writeFileSync } from "node:fs";
import { availableParallelism, homedir, loadavg, totalmem } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { parseArgs } from "node:util";
import { markerProblem } from "./bench-sweep.mjs";
import { FEEL_ROWS, STALL_FLOORS_MS } from "./feel.mjs";
import { socketPathProblem } from "./gpui-driver.mjs";

const HELP = `What a person feels on an idle Mac and on one with every core busy and memory being compressed, side by side.

  node scripts/benchmarks/desktop/pressure.mjs --app <Ardia.app> [--control <Ardia.app>] [options]
    --rounds <n>         idle and pressure rounds each, in alternating order (default 3)
    --launch-runs <n>    launches per side in each round (default 3)
    --out <dir>          a folder of this run's own (default ~/ardia-scratch/pr)
    --only <phases>      native-bench phases to run (default launch,feel)
    --memory <fraction>  memory the load may hold, as a share of RAM (default 0.75, at most 1)
    --wait-quiet <min>   wait up to this long, in all, for compiles on this Mac to end (default 0: refuse at once). A
                         round that anything compiled during is thrown away and run again
    --report <dir>       print the table of an earlier run and exit

Pressure is acload.c: one busy thread per core, half of them user-interactive, plus half-compressible memory it keeps
touching. It gives memory back when macOS reports critical pressure or swap passes 4 GB, and stops for good on a
critical level that lasts 10 s, under 30 GB of free disk, after its own time limit, or when this script dies.

Refused on the owner's Mac (~/.config/ardia/owner-mac), on battery, under 30 GB of free disk and while anything
compiles. Holds the perflab lock. Ctrl-C, TERM and HUP stop the load, the bench and every app instance under --out.

Exit: 0 done, 2 a round failed, 64 usage, 69 this Mac can't run it now, 75 the perflab lock stayed busy, 130, 143, 129.`;

export const DISK_FLOOR_GB = 30;
export const SWAP_LIMIT_MB = 4096;
export const LOAD_SECONDS = 900;
export const CONDITIONS = ["idle", "pressure"];
const BUILDERS = new Set(["cargo", "rustc", "cargo-kani", "kani-compiler", "cbmc", "clang", "clang++", "ld", "ld64.lld", "ninja", "siso", "swift-frontend", "xcodebuild"]);

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "../../..");

export function refusals({ platform, ownerMac, onBattery, freeGb, builders }) {
  const out = [];
  if (platform !== "darwin") out.push("the pressure bench runs on macOS only");
  if (ownerMac) out.push("this is the owner's working Mac (~/.config/ardia/owner-mac)");
  if (onBattery) out.push("this Mac is on battery");
  if (!(freeGb >= DISK_FLOOR_GB)) out.push(`${Math.floor(freeGb)} GB of disk free, under the ${DISK_FLOOR_GB} GB floor`);
  if (builders.length) out.push(`something is compiling here (${[...new Set(builders)].join(", ")})`);
  return out;
}

export const buildersIn = (psOutput) => psOutput.split("\n").map((l) => basename(l.trim())).filter((name) => BUILDERS.has(name));

export const roundOrder = (round) => (round % 2 ? [...CONDITIONS].reverse() : [...CONDITIONS]);

export function loadPlan({ cores, memBytes, fraction }) {
  return { threads: cores, interactive: Math.ceil(cores / 2), memoryMb: Math.floor((memBytes * Math.min(1, Math.max(0, fraction))) / 1048576) };
}

export function spread(values) {
  const v = values.filter(Number.isFinite).sort((a, b) => a - b);
  if (!v.length) return null;
  const at = (q) => v[Math.min(v.length - 1, Math.ceil(v.length * q) - 1)];
  return { n: v.length, p50: at(0.5), p95: at(0.95), max: v.at(-1) };
}

const LAUNCH_ROWS = { withContent: "launch → window with its content", firstPaint: "launch → first page painted", premain: "launch → before main()" };

export function pooledRows(runs) {
  const launches = runs.flatMap((r) => r.launch ?? []);
  const feels = runs.flatMap((r) => r.feel ?? []);
  return [
    ...Object.entries(LAUNCH_ROWS).map(([k, name]) => ({ name, ...spread(launches.map((l) => l[k])) })),
    ...Object.entries(FEEL_ROWS).map(([k, name]) => ({ name, ...spread(feels.flatMap((f) => f.samples[k])) })),
    { name: "longest main-thread stall, per run", ...spread(feels.map((f) => f.stalls.longest)) },
    ...STALL_FLOORS_MS.map((floor) => ({ name: `main-thread stalls ≥ ${floor} ms, count per run`, ...spread(feels.map((f) => f.stalls.over[floor])) })),
  ];
}

export function reportTable(results) {
  const labels = Object.keys(results);
  const columns = labels.flatMap((label) => CONDITIONS.map((condition) => ({ label, condition, rows: pooledRows(results[label][condition] ?? []) })));
  const cell = (row) => (row?.n ? `${Math.round(row.p50)} / ${Math.round(row.p95)} / ${Math.round(row.max)} (${row.n})` : "—");
  const names = columns[0]?.rows.map((r) => r.name) ?? [];
  return [
    `| p50 / p95 / max (n), ms | ${columns.map((c) => `${c.label}, ${c.condition}`).join(" | ")} |`,
    `|---|${columns.map(() => "---").join("|")}|`,
    ...names.map((name, i) => `| ${name} | ${columns.map((c) => cell(c.rows[i])).join(" | ")} |`),
  ].join("\n");
}

const freeGb = (path) => {
  const fs = statfsSync(path);
  return (fs.bavail * fs.bsize) / 2 ** 30;
};

const said = (command, args) => spawnSync(command, args, { encoding: "utf8" }).stdout ?? "";

const machine = (path) => ({
  platform: process.platform,
  ownerMac: existsSync(process.env.AC_OWNER_MAC_MARKER || join(homedir(), ".config/ardia/owner-mac")),
  onBattery: said("pmset", ["-g", "batt"]).includes("'Battery Power'"),
  freeGb: freeGb(path),
  builders: buildersIn(said("ps", ["-Axo", "comm="])),
});

function readResults(out) {
  const plan = JSON.parse(readFileSync(join(out, "plan.json"), "utf8"));
  const results = Object.fromEntries(plan.labels.map((label) => [label, { idle: [], pressure: [] }]));
  for (let round = 0; round < plan.rounds; round++)
    for (const condition of CONDITIONS)
      for (const label of plan.labels) {
        const file = join(out, `${condition[0]}${round}`, label, "results.json");
        if (existsSync(file)) results[label][condition].push(JSON.parse(readFileSync(file, "utf8")));
      }
  return results;
}

const failure = (message, exitCode) => Object.assign(new Error(message), { exitCode });
const pause = (ms) => new Promise((done) => setTimeout(done, ms));

async function main() {
  const usage = (message) => {
    console.error(`pressure: ${message} (--help)`);
    process.exit(64);
  };
  let values;
  try {
    ({ values } = parseArgs({
      options: {
        app: { type: "string" }, control: { type: "string" }, out: { type: "string", default: join(homedir(), "ardia-scratch/pr") },
        rounds: { type: "string", default: "3" }, "launch-runs": { type: "string", default: "3" }, only: { type: "string", default: "launch,feel" },
        memory: { type: "string", default: "0.75" }, "wait-quiet": { type: "string", default: "0" }, report: { type: "string" }, help: { type: "boolean", short: "h" },
      },
    }));
  } catch (error) {
    usage(error.message);
  }
  if (values.help) return void console.log(HELP);
  if (values.report) return void console.log(reportTable(readResults(resolve(values.report))));
  if (!values.app) usage("--app is missing");
  const rounds = Number(values.rounds);
  const memory = Number(values.memory);
  if (!Number.isInteger(rounds) || rounds < 1) usage("--rounds wants a whole number from 1");
  if (!(memory >= 0 && memory <= 1)) usage("--memory wants a share from 0 to 1");
  const waitQuietMs = Number(values["wait-quiet"]) * 60_000;
  if (!(waitQuietMs >= 0)) usage("--wait-quiet wants minutes");
  const out = resolve(values.out);
  const unsafe = markerProblem(out) || socketPathProblem(join(out, "p0/candidate/data/launch-0"));
  if (unsafe) usage(`--out: ${unsafe}`);

  let load = null;
  let bench = null;
  let stopping = false;
  const gone = (child) => !child || child.exitCode !== null || child.signalCode !== null;
  const ended = (child, ms) => Promise.race([gone(child) ? null : new Promise((done) => child.once("exit", done)), pause(ms)]);
  const stop = async (child, ms) => {
    if (gone(child)) return;
    child.kill("SIGTERM");
    await ended(child, ms);
    if (!gone(child)) child.kill("SIGKILL");
  };
  const stopAll = async () => {
    await stop(load, 3000);
    await stop(bench, 20_000);
    if (existsSync(out)) spawnSync(process.execPath, [join(here, "bench-sweep.mjs"), "stop", "--under", out], { stdio: "inherit" });
  };
  for (const [signal, code] of [["SIGINT", 130], ["SIGTERM", 143], ["SIGHUP", 129]])
    process.on(signal, async () => {
      if (stopping) return;
      stopping = true;
      await stopAll();
      process.exit(code);
    });

  if (!process.env.PRESSURE_LOCKED) {
    bench = spawn(join(root, "scripts/agent/locked"), ["perflab", "--wait", "400", "--", process.execPath, fileURLToPath(import.meta.url), ...process.argv.slice(2)], { stdio: "inherit", env: { ...process.env, PRESSURE_LOCKED: "1" } });
    await new Promise((done) => bench.once("exit", done));
    if (!stopping) process.exit(bench.exitCode ?? 143);
    return;
  }

  mkdirSync(out, { recursive: true });
  const quietBy = Date.now() + waitQuietMs;
  const check = async () => {
    for (;;) {
      const now = machine(out);
      const problems = refusals(now);
      if (!problems.length) return;
      const onlyCompiling = !refusals({ ...now, builders: [] }).length;
      if (!onlyCompiling || Date.now() >= quietBy) throw failure(problems.join("; "), 69);
      await pause(10_000);
    }
  };
  const watchedForBuilds = async (work) => {
    const seen = new Set();
    const watch = setInterval(() => buildersIn(said("ps", ["-Axo", "comm="])).forEach((name) => seen.add(name)), 5000);
    try {
      await work();
    } finally {
      clearInterval(watch);
    }
    return [...seen];
  };
  const run = async (args) => {
    bench = spawn(process.execPath, [join(here, "native-bench.mjs"), ...args], { stdio: ["ignore", "ignore", "inherit"] });
    await new Promise((done) => bench.once("exit", done));
    if (bench.exitCode !== 0) throw failure(`native-bench exited ${bench.exitCode ?? bench.signalCode}`, 2);
  };
  const startLoad = async () => {
    const status = join(out, "load.json");
    rmSync(status, { force: true });
    const plan = loadPlan({ cores: availableParallelism(), memBytes: totalmem(), fraction: memory });
    load = spawn(join(out, "acload"), [process.pid, LOAD_SECONDS, plan.threads, plan.interactive, plan.memoryMb, SWAP_LIMIT_MB, DISK_FLOOR_GB, status].map(String), { stdio: ["ignore", "ignore", "inherit"] });
    for (const end = Date.now() + 90_000; Date.now() < end; await pause(250)) {
      if (gone(load)) throw failure(`the load stopped (exit ${load.exitCode})`, 2);
      if (existsSync(status) && JSON.parse(readFileSync(status, "utf8")).state === "ready") return;
    }
    throw failure("the load never built up pressure in 90 s", 2);
  };

  let exitCode = 0;
  try {
    await check();
    execFileSync("clang", ["-O2", "-o", join(out, "acload"), join(here, "acload.c")], { stdio: "inherit" });
    const labels = values.control ? ["control", "candidate"] : ["candidate"];
    writeFileSync(join(out, "plan.json"), JSON.stringify({ rounds, labels, memory, app: values.app, control: values.control ?? null }));
    const shared = ["--template-cache", join(out, "templates"), "--adhoc", "--only"];
    const named = (app, control) => ["--app", app, "--label", "candidate", ...(control ? ["--control", control, "--control-label", "control"] : [])];
    await run([...named(resolve(values.app), values.control && resolve(values.control)), "--out", join(out, "prep"), ...shared, `prepare,${values.only}`]);
    const prepared = (label) => join(out, "prep", label, "app/Ardia.app");
    const conditions = [];
    const measure = async (round, condition) => {
      for (;;) {
        await check();
        const dir = join(out, `${condition[0]}${round}`);
        rmSync(dir, { recursive: true, force: true });
        mkdirSync(dir);
        cpSync(join(out, "prep/.tools"), join(dir, ".tools"), { recursive: true, preserveTimestamps: true });
        if (condition === "pressure") await startLoad();
        const compiled = await watchedForBuilds(() => run([...named(prepared("candidate"), values.control && prepared("control")), "--prepared", "--runs", "1", "--launch-runs", values["launch-runs"], "--out", dir, ...shared, values.only]));
        if (!compiled.length) return;
        console.error(`pressure: ${compiled.join(", ")} ran during round ${round} (${condition}), so it is thrown away`);
        await stop(load, 3000);
        rmSync(dir, { recursive: true, force: true });
        if (Date.now() >= quietBy) throw failure("something compiled during a round", 69);
      }
    };
    for (let round = 0; round < rounds; round++)
      for (const condition of roundOrder(round)) {
        const loadBefore = loadavg()[0];
        await measure(round, condition);
        if (condition === "pressure" && gone(load)) throw failure(`the load stopped mid-round (exit ${load.exitCode})`, 2);
        const held = condition === "pressure" ? JSON.parse(readFileSync(join(out, "load.json"), "utf8")) : null;
        conditions.push({ round, condition, loadBefore, loadAfter: loadavg()[0], held });
        writeFileSync(join(out, "conditions.json"), JSON.stringify(conditions, null, 1));
        if (condition !== "pressure") continue;
        await stop(load, 3000);
        await pause(15_000);
      }
    console.log(reportTable(readResults(out)));
    for (const c of conditions.filter((c) => c.held)) console.log(`round ${c.round}: load average ${c.loadAfter.toFixed(0)}, ${c.held.compressedMb} MB in the compressor, ${c.held.swapMb} MB swap, pressure level ${c.held.pressureLevel}`);
  } catch (error) {
    console.error(`pressure: ${error.message}`);
    exitCode = error.exitCode ?? 2;
  } finally {
    if (!stopping) await stopAll();
  }
  if (!stopping) process.exit(exitCode);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) await main();
