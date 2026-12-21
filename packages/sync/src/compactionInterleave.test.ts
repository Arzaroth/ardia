import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { Clock } from "./hlc.ts";
import { syncScope } from "./scope.ts";
import { emptyScope, type Adapter, type Listing, type ScopeOptions, type ScopeState, type Transport } from "./scopeState.ts";

const text = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8");

test("the compaction model is wired to the on-demand checks and its mutation", () => {
  const modelFiles = ["SnapshotPrune.tla", "SnapshotPrune.cfg", "SnapshotChain.cfg", "IdleRemovesSnapshots.cfg"];
  const missing = modelFiles.filter((file) => !existsSync(new URL(`../model/${file}`, import.meta.url)));
  assert.deepEqual(missing, [], "sync compaction has no model check: these files are missing from packages/sync/model");
  const spec = text("../model/SnapshotPrune.tla");
  for (const name of ["Recoverable", "VectorsHonest"]) assert.match(spec, new RegExp(`^${name} ==`, "m"), name);
  const scripts = (JSON.parse(text("../package.json")) as { scripts: Record<string, string> }).scripts;
  const configs = new Map([
    ["model", ["SnapshotPrune.cfg", "SnapshotChain.cfg"]],
    ["model:mutation", ["IdleRemovesSnapshots.cfg"]],
  ]);
  for (const [script, files] of configs) {
    for (const file of files) {
      assert.ok(scripts[script]?.includes(`model/${file}`), `${script} runs ${file}`);
      const config = text(`../model/${file}`);
      assert.match(config, /^SPECIFICATION Spec$/m, file);
      for (const name of ["TypeOK", "Recoverable", "VectorsHonest"]) assert.match(config, new RegExp(`^\\s+${name}$`, "m"), `${file} checks ${name}`);
      assert.match(config, new RegExp(`IdleRemovesSnapshots = ${script === "model" ? "FALSE" : "TRUE"}`), file);
    }
  }
  assert.match(scripts["model"] ?? "", /tla-ts@\d+\.\d+\.\d+/);
});

const SCOPE = "s";

function prng(seed: number) {
  let a = seed + 0x9e3779b9;
  return (n: number) => {
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return Math.floor((((t ^ (t >>> 14)) >>> 0) / 4294967296) * n);
  };
}

const keysIn = (payload: string) => {
  const file = JSON.parse(payload) as { kind: string; ops?: { k: string }[]; records?: Record<string, unknown> };
  return file.kind === "log" ? (file.ops ?? []).map((op) => op.k) : Object.keys(file.records ?? {});
};

function listingOf(files: Map<string, string>, known: string[]): Listing {
  const seen = new Set(known);
  return { files: [...files].filter(([id]) => !seen.has(id)).map(([id, payload]) => ({ id, payload })), pending: [], damaged: [], present: [...files.keys()] };
}

class Lab {
  files = new Map<string, string>();
  durable = new Set<string>();
  counter = 0;
  tick = 1_000_000;
  open = false;
  waiting = new Map<string, () => void>();
  removed = 0;
  violations: string[] = [];
  async pause(device: string) {
    this.tick++;
    if (!this.open) await new Promise<void>((resolve) => this.waiting.set(device, resolve));
  }
  transport(device: string): Transport {
    return {
      write: async (_scope, payload) => {
        await this.pause(device);
        const id = `f${++this.counter}`;
        this.files.set(id, payload);
        for (const key of keysIn(payload)) this.durable.add(key);
        return id;
      },
      read: async (_scope, known) => {
        await this.pause(device);
        return listingOf(this.files, known);
      },
      remove: async (_scope, ids) => {
        await this.pause(device);
        for (const id of ids) this.files.delete(id);
        this.removed += ids.length;
        const lost = await this.lost(this.durable);
        if (lost.length) this.violations.push(`after ${device} removed ${ids.length} files: a new device can't rebuild ${lost.join(", ")} from the ${this.files.size} left`);
      },
    };
  }
  async lost(expected: Set<string>) {
    const files = new Map(this.files);
    const readOnly: Transport = { write: async () => null, read: async (_scope, known) => listingOf(files, known), remove: async () => {} };
    const joiner = new Peer("joiner", this, {});
    await joiner.sync(readOnly);
    return [...expected].filter((key) => !joiner.store.has(key));
  }
}

class Peer {
  store = new Map<string, unknown>();
  state: ScopeState = emptyScope();
  clock: Clock;
  readonly id: string;
  readonly lab: Lab;
  readonly options: ScopeOptions;
  constructor(id: string, lab: Lab, options: ScopeOptions) {
    this.id = id;
    this.lab = lab;
    this.options = options;
    this.clock = new Clock(id, null, () => lab.tick);
  }
  adapter(): Adapter {
    return {
      prefix: "x:",
      extract: () => ({ values: new Map(this.store) }),
      apply: (visible, changed) => {
        for (const key of changed) visible.has(key) ? this.store.set(key, visible.get(key)) : this.store.delete(key);
      },
    };
  }
  sync(transport: Transport = this.lab.transport(this.id)) {
    return syncScope({ scope: SCOPE, state: this.state, transport, adapters: [this.adapter()], clock: this.clock, device: this.id, now: () => this.lab.tick, options: this.options });
  }
}

const nextTurn = () => new Promise<void>((resolve) => setImmediate(resolve));

async function interleave(seed: number) {
  const pick = prng(seed);
  const lab = new Lab();
  const options: ScopeOptions = { pruneGrace: 0, compactInterval: 0, compactAfterFiles: seed % 4 < 2 ? 0 : 1, compactLogShare: seed % 2 ? 0 : 0.25 };
  const peers = Array.from({ length: seed % 3 === 2 ? 3 : 2 }, (_, i) => new Peer(`dev${i}`, lab, options));
  const written = new Set<string>();
  const done = new Set<string>();
  const failures: unknown[] = [];
  const script = async (peer: Peer) => {
    for (let round = 0; round < 3; round++) {
      if (round < 2) {
        const key = `x:${peer.id}-${round}`;
        peer.store.set(key, round);
        written.add(key);
      }
      await peer.sync();
    }
  };
  for (const peer of peers) script(peer).then(() => done.add(peer.id), (error: unknown) => (failures.push(error), done.add(peer.id)));
  for (let steps = 0; done.size < peers.length && failures.length === 0 && lab.violations.length === 0; steps++) {
    assert.ok(steps < 2000, `seed ${seed}: the devices never finished`);
    while (lab.waiting.size + done.size < peers.length) await nextTurn();
    const ready = [...lab.waiting.keys()].sort();
    const next = ready[pick(ready.length)]!;
    const release = lab.waiting.get(next)!;
    lab.waiting.delete(next);
    release();
    await nextTurn();
  }
  if (failures.length) throw failures[0];
  assert.deepEqual(lab.violations, []);
  lab.open = true;
  for (let round = 0; round < 2; round++) for (const peer of peers) await peer.sync();
  const lost = await lab.lost(new Set([...lab.durable, ...written]));
  assert.deepEqual([...lab.violations, ...lost], [], `after every device synced, ${lab.files.size} files are left`);
  return lab.removed;
}

test("devices compacting and pruning in any interleaving never leave a new device short of a published write", async () => {
  let removed = 0;
  for (let seed = 0; seed < 600; seed++) {
    try {
      removed += await interleave(seed);
    } catch (error) {
      throw new Error(`seed ${seed}: ${error instanceof Error ? error.message : String(error)}`, { cause: error });
    }
  }
  assert.ok(removed > 600, `only ${removed} files were ever removed, so pruning was barely exercised`);
});
