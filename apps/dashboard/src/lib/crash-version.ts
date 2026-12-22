import { imageUuids } from "./native-frames.ts";

export const UNKNOWN_VERSION = "unknown";

export const CRASHED_VERSION_SQL = `multiIf(LogAttributes['crashed_version'] != '', LogAttributes['crashed_version'], LogAttributes['source'] = 'native_crash', '${UNKNOWN_VERSION}', toString(AppVersion))`;

export type BuildVersions = ReadonlyMap<string, string>;

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const VERSION = /^\d+\.\d+\.\d+(-nightly\.\d+)?$/;

export const appBuildSql = (field: "crash_images" | "freeze_images") =>
  `lower(JSONExtractString(arrayFirst(i -> JSONExtractString(i, 'name') = 'Ardia', JSONExtractArrayRaw(LogAttributes['${field}'])), 'uuid'))`;

export const versionsOfBuilds = (rows: unknown[][]): BuildVersions =>
  new Map(rows.map(([build, version]): [string, string] => [String(build), String(version)]).filter(([build, version]) => UUID.test(build) && VERSION.test(version)).sort(([a], [b]) => (a < b ? -1 : 1)));

export function crashedVersionSql(builds: BuildVersions): string {
  if (!builds.size) return CRASHED_VERSION_SQL;
  const list = (values: Iterable<string>) => `[${[...values].map((value) => `'${value}'`).join(", ")}]`;
  return `transform(${appBuildSql("crash_images")}, ${list(builds.keys())}, ${list(builds.values())}, ${CRASHED_VERSION_SQL})`;
}

export function versionThatRan(builds: BuildVersions, imagesJson: string, label: string): { version: string; reported: string } {
  const version = builds.get(imageUuids(imagesJson).get("Ardia") ?? "") ?? label;
  return { version, reported: version === label ? "" : label };
}
