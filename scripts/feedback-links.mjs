#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { chmodSync, existsSync, mkdirSync, readFileSync, realpathSync, statSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { compareVersions } from "../apps/dashboard/src/lib/versions.ts";
import { fixStatus } from "../apps/dashboard/src/server/fix-status.ts";
import { REPO } from "./lib/repo.mjs";

const HELP = `Matches problem reports to the GitHub issues that name them (FB-…), and says which are fixed and in which version.

  node scripts/feedback-links.mjs [--json]
  node scripts/feedback-links.mjs --drafts <folder>

Prints a count for each state, then one line per report: reference, issue, state, version.

  no-issue     nothing on GitHub names it          pr-only      only a pull request names it (its number is shown)
  open         an issue naming it is open          not-planned  closed without being completed
  duplicate    GitHub doesn't name the original    unreleased   completed, not yet in a release on their channel
  fixed        completed and released              came-back    reported from a version that already had the fix

--drafts writes one private reply per fixed report that left contact details. It sends nothing, refuses a folder inside a
git repository and never overwrites a draft. The folder must not be backed up or synced, because the drafts hold contact
details: use ~/.local/share/ardia/reply-drafts, for example.

A release counts only when its tag holds the fix, so run git fetch --tags first.

Reads ClickHouse with ~/.config/ardia/telemetry.env and GitHub with gh (2 calls, kept 15 minutes, so a run after a
refused call continues). Exits 3 when a query fails.`;

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const CACHE = join(homedir(), ".cache/ardia/feedback-links");
const KEEP_MS = 15 * 60_000;
const SEARCH_LIMIT = 1000;
const ID = /^FB-[2-9A-HJ-NP-Z]{4,5}$/;
const NAMED = /\bFB-[2-9A-HJ-NP-Z]{4,5}\b/g;
const VERSION = /^\d+\.\d+\.\d+(-nightly\.\d+)?$/;
export const STATES = ["no-issue", "pr-only", "open", "unreleased", "not-planned", "duplicate", "came-back", "fixed"];

export const REPORTS_SQL = `SELECT properties['feedback_id'], properties['kind'], properties['channel'],
  properties['app_version'], toUnixTimestamp64Milli(timestamp)
FROM telemetry.events WHERE event = 'feedback_submitted' ORDER BY timestamp DESC`;

export function contactsSql(ids) {
  if (!ids.length || !ids.every((id) => ID.test(id))) throw new Error("not a list of report references");
  return `SELECT properties['feedback_id'], properties['contact'] FROM telemetry.events
WHERE event = 'feedback_submitted' AND properties['contact'] != '' AND properties['feedback_id'] IN (${ids.map((id) => `'${id}'`).join(", ")})`;
}

export const plain = (text) => String(text ?? "").replace(/[\p{C}\p{Zl}\p{Zp}\s]+/gu, " ").trim();

const STATE_FIELDS = "number state stateReason closedAt closedByPullRequestsReferences(first:10){nodes{mergeCommit{oid}}}";
export const issuesQuery = (tags) => `query($search:String!,$after:String){
search(type:ISSUE,first:100,after:$after,query:$search){issueCount pageInfo{hasNextPage endCursor} nodes{__typename
... on Issue{title body ${STATE_FIELDS} duplicateOf{${STATE_FIELDS}} comments(first:100){totalCount nodes{body}}}
... on PullRequest{number title body comments(first:100){totalCount nodes{body}}}}}
repository(owner:"${REPO.split("/")[0]}",name:"${REPO.split("/")[1]}"){${tags.map((tag, i) => `r${i}:release(tagName:"${tag}"){tagName publishedAt isDraft isPrerelease}`).join(" ")}}}`;

