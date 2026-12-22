import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { releaseNote } from "./release-note.mjs";

const notesDir = new URL("../../apps/site/src/content/release-notes/", import.meta.url).pathname;
const note = (frontmatter) => {
  const path = join(mkdtempSync(join(tmpdir(), "ac-note-")), "0.0.1.md");
  writeFileSync(path, `---\n${frontmatter}\n---\n\n## Fixed\n`);
  return path;
};

test("every release note's frontmatter reads", () => {
  for (const name of readdirSync(notesDir).filter((n) => /^\d.*\.md$/.test(n))) {
    const { date, headline } = releaseNote(join(notesDir, name));
    assert.match(date, /^\d{4}-\d{2}-\d{2}$/, name);
    assert.ok(headline, name);
  }
});

test("a quoted headline loses its quotes, as YAML reads it", () => {
  assert.equal(releaseNote(note('date: 2026-01-01\nheadline: "Tabs: they nap now."')).headline, "Tabs: they nap now.");
  assert.equal(releaseNote(note("date: 2026-01-01\nheadline: 'It''s fine.'")).headline, "It's fine.");
});

test("a value YAML would read differently, an unknown key or a missing film is refused", () => {
  assert.throws(() => releaseNote(note("date: 2026-01-01\nheadline: Tabs: they nap now.")), /quote this value/);
  assert.throws(() => releaseNote(note("date: 2026-01-01\nheadline: x\nchannel: nightly")), /unknown key channel/);
  assert.throws(() => releaseNote(note("date: 2026-01-01\nheadline: x\nvideo: no-such-film")), /no apps\/site\/public\/release-videos/);
});

test("a sparse-excluded release video is accepted while a deleted or absent one is still refused", (t) => {
  const repo = mkdtempSync(join(tmpdir(), "ac-note-sparse-"));
  t.after(() => rmSync(repo, { recursive: true, force: true }));
  const git = (...args) => spawnSync("git", ["-C", repo, "-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgSign=false", ...args], { encoding: "utf8" });
  assert.equal(git("init", "-q").status, 0);
  mkdirSync(join(repo, "apps/site/public/release-videos"), { recursive: true });
  writeFileSync(join(repo, "apps/site/public/release-videos/kept.mp4"), "x");
  writeFileSync(join(repo, "apps/site/public/release-videos/deleted.mp4"), "y");
  assert.equal(git("add", "-A").status, 0);
  assert.equal(git("commit", "-qm", "init").status, 0);
  assert.equal(git("update-index", "--skip-worktree", "apps/site/public/release-videos/kept.mp4").status, 0);
  rmSync(join(repo, "apps/site/public/release-videos/kept.mp4"));
  rmSync(join(repo, "apps/site/public/release-videos/deleted.mp4"));
  const kept = note("date: 2026-01-01\nheadline: x\nvideo: kept");
  const deleted = note("date: 2026-01-01\nheadline: x\nvideo: deleted");
  const missing = note("date: 2026-01-01\nheadline: x\nvideo: missing");
  assert.equal(releaseNote(kept, { repoRoot: repo }).video, "kept");
  assert.throws(() => releaseNote(deleted, { repoRoot: repo }), /no apps\/site\/public\/release-videos\/deleted\.mp4/);
  assert.throws(() => releaseNote(missing, { repoRoot: repo }), /no apps\/site\/public\/release-videos\/missing\.mp4/);
});
