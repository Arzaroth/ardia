import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import { until } from "./kill-while-deleting-lib.mjs";
import { landed, verdict } from "./kill-while-deleting.mjs";

const here = (name) => fileURLToPath(new URL(name, import.meta.url));
const unix = { skip: process.platform === "win32" ? "the script drives a Unix socket" : false, concurrency: 2 };

async function run(fault, ...more) {
  const home = mkdtempSync(join(tmpdir(), "kd-"));
  try {
    const child = spawn(process.execPath, [here("kill-while-deleting.mjs"), "--app", here("kill-while-deleting-fake.mjs"), "--jobs", "4", "--report", join(home, "report.json"), ...more], { env: { ...process.env, HOME: home, FAKE_ARDIA: fault, KILL_WHILE_DELETING_PACE: "0.25" } });
    let said = "";
    for (const stream of [child.stdout, child.stderr]) stream.on("data", (chunk) => { said += chunk; });
    const status = await new Promise((done) => { child.once("exit", done); });
    return { status, said, report: JSON.parse(readFileSync(join(home, "report.json"), "utf8")), kept: readdirSync(home).filter((name) => name.startsWith(".ardia-kill-")) };
  } finally {
    rmSync(home, { recursive: true, force: true });
  }
}

test("where a kill landed is read from what it left on disk", () => {
  assert.equal(landed({ named: true, noted: false, staged: false, whole: true }), "before the save");
  assert.equal(landed({ named: true, noted: false, staged: true, whole: true }), "during the save");
  assert.equal(landed({ named: false, noted: true, staged: false, whole: true }), "after the save");
  assert.equal(landed({ named: false, noted: true, staged: false, whole: false }), "while the data went");
  assert.equal(landed({ named: false, noted: false, staged: false, whole: false }), "after everything");
});

test("a run passes only when every kind of kill was reached and nothing failed", () => {
  const wanted = [{ scenario: "own", killed: "during the save" }];
  const hit = { scenario: "own", killed: "during the save", problems: [] };
  assert.equal(verdict([hit], wanted).status, 0);
  assert.equal(verdict([{ ...hit, scenario: "shared" }], wanted).status, 2);
  assert.equal(verdict([], wanted).status, 2);
  assert.equal(verdict([{ ...hit, problems: ["data left"] }], wanted).status, 1);
});

test("kills of the app", unix, async (t) => {
  const cases = [
    ["", 0, /0 failed/, []],
    ["data-first", 1, /the save wasn't finished, but data of (gone|guest) was already gone/, ["--only", "saving"]],
    ["forgets", 1, /cookies left: /, ["--only", "saved"]],
    ["neighbour", 1, /the neighbour's files changed: touched/, ["--only", "own saved"]],
    ["keeps-name", 1, /still mentioned in names\.json/, ["--only", "shared saved"]],
  ];
  await Promise.all(cases.map(([fault, status, said, more]) => t.test(fault || "an app that finishes noted deletions passes", async () => {
    const result = await run(fault, ...more);
    assert.equal(result.status, status, result.said);
    assert.match(result.said, said);
    assert.equal(result.kept.length, status === 1 ? 1 : 0, "the throwaway folder is kept only after a failure");
    if (status === 0) {
      const landings = new Set(result.report.results.map((one) => `${one.scenario} ${one.killed}`));
      for (const scenario of ["own", "shared"]) for (const where of ["during the save", "after the save", "while the data went"]) assert.ok(landings.has(`${scenario} ${where}`), `${scenario} ${where}\n${result.said}`);
    }
  })));
});

test("a stopped run leaves no app behind", { skip: unix.skip }, async () => {
  const home = mkdtempSync(join(tmpdir(), "kd-"));
  try {
    const child = spawn(process.execPath, [here("kill-while-deleting.mjs"), "--app", here("kill-while-deleting-fake.mjs"), "--only", "own confirmed"], { env: { ...process.env, HOME: home, KILL_WHILE_DELETING_PACE: "1" }, stdio: ["ignore", "pipe", "inherit"] });
    const apps = () => execFileSync("ps", ["-axww", "-o", "pid=,ppid=,args="], { encoding: "utf8" }).split("\n").map((line) => line.trim().split(/\s+/))
      .filter(([, parent, ...args]) => Number(parent) === child.pid && args.some((one) => one.endsWith("kill-while-deleting-fake.mjs"))).map(([pid]) => Number(pid));
    await new Promise((done) => { child.stdout.once("data", done); });
    const started = await until(() => { const found = apps(); return found.length > 0 && found; }, 20, "a running app");
    child.kill("SIGTERM");
    assert.equal(await new Promise((done) => { child.once("exit", done); }), 143);
    const ended = (pid) => { try { process.kill(pid, 0); return false; } catch (problem) { return problem.code === "ESRCH"; } };
    await until(() => started.every(ended), 5, "the end of the stopped run's apps");
  } finally {
    rmSync(home, { recursive: true, force: true });
  }
});

test("wrong usage says how to use it and starts nothing", async () => {
  const child = spawn(process.execPath, [here("kill-while-deleting.mjs"), "--app", "/nowhere"]);
  let said = "";
  child.stderr.on("data", (chunk) => { said += chunk; });
  assert.equal(await new Promise((done) => { child.once("exit", done); }), 64);
  assert.match(said, /usage: node scripts\/agent\/kill-while-deleting\.mjs/);
});
