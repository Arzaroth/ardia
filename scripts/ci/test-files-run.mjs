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
const CARGO_RUNNER = "scripts/ci/gpui-tests.py";
const PREFIX = String.raw`^\s*(?:[{(!'"]\s*|(?:if|then|else|do|exec|env)\s+|timeout\s+\d+\s+|\w+=(?:"[^"]*"|'[^']*'|[^\s"'(]*)\s+|bash\s+-c\s+|launch\s+\S+\s+)*`;
const PYTHON = new RegExp(`${PREFIX}python3?\\s+(.*)$`);
const COMPILER = new RegExp(`${PREFIX}(?:c\\+\\+|g\\+\\+|clang\\+\\+)\\s`);
const FIXTURE_RUNNER = new RegExp(`${PREFIX}(?:bash\\s+)?${FIXTURES.replace(".", "\\.")}(?=\\s|$)`);
const CARGO_TEST = new RegExp(`${PREFIX}cargo\\s+(?:test|nextest\\s+run)\\s`);
export const KNOWN_WAYS = [
  "python3 <file> when the file calls unittest.main(), python3 -m unittest <file or module>, or python3 -m unittest discover -s <its folder>",
  "a compiler command with -o <binary>, then <binary> itself later in the same script",
  "launch and launch_cc, while the wrapper's own body runs what it is given or built",
  "a test already run this way that names the C++ file",
  `cargo test or cargo nextest run -p <crate> without --no-run, or ${CARGO_RUNNER} macos, linux or windows, for a C++ file a crate's test names`,
];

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

const perText = (compute) => {
  const known = new Map();
  return (text) => {
    if (!known.has(text)) known.set(text, compute(text));
    return known.get(text);
  };
};

const commandsIn = perText((shell) => {
  const block = [];
  for (const line of shell.replace(/\\\n\s*/g, " ").split("\n")) {
    let dir = ".";
    for (const command of line.replace(/(?:^|\s)#.*$/, "").split(/&&|\|\||[;|]/)) {
      const moved = command.match(/(?:^|[\s'"({])cd\s+["']?([\w./-]+)/);
      if (moved) dir = posix.join(dir, moved[1]);
      block.push({ command, dir, block, shell, at: block.length });
    }
  }
  return block;
});

const words = perText((command) => command.match(/[^\s'"`(){}<>=,]+/g) ?? []);
const nativeNames = perText((text) => [...new Set(text.match(NATIVE_NAMES) ?? [])]);
const importedModules = perText((text) => [...text.matchAll(/^\s*(?:from|import)\s+(\w+)/gm)].map(([, module]) => module));

const globMatches = (glob, name) => new RegExp(`^${glob.replace(/[.+^${}()|[\]\\]/g, "\\$&").replace(/\*/g, "[^/]*")}$`).test(name);

function wrapperBody(shell, name) {
  const body = shell.match(new RegExp(`^( *)${name}\\(\\) \\{\\n([\\s\\S]*?)\\n\\1\\}`, "m"))?.[2];
  return body ? commandsIn(body) : [];
}

function runsItsBinary({ command, block, at }) {
  const args = words(command);
  const binary = args.includes("-o") ? args[args.indexOf("-o") + 1] : null;
  return binary !== null && block.slice(at + 1).some((later) => words(later.command)[0] === binary);
}

function runsNativeTest(entry) {
  if (!/^\s*launch_cc\s/.test(entry.command)) return COMPILER.test(entry.command) && runsItsBinary(entry);
  return wrapperBody(entry.shell, "launch_cc").some((inner) => COMPILER.test(inner.command) && inner.command.includes('"$src"') && runsItsBinary(inner));
}

function named(word, dir, files) {
  const tail = word.replace(/^\$\{?\w+\}?\//, "").replace(/^\.\//, "");
  return [posix.normalize(tail), posix.join(dir, tail)].find((path) => files.has(path));
}

function pythonTestsRunBy({ command, dir, shell }, tests, read) {
  const python = command.match(PYTHON);
  if (!python) return [];
  if (/^\s*launch\s/.test(command) && !wrapperBody(shell, "launch").some((inner) => /^\s*"\$@"/.test(inner.command))) return [];
  const args = [...words(python[1])];
  while (/^-[A-Zuv]+$/.test(args[0])) args.shift();
  if (args[0] !== "-m") {
    const path = named(args[0] ?? "", dir, new Set(tests));
    return path && /\bunittest\.main\(/.test(read(path)) ? [path] : [];
  }
  if (args[1] !== "unittest") return [];
  if (args[2] === "discover") {
    const option = (flag) => args[args.indexOf(flag) + 1];
    const start = posix.join(dir, args.includes("-s") ? option("-s") : ".");
    const pattern = args.includes("-p") ? option("-p") : "test*.py";
    return tests.filter((path) => posix.dirname(path) === start && globMatches(pattern, posix.basename(path)));
  }
  return args.slice(2).flatMap((word) => {
    const module = posix.join(dir, `${word.split(".")[0]}.py`);
    return named(word, dir, new Set(tests)) ?? (tests.includes(module) ? [module] : []);
  });
}

const runsWholeFixtureSuite = ({ command }) => FIXTURE_RUNNER.test(command) && !/--(?:list|pure-python|only)\b/.test(command);

function platformsTestingCrate(crate, commands, read) {
  const name = read(`${crate}/Cargo.toml`).match(/^name\s*=\s*"([^"]+)"/m)?.[1];
  return new Set(commands.flatMap(({ command, block }) => {
    const args = words(command);
    if (command.match(PYTHON)?.[1].split(/\s+/).find((word) => !word.startsWith("-")) === CARGO_RUNNER) {
      return [args, ...block.map((other) => words(other.command)).filter(([first]) => first === "args")]
        .flatMap((list) => list.filter((word) => ["macos", "linux", "windows"].includes(word)));
    }
    const runs = CARGO_TEST.test(command) && !/--(?:no-run|doc)\b/.test(command);
    return runs && args.some((word, at) => word === name && args[at - 1] === "-p") ? ["any"] : [];
  }));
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
  return commands;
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
    for (const module of importedModules(read(path))) {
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
  return nativeNames(text).flatMap((mention) => {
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
  const commands = reachedCommands(repo);
  const python = commands.flatMap((command) => pythonTestsRunBy(command, pythonTests, repo.read));
  if (commands.some(runsWholeFixtureSuite)) python.push(...fixtureTests(repo.fixtureTasks(), pythonTests));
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
  const cargo = [...crates].flatMap((crate) => {
    const platforms = platformsTestingCrate(crate, commands, repo.read);
    const covered = (path) => platforms.has("any") || (path.includes("/macos/") ? platforms.has("macos") : platforms.size > 0);
    return [...cargoTestSources(crate, repo)].filter(covered);
  });
  const runners = [...withImports(python, repo), ...cargo];
  for (const path of runners) nativeTestsNamedIn(path, repo.read(path), nativeTests).forEach((test) => run.add(test));
  return tests.filter((path) => !run.has(path));
}

export function describeOrphan(repo, path) {
  const name = posix.basename(path);
  const naming = reachedCommands(repo).find(({ command }) => words(command).some((word) => word === name || word.endsWith(`/${name}`)));
  return naming ? `${path}: \`${naming.command.trim()}\` names it, but not in a way known to run it` : `${path}: no command a workflow reaches names it`;
}
