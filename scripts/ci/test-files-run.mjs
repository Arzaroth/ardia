import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join, posix } from "node:path";
import { fileURLToPath } from "node:url";

export const REPO = fileURLToPath(new URL("../../", import.meta.url));
const FIXTURES = "scripts/engine/linux-fixtures.sh";
const FIXTURE_DIRS = {
  chromium: "engine/chromium/src/chrome/browser/ardia/tests",
  patches: "engine/patches/build/tests",
  desktop: "engine/ardiacore-desktop/tests",
  module: "engine/ardiacore-linux/tests",
};
const NATIVE = /\.(?:cc|cpp|cxx|c|mm|m)$/;
const NATIVE_NAMES = /[\w./+-]+\.(?:cc|cpp|cxx|c|mm|m)\b/g;
const RUNS_PYTHON = /(?:^|\s|\/)python3?(?=\s|$)/;

const isPythonTest = (path) => /^(?:test_.*|.*_test|.*\.test)\.py$/.test(posix.basename(path));
const isNativeTest = (path) => NATIVE.test(path) && (/(?:^|\/)tests?\//.test(path) || /_(?:unit|browser)?tests?\.\w+$/.test(path));
export const isStandaloneTest = (path) => /^(?:engine|scripts|crates)\//.test(path) && (isPythonTest(path) || isNativeTest(path));

export function repository(root = REPO) {
  const listed = spawnSync("git", ["ls-files", "-z", "--cached", "--others", "--exclude-standard"], { cwd: root, encoding: "utf8", maxBuffer: 1 << 28 });
  if (listed.status !== 0) throw new Error(listed.stderr);
  const texts = new Map();
  return {
    files: new Set(listed.stdout.split("\0").filter(Boolean)),
    read(path) {
      if (!texts.has(path)) texts.set(path, readFileSync(join(root, path), "utf8").replace(/\r\n/g, "\n"));
      return texts.get(path);
    },
    fixtureTasks() {
      const run = spawnSync("bash", [FIXTURES, "--list"], { cwd: root, encoding: "utf8" });
      if (run.status !== 0) throw new Error(`${FIXTURES} --list failed: ${run.stderr}`);
      return run.stdout;
    },
  };
}

export function ignoredTestSources(root = REPO) {
  const listed = spawnSync("git", ["ls-files", "-z", "--others", "--ignored", "--exclude-standard", "--", "engine", "scripts", "crates"], { cwd: root, encoding: "utf8", maxBuffer: 1 << 28 });
  if (listed.status !== 0) throw new Error(listed.stderr);
  return listed.stdout.split("\0").filter((path) => /(?:^|\/)tests?\/.*\.(?:h|hpp|cc|cpp|cxx|c|mm|m|py|rs)$/.test(path));
}

export function runBlocks(yaml) {
  const lines = yaml.split("\n");
  const blocks = [];
  for (let at = 0; at < lines.length; at++) {
    const step = lines[at].match(/^(\s*(?:- )?)run:\s*(.*)$/);
    if (!step) continue;
    if (!/^[|>][+-]?\d*$/.test(step[2])) {
      blocks.push(step[2]);
      continue;
    }
    const body = [];
    while (at + 1 < lines.length && (!lines[at + 1].trim() || lines[at + 1].match(/^ */)[0].length > step[1].length)) body.push(lines[++at]);
    blocks.push(body.join("\n"));
  }
  return blocks;
}

const parsedBlocks = new Map();

function commandsIn(shell) {
  if (parsedBlocks.has(shell)) return parsedBlocks.get(shell);
  const block = [];
  parsedBlocks.set(shell, block);
  for (const line of shell.replace(/\\\n\s*/g, " ").split("\n")) {
    let dir = ".";
    for (const command of line.replace(/(?:^|\s)#.*$/, "").split(/&&|\|\||[;|]/)) {
      const moved = command.match(/(?:^|[\s'"({])cd\s+["']?([\w./-]+)/);
      if (moved) dir = posix.join(dir, moved[1]);
      block.push({ command, dir, block });
    }
  }
  return block;
}

const words = (command) => command.match(/[^\s'"`(){}<>=,]+/g) ?? [];

const globMatches = (glob, name) => new RegExp(`^${glob.replace(/[.+^${}()|[\]\\]/g, "\\$&").replace(/\*/g, "[^/]*")}$`).test(name);

const compiles = (command) => /(?:^|\s|\/)(?:c\+\+|g\+\+|clang\+\+)(?=\s)/.test(command);

function runsItsBinary({ command, block }) {
  const binary = words(command)[words(command).indexOf("-o") + 1];
  return words(command).includes("-o") && block.some((other) => words(other.command)[0] === binary);
}

const runsNativeTest = (entry) => /^\s*launch_cc\s/.test(entry.command)
  ? entry.block.some((other) => compiles(other.command) && other.command.includes('"$src"') && runsItsBinary(other))
  : compiles(entry.command) && runsItsBinary(entry);

function named(word, dir, files) {
  const tail = word.replace(/^\$\{?\w+\}?\//, "").replace(/^\.\//, "");
  return [posix.normalize(tail), posix.join(dir, tail)].find((path) => files.has(path));
}

function pythonTestsRunBy({ command, dir }, tests, read) {
  if (!RUNS_PYTHON.test(command)) return [];
  const args = words(command);
  const throughUnittest = args.includes("unittest");
  if (args.includes("discover")) {
    const option = (flag) => args[args.indexOf(flag) + 1];
    const start = posix.join(dir, args.includes("-s") ? option("-s") : ".");
    const pattern = args.includes("-p") ? option("-p") : "test*.py";
    return tests.filter((path) => posix.dirname(path) === start && globMatches(pattern, posix.basename(path)));
  }
  return args.flatMap((word) => {
    const path = named(word, dir, new Set(tests));
    if (path) return throughUnittest || /\bunittest\.main\(/.test(read(path)) ? [path] : [];
    if (word.includes("*")) return tests.filter((test) => globMatches(posix.join(dir, word), test));
    const module = posix.join(dir, `${word.split(".")[0]}.py`);
    return throughUnittest && tests.includes(module) ? [module] : [];
  });
}

function reachedCommands({ files, read }) {
  const roots = [...files].filter((path) => /^\.github\/(?:workflows\/[^/]+|actions\/.+)\.ya?ml$/.test(path));
  const commands = roots.flatMap((path) => runBlocks(read(path)).flatMap(commandsIn));
  const scripts = new Set();
  for (let at = 0; at < commands.length; at++) {
    const { command, dir } = commands[at];
    for (const word of words(command)) {
      const path = named(word, dir, files);
      if (!path || scripts.has(path) || !/^(?:scripts|engine|crates)\//.test(path)) continue;
      const text = /\.(?:sh|bash)$/.test(path) || !posix.extname(path) ? read(path) : "";
      if (!/\.sh$/.test(path) && !/^#!.*\b(?:ba|z)?sh\b/.test(text)) continue;
      scripts.add(path);
      commands.push(...commandsIn(text));
    }
  }
  return { commands, scripts };
}

function fixtureTests(tasks, tests) {
  return tasks.split("\n").flatMap((line) => {
    const [kind, , target = ""] = line.split(" ");
    const path = posix.join(FIXTURE_DIRS[kind] ?? "", `${target.split(".")[0]}.py`);
    return tests.includes(path) ? [path] : [];
  });
}

function withImports(python, { files, read }) {
  const reached = new Set(python);
  for (const path of reached) {
    for (const [, module] of read(path).matchAll(/^\s*(?:from|import)\s+(\w+)/gm)) {
      const imported = posix.join(posix.dirname(path), `${module}.py`);
      if (files.has(imported)) reached.add(imported);
    }
  }
  return reached;
}

function cargoTestSources(crate, { files, read }) {
  const manifest = read(`${crate}/Cargo.toml`);
  const inCrate = [...files].filter((path) => path.startsWith(`${crate}/`));
  const roots = new Set([
    ...[...manifest.matchAll(/^path\s*=\s*"([^"]+\.rs)"/gm)].map(([, path]) => posix.join(crate, path)),
    ...inCrate.filter((path) => /^(?:src\/(?:lib|main)|tests\/[^/]+|tests\/[^/]+\/main)\.rs$/.test(path.slice(crate.length + 1))),
  ]);
  const sources = new Set([...roots].filter((path) => files.has(path)));
  for (const path of sources) {
    const base = roots.has(path) || posix.basename(path) === "mod.rs" ? posix.dirname(path) : path.replace(/\.rs$/, "");
    for (const [, at, name] of read(path).matchAll(/(?:#\[path\s*=\s*"([^"]+)"\]\s*)?(?:pub(?:\([^)]*\))?\s+)?\bmod\s+(\w+)\s*;/g)) {
      const places = at ? [posix.join(posix.dirname(path), at)] : [posix.join(base, `${name}.rs`), posix.join(base, name, "mod.rs")];
      for (const place of places) if (files.has(place)) sources.add(place);
    }
  }
  return sources;
}

const sharedDepth = (left, right) => {
  const [a, b] = [left.split("/"), right.split("/")];
  let depth = 0;
  while (depth < a.length && a[depth] === b[depth]) depth++;
  return depth;
};

function nativeTestsNamedIn(path, text, tests) {
  return (text.match(NATIVE_NAMES) ?? []).flatMap((mention) => {
    const tail = `/${mention.replace(/^(?:\.{0,2}\/)+/, "")}`;
    const ending = tests.filter((test) => `/${test}`.endsWith(tail));
    const nearest = Math.max(...ending.map((test) => sharedDepth(path, test)));
    const near = ending.filter((test) => sharedDepth(path, test) === nearest);
    if (near.length < 2) return near;
    return near.filter((test) => new RegExp(`['"/]${posix.basename(posix.dirname(test))}['"/]`).test(text));
  });
}

export function testFilesNothingRuns(repo) {
  const tests = [...repo.files].filter(isStandaloneTest).sort();
  const pythonTests = tests.filter(isPythonTest);
  const nativeTests = tests.filter(isNativeTest);
  const { commands, scripts } = reachedCommands(repo);
  const python = commands.flatMap((command) => pythonTestsRunBy(command, pythonTests, repo.read));
  if (scripts.has(FIXTURES)) python.push(...fixtureTests(repo.fixtureTasks(), pythonTests));
  const run = new Set(python);
  for (const entry of commands) {
    if (!runsNativeTest(entry)) continue;
    const { command, dir } = entry;
    for (const word of words(command)) {
      const path = named(word, dir, repo.files);
      if (path && isNativeTest(path)) run.add(path);
    }
  }
  const crates = new Set(nativeTests.filter((path) => path.startsWith("crates/")).map((path) => path.split("/").slice(0, 2).join("/")));
  const runners = [...withImports(python, repo), ...[...crates].flatMap((crate) => [...cargoTestSources(crate, repo)])];
  for (const path of runners) nativeTestsNamedIn(path, repo.read(path), nativeTests).forEach((test) => run.add(test));
  return tests.filter((path) => !run.has(path));
}