export async function readGitHub({ graphql, versions, warn = () => {} }) {
  const tags = versions.filter((version) => VERSION.test(version)).map((version) => `v${version}`);
  if (!tags.length) throw new Error("GitHub: found no release tags");
  const items = [];
  let releases;
  let after = null;
  do {
    const { search, repository } = (await graphql(issuesQuery(releases ? tags.slice(0, 1) : tags), { search: `repo:${REPO} "FB-"`, after })) ?? {};
    if (!search?.issueCount || !repository) throw new Error("GitHub: the search came back without any issue");
    if (search.issueCount > SEARCH_LIMIT) throw new Error(`GitHub: ${search.issueCount} matches, more than a search can return`);
    releases ??= Object.values(repository)
      .filter((r) => r && !r.isDraft && r.publishedAt)
      .map((r) => ({ version: r.tagName.slice(1), published: r.publishedAt, prerelease: r.isPrerelease }));
    items.push(...search.nodes.filter(Boolean));
    after = search.pageInfo.hasNextPage ? search.pageInfo.endCursor : null;
    if (!after && items.length < search.issueCount) throw new Error(`GitHub: got ${items.length} of ${search.issueCount} matches`);
  } while (after);
  if (!releases.length) throw new Error("GitHub: found no published release");
  for (const item of items) if (item.comments.totalCount > item.comments.nodes.length) warn(`#${item.number} has more comments than were read`);
  return { items, releases };
}

function issueStatus(report, issue, releases, contains) {
  const target = issue.stateReason === "DUPLICATE" && issue.duplicateOf ? issue.duplicateOf : issue;
  const found = { state: target.state === "OPEN" ? "open" : "closed", reason: target.stateReason === "COMPLETED" ? "completed" : "not_planned", closedAt: Date.parse(target.closedAt) };
  const commits = (target.closedByPullRequestsReferences?.nodes ?? []).map((pr) => pr.mergeCommit?.oid).filter(Boolean);
  let left = releases;
  for (;;) {
    const { state, version } = fixStatus({ at: report.at, issueNumber: target.number, channel: report.channel }, found, left, undefined);
    const held = version ? commits.map((commit) => contains(version, commit)) : [];
    if (held.includes(false)) {
      left = left.filter((release) => release.version !== version);
      continue;
    }
    const base = { issue: target.number, state, version, checked: held.length > 0 && held.every(Boolean) };
    if (state === "not-planned" && target.stateReason === "DUPLICATE") return { ...base, state: "duplicate" };
    if (state === "fixed" && VERSION.test(report.version) && compareVersions(report.version, version) >= 0) return { ...base, state: "came-back" };
    return base;
  }
}

export function joinReports(rows, { items, releases }, contains) {
  const named = new Map();
  for (const item of items) {
    const text = [item.title, item.body, ...item.comments.nodes.map((comment) => comment.body)].join("\n");
    for (const [id] of text.matchAll(NAMED)) named.set(id, (named.get(id) ?? new Set()).add(item));
  }
  return rows.filter(([id]) => ID.test(id)).map(([id, kind, channel, version, at]) => {
    const report = { version, at: Number(at), channel: channel || (version.includes("-nightly") ? "nightly" : "stable") };
    const links = [...(named.get(id) ?? [])];
    const statuses = links.filter((item) => item.__typename === "Issue").map((issue) => issueStatus(report, issue, releases, contains));
    const [first] = statuses.sort((a, b) => STATES.indexOf(a.state) - STATES.indexOf(b.state) || (a.version && b.version ? compareVersions(b.version, a.version) : 0));
    const status = first ?? { issue: links[0]?.number ?? null, state: links.length ? "pr-only" : "no-issue", version: null, checked: false };
    return { id, idea: kind === "idea", ...status };
  });
}

export function summary(reports) {
  const counts = Object.fromEntries(STATES.map((state) => [state, reports.filter((report) => report.state === state).length]));
  return { total: reports.length, counts, reports: reports.map(({ id, issue, state, version }) => ({ id, issue, state, version })) };
}

export function text({ total, counts, reports }) {
  const lines = reports.map(({ id, issue, state, version }) => [id, issue ? `#${issue}` : "–", state, version ?? "–"].join("  "));
  return [`${total} reports`, ...STATES.map((state) => `${String(counts[state]).padStart(6)}  ${state}`), "", ...lines].join("\n");
}

export function draftsFolder(path) {
  const folder = resolve(path);
  let parent = folder;
  while (!existsSync(parent)) parent = dirname(parent);
  const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !name.startsWith("GIT_")));
  let outside = false;
  try {
    execFileSync("git", ["-C", parent, "rev-parse", "--git-dir"], { env: { ...env, LC_ALL: "C" }, stdio: "pipe" });
  } catch (error) {
    outside = /not a git repository/.test(String(error.stderr));
  }
  if (!outside) throw new Error("--drafts needs a folder outside every git repository");
  if (parent === folder && statSync(folder).mode & 0o077) throw new Error("--drafts needs a folder only you can open (chmod 700)");
  mkdirSync(folder, { recursive: true, mode: 0o700 });
  return folder;
}

