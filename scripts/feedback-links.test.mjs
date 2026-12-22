import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { REPORTS_SQL, contactsSql, draftsFolder, issuesQuery, joinReports, plain, readGitHub, run } from "./feedback-links.mjs";
import { checkQuery, parseSchema } from "./telemetry-schema-check.mjs";

const at = (day) => `2026-12-${String(day).padStart(2, "0")}T00:00:00Z`;
const release = (version, day) => ({ version, published: at(day), prerelease: version.includes("nightly") });
const RELEASES = [release("0.3.1-nightly.1", 5), release("0.3.1-nightly.2", 8), release("0.3.1", 12), release("0.3.2", 20)];
const comments = (...bodies) => ({ totalCount: bodies.length, nodes: bodies.map((body) => ({ body })) });
const issue = (number, body, fields = {}) => ({
  __typename: "Issue", number, title: "t", body, state: "CLOSED", stateReason: "COMPLETED", closedAt: at(6), duplicateOf: null,
  closedByPullRequestsReferences: { nodes: [{ mergeCommit: { oid: `c${number}` } }] }, comments: comments(), ...fields,
});
const pull = (number, body) => ({ __typename: "PullRequest", number, title: "t", body, comments: comments() });
const row = (id, { kind = "bug", channel = "stable", version = "0.3.0" } = {}) => [id, kind, channel, version, String(Date.parse(at(2)))];
const join1 = (items, fields, contains = () => true) => {
  const [{ issue: number, state, version }] = joinReports([row("FB-AAAA", fields)], { items, releases: RELEASES }, contains);
  return [number, state, version];
};
const scratch = (t) => {
  const dir = mkdtempSync(join(tmpdir(), "feedback-links-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return dir;
};

test("a report joins the issue that names it in its title, text or a comment, whole reference only", () => {
  assert.deepEqual(join1([issue(1, "from FB-AAAA.")]), [1, "fixed", "0.3.1"]);
  assert.deepEqual(join1([issue(1, "", { title: "FB-AAAA" })]), [1, "fixed", "0.3.1"]);
  assert.deepEqual(join1([issue(1, "", { comments: comments("also FB-AAAA") })]), [1, "fixed", "0.3.1"]);
  assert.deepEqual(join1([issue(1, "FB-AAAAB and XFB-AAAA and FB-1000")]), [null, "no-issue", null]);
  assert.deepEqual(join1([pull(9, "FB-AAAA")]), [9, "pr-only", null]);
  assert.deepEqual(join1([pull(9, "FB-AAAA"), issue(1, "FB-AAAA")]), [1, "fixed", "0.3.1"]);
});

test("only an issue closed as completed is fixed", () => {
  const state = (fields) => join1([issue(1, "FB-AAAA", fields)]);
  assert.deepEqual(state({ state: "OPEN", stateReason: null, closedAt: null }), [1, "open", null]);
  assert.deepEqual(state({ state: "OPEN", stateReason: "REOPENED", closedAt: null }), [1, "open", null]);
  assert.deepEqual(state({ stateReason: "NOT_PLANNED" }), [1, "not-planned", null]);
  assert.deepEqual(state({ stateReason: null }), [1, "not-planned", null]);
  assert.deepEqual(state({ stateReason: "DUPLICATE" }), [1, "duplicate", null]);
  assert.deepEqual(state({ stateReason: "DUPLICATE", duplicateOf: issue(7, "") }), [7, "fixed", "0.3.1"]);
  assert.deepEqual(state({ stateReason: "DUPLICATE", duplicateOf: issue(7, "", { state: "OPEN", stateReason: null }) }), [7, "open", null]);
  assert.deepEqual(state({ stateReason: "DUPLICATE", duplicateOf: issue(7, "", { stateReason: "DUPLICATE" }) }), [7, "duplicate", null]);
});

test("a report is fixed only when every issue naming it is", () => {
  const open = issue(2, "FB-AAAA", { state: "OPEN", stateReason: null });
  assert.deepEqual(join1([issue(1, "FB-AAAA"), open]), [2, "open", null]);
  assert.deepEqual(join1([issue(1, "FB-AAAA"), issue(3, "FB-AAAA", { closedAt: at(15) })]), [3, "fixed", "0.3.2"]);
});

test("the version is the first release on the reporter's channel that holds the fix", () => {
  const items = [issue(1, "FB-AAAA")];
  assert.deepEqual(join1(items, { channel: "nightly" }), [1, "fixed", "0.3.1-nightly.2"]);
  assert.deepEqual(join1(items, { channel: "", version: "0.3.0-nightly.4" }), [1, "fixed", "0.3.1-nightly.2"]);
  assert.deepEqual(join1(items, { channel: "", version: "" }), [1, "fixed", "0.3.1"]);
  assert.deepEqual(join1(items, {}, (version) => version !== "0.3.1"), [1, "fixed", "0.3.2"]);
  assert.deepEqual(join1(items, {}, () => false), [1, "unreleased", null]);
  assert.deepEqual(join1([issue(1, "FB-AAAA", { closedAt: at(21) })]), [1, "unreleased", null]);
});

test("a report from a version that already had the fix is not called fixed", () => {
  assert.deepEqual(join1([issue(1, "FB-AAAA")], { version: "0.3.1" }), [1, "came-back", "0.3.1"]);
  assert.match(REPORTS_SQL, /'app_version'/);
  assert.doesNotMatch(REPORTS_SQL, /cli_version/, "the CLI numbers its own versions");
});

const page = (nodes, fields = {}) => ({
  search: { issueCount: nodes.length, pageInfo: { hasNextPage: false, endCursor: null }, nodes, ...fields },
  repository: Object.fromEntries(RELEASES.map((r, i) => [`r${i}`, { tagName: `v${r.version}`, publishedAt: r.published, isDraft: false, isPrerelease: r.prerelease }])),
});
const SECRET = { title: "Secret title", description: "secret words", contact: "ann@example.com\u001b[31m\u202e\nsecond line", page: "https://private.example", person: "install-id-1" };
const ROWS = [row("FB-AAAA"), row("FB-BBBB", { kind: "idea" }), row("FB-CCCC"), row("FB-DDDD")];
const ITEMS = [issue(1, `FB-AAAA ${Object.values(SECRET).join(" ")}`), issue(2, "FB-BBBB"), issue(3, "FB-CCCC")];
const fakes = (over = {}) => {
  const out = [];
  const asked = [];
  const options = {
    query: async (sql) => (asked.push(sql), sql === REPORTS_SQL ? ROWS.map((r) => [...r, ...Object.values(SECRET)]) : [["FB-AAAA", SECRET.contact], ["FB-BBBB", "bob"], ["FB-DDDD", "dee"]].filter(([id]) => sql.includes(id))),
    graphql: async () => page(ITEMS), versions: () => RELEASES.map((r) => r.version), contains: () => true,
    print: (line) => out.push(line), warn: (line) => out.push(line), ...over,
  };
  return { options, asked, output: () => out.join("\n") };
};
const holdsNothingPrivate = (output) => {
  for (const secret of [...Object.values(SECRET), "ann@", "second line"]) assert.ok(!output.includes(secret), secret);
  assert.doesNotMatch(output, /[^\P{C}\n]/u);
};

test("the default and JSON output hold a reference, issue, state and version, and nothing else", async () => {
  const lines = fakes();
  await run([], lines.options);
  assert.match(lines.output(), /^4 reports\n +1  no-issue\n/);
  assert.match(lines.output(), /\n +3  fixed\n\nFB-AAAA  #1  fixed  0\.3\.1\n/);
  assert.match(lines.output(), /\nFB-DDDD  –  no-issue  –$/);
  const json = fakes();
  await run(["--json"], json.options);
  const parsed = JSON.parse(json.output());
  assert.deepEqual(Object.keys(parsed), ["total", "counts", "reports"]);
  for (const report of parsed.reports) assert.deepEqual(Object.keys(report), ["id", "issue", "state", "version"]);
  for (const { output, asked } of [lines, json]) {
    holdsNothingPrivate(output());
    assert.deepEqual(asked, [REPORTS_SQL], "contact details are read only for drafts");
  }
  assert.doesNotMatch(REPORTS_SQL, /contact|title|description|page_address|distinct_id|install_id/);
});

test("drafts go to fixed reports with contact details, private, and an edited one is kept", async (t) => {
  const umask = process.umask(0o022);
  t.after(() => process.umask(umask));
  const folder = join(scratch(t), "new", "replies");
  const first = fakes();
  await run(["--drafts", folder], first.options);
  assert.equal(first.output(), `2 drafts written, 0 already there and left alone, 1 fixed reports without contact details\n${folder}`);
  assert.deepEqual(readdirSync(folder).sort(), ["FB-AAAA.md", "FB-BBBB.md"]);
  assert.equal(statSync(folder).mode & 0o777, 0o700);
  const file = join(folder, "FB-AAAA.md");
  assert.equal(statSync(file).mode & 0o777, 0o600);
  const text = readFileSync(file, "utf8");
  assert.match(text, /\n {4}ann@example\.com \[31m second line\n/);
  assert.match(text, /the problem you reported is fixed in Ardia 0\.3\.1\./);
  assert.doesNotMatch(text, /[^\P{C}\n]/u);
  assert.doesNotMatch(text, /Secret title|secret words/);
  assert.match(readFileSync(join(folder, "FB-BBBB.md"), "utf8"), /the idea you sent us is now in Ardia 0\.3\.1\./);
  writeFileSync(file, "edited");
  const second = fakes();
  await run(["--drafts", folder], second.options);
  assert.match(second.output(), /^0 drafts written, 2 already there/);
  assert.equal(readFileSync(file, "utf8"), "edited");
});

test("a draft says when nobody checked that the release holds the fix", async (t) => {
  const folder = join(scratch(t), "replies");
  await run(["--drafts", folder], fakes({ contains: () => null }).options);
  assert.match(readFileSync(join(folder, "FB-AAAA.md"), "utf8"), /check that it has the fix before sending/);
});

test("drafts refuse a git repository, a link into one, and a folder others can open", (t) => {
  const dir = scratch(t);
  const repo = join(dir, "repo");
  mkdirSync(repo);
  execFileSync("git", ["init", "-q", repo], { env: { PATH: process.env.PATH, HOME: dir } });
  symlinkSync(repo, join(dir, "link"));
  for (const path of [repo, join(repo, "a", "b"), join(repo, ".git", "x"), join(dir, "link", "x")]) assert.throws(() => draftsFolder(path), /outside every git repository/, path);
  assert.ok(!existsSync(join(repo, "a")));
  const shared = join(dir, "shared");
  mkdirSync(shared);
  chmodSync(shared, 0o755);
  assert.throws(() => draftsFolder(shared), /only you can open/);
});

test("text from a report never reaches a query or the terminal as codes", () => {
  assert.equal(plain("a\u001b]0;x\u0007\u009b31m\u202eb\r\n\tc\u2028d"), "a ]0;x 31m b c d");
  for (const ids of [["FB-AAAA') OR 1=1 --"], ["FB-AAAA", "x"], []]) assert.throws(() => contactsSql(ids), /not a list/);
  assert.deepEqual(joinReports([row("FB-AAAA\u001b[31m"), row("$(id)")], { items: [], releases: RELEASES }, () => true), []);
});

test("a failed or short answer is an error, never an empty result", async () => {
  const fails = (over, message) => assert.rejects(run([], fakes(over).options), message);
  await fails({ query: async () => { throw new Error("ClickHouse: 500"); } }, /ClickHouse: 500/);
  await fails({ query: async () => [] }, /no reports at all/);
  await fails({ graphql: async () => { throw new Error("GitHub: rate limit"); } }, /rate limit/);
  await fails({ graphql: async () => undefined }, /without any issue/);
  await fails({ graphql: async () => page([]) }, /without any issue/);
  await fails({ graphql: async () => page(ITEMS, { issueCount: 9 }) }, /got 3 of 9/);
  await fails({ graphql: async () => page(ITEMS, { issueCount: 1001 }) }, /more than a search can return/);
  await fails({ graphql: async () => ({ ...page(ITEMS), repository: {} }) }, /no published release/);
  await fails({ versions: () => [] }, /no release tags/);
});

test("the command itself exits 3 and says it failed", (t) => {
  const result = spawnSync(process.execPath, [fileURLToPath(new URL("./feedback-links.mjs", import.meta.url))], { env: { PATH: process.env.PATH, HOME: scratch(t) }, encoding: "utf8" });
  assert.deepEqual([result.status, result.stdout], [3, ""]);
  assert.match(result.stderr, /^FAILED, not empty: /);
});

test("GitHub is asked once per hundred matches, and drafts of releases don't count", async () => {
  const calls = [];
  const pages = [page([ITEMS[0]], { issueCount: 2, pageInfo: { hasNextPage: true, endCursor: "x" } }), page([ITEMS[1]], { issueCount: 2 })];
  pages[0].repository.r2.isDraft = true;
  const { items, releases } = await readGitHub({ graphql: async (query, variables) => (assert.doesNotMatch(query, /bad/), calls.push(variables.after), pages[calls.length - 1]), versions: [...RELEASES.map((r) => r.version), "bad\"){x"] });
  assert.deepEqual([calls, items.map((item) => item.number)], [[null, "x"], [1, 2]]);
  assert.deepEqual(releases.map((r) => r.version), ["0.3.1-nightly.1", "0.3.1-nightly.2", "0.3.2"]);
  assert.doesNotMatch(issuesQuery(["v0.3.1"]), /mutation/);
});

test("every field the queries read is one the app sends", () => {
  const schema = parseSchema(readFileSync(new URL("../telemetry/schema.toml", import.meta.url), "utf8"));
  for (const sql of [REPORTS_SQL, contactsSql(["FB-AAAA"])]) checkQuery(schema, "scripts/feedback-links.mjs", sql);
});
