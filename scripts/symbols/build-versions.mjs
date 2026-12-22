import { existsSync, mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { parseUuids } from "./releases.mjs";

const VERSION = /^\d+\.\d+\.\d+(-nightly\.\d+)?$/;
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const APP_BINARY = "Ardia.app.dSYM/Contents/Resources/DWARF/Ardia";
const AT_ONCE = 12;

async function published(version, suffix, { cache, repo, fetch }) {
  const [tag, name] = [`v${version}`, `Ardia-${version}${suffix}-uuids.txt`];
  const path = cache && join(cache, "uuids", `${tag}--${name}`);
  if (path && existsSync(path)) return readFileSync(path, "utf8");
  const res = await fetch(`https://github.com/${repo}/releases/download/${tag}/${name}`, { redirect: "follow", signal: AbortSignal.timeout(20_000) });
  if (res.status === 404) return "";
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  const text = await res.text();
  if (path) {
    mkdirSync(join(cache, "uuids"), { recursive: true });
    writeFileSync(`${path}.part`, text);
    renameSync(`${path}.part`, path);
  }
  return text;
}

export async function buildVersions({ versions, cache, repo, fetch = globalThis.fetch, log = () => {} }) {
  const files = [...new Set(versions)].filter((version) => VERSION.test(version)).flatMap((version) => ["", "-x86_64"].map((suffix) => [version, suffix]));
  const found = new Map();
  const worker = async () => {
    for (let next = files.shift(); next; next = files.shift()) {
      const [version, suffix] = next;
      try {
        for (const { uuid, rel } of parseUuids(await published(version, suffix, { cache, repo, fetch }))) {
          if (rel === APP_BINARY) found.set(uuid, new Set([...(found.get(uuid) ?? []), version]));
        }
      } catch (error) {
        log(`no build IDs for ${version}${suffix}: ${error.message}`);
      }
    }
  };
  await Promise.all(Array.from({ length: AT_ONCE }, worker));
  return new Map([...found].filter(([, names]) => names.size === 1).map(([uuid, names]) => [uuid, [...names][0]]));
}

export function crashedVersionSql(label, builds) {
  const known = [...builds].filter(([uuid, version]) => UUID.test(uuid) && VERSION.test(version));
  if (!known.length) return label;
  const list = (values) => `[${values.map((value) => `'${value}'`).join(", ")}]`;
  const build = "lower(JSONExtractString(arrayFirst(i -> JSONExtractString(i, 'name') = 'Ardia', JSONExtractArrayRaw(properties['crash_images'])), 'uuid'))";
  return `transform(${build}, ${list(known.map(([uuid]) => uuid))}, ${list(known.map(([, version]) => version))}, ${label})`;
}