export function draft({ id, issue, version, idea, checked }, contact) {
  const opening = idea ? `the idea you sent us is now in Ardia ${version}` : `the problem you reported is fixed in Ardia ${version}`;
  return `# ${id}

Issue: https://github.com/${REPO}/issues/${issue}
Basis: ${checked ? `the ${version} tag contains the fix` : `${version} came out after the issue was closed; check that it has the fix before sending`}

Contact, as they typed it:

    ${contact}

---

Hi,

Thanks for writing to us. Good news: ${opening}. Update from Check for Updates… in the app, or from https://ardia.dev.

If it still isn't right, just reply here and mention ${id}. We'd like to know.

The Ardia team
`;
}

export function writeDrafts(folder, reports, contacts) {
  const counts = { written: 0, kept: 0 };
  for (const report of reports) {
    const contact = plain(contacts.get(report.id));
    if (!contact) continue;
    try {
      writeFileSync(join(folder, `${report.id}.md`), draft(report, contact), { flag: "wx", mode: 0o600 });
      counts.written += 1;
    } catch (error) {
      if (error.code !== "EEXIST") throw error;
      counts.kept += 1;
    }
  }
  return counts;
}

function ghGraphql(query, variables) {
  const input = JSON.stringify({ query, variables });
  const page = join(CACHE, `${createHash("sha256").update(input).digest("hex")}.json`);
  if (existsSync(page) && Date.now() - statSync(page).mtimeMs < KEEP_MS) return JSON.parse(readFileSync(page, "utf8"));
  const out = execFileSync("gh", ["api", "graphql", "--input", "-"], { input, encoding: "utf8", maxBuffer: 1 << 28, stdio: "pipe" });
  const { data, errors } = JSON.parse(out);
  if (errors?.length || !data) throw new Error(`GitHub: ${errors?.[0]?.message ?? "no data"}`);
  mkdirSync(CACHE, { recursive: true, mode: 0o700 });
  writeFileSync(page, JSON.stringify(data), { mode: 0o600 });
  chmodSync(page, 0o600);
  return data;
}

function tagContains(version, commit) {
  try {
    execFileSync("git", ["-C", ROOT, "merge-base", "--is-ancestor", commit, `v${version}`], { stdio: "pipe" });
    return true;
  } catch (error) {
    return error.status === 1 ? false : null;
  }
}

function releasedVersions() {
  const out = execFileSync("git", ["ls-remote", "--tags", "--refs", `https://github.com/${REPO}`, "v*"], { encoding: "utf8", stdio: "pipe" });
  return [...out.matchAll(/refs\/tags\/v(\S+)$/gm)].map(([, version]) => version);
}

export async function run(args, { query, graphql = ghGraphql, versions = releasedVersions, contains = tagContains, print = console.log, warn = console.error }) {
  const { values } = parseArgs({ args, options: { json: { type: "boolean" }, drafts: { type: "string" }, help: { type: "boolean", short: "h" } } });
  if (values.help) return print(HELP);
  const folder = values.drafts === undefined ? null : draftsFolder(values.drafts);
  const rows = await query(REPORTS_SQL);
  if (!rows?.length) throw new Error("ClickHouse: no reports at all");
  const reports = joinReports(rows, await readGitHub({ graphql, versions: versions(), warn }), contains);
  if (reports.length < rows.length) warn(`${rows.length - reports.length} reports have no valid reference and were left out`);
  if (!folder) return print(values.json ? JSON.stringify(summary(reports), null, 2) : text(summary(reports)));
  const fixed = reports.filter((report) => report.state === "fixed");
  const contacts = new Map(fixed.length ? await query(contactsSql(fixed.map((report) => report.id))) : []);
  const { written, kept } = writeDrafts(folder, fixed, contacts);
  print(`${written} drafts written, ${kept} already there and left alone, ${fixed.length - written - kept} fixed reports without contact details\n${plain(folder)}`);
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  const { clickhouse } = await import("./telemetry-env.mjs");
  run(process.argv.slice(2), { query: clickhouse }).catch((error) => {
    console.error(`FAILED, not empty: ${plain(error.stderr || error.message)}`);
    process.exit(3);
  });
}
