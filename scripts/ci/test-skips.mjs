const NEEDS_A_MAC = /\b(?:macos|mac|appkit|mach-o|plutil|plistbuddy|lipo|codesign|bsd stat)\b|\/applications\b/i;
const RUN_BY_ANOTHER_WORKFLOW = [
  /\(the Linux workflow installs them\)$/,
  /^runs only as root$/,
  /^root never hands over$/,
  /^requires cargo, rustc, git, tar, zstd and python3$/,
  /^needs the history back to [0-9a-f]+ \(fetch-depth: 0\)$/,
  /^needs clang with its profile runtime and llvm-profdata$/,
  /^needs Clang and llvm-profdata$/,
  /^needs lsof and (?:flock|a user who can be refused)$/,
  /^needs origin\/main$/,
];
const RUN_BY_NO_JOB_YET = [
  /^no v\* tags in this clone$/,
  /^needs cargo and this workspace's dependencies already fetched$/,
  /^pnpm isn't installed$/,
  /^needs lld-link$/,
];

export function skippedTests(output) {
  return [...output.matchAll(/^\s*﹣ (.+?) \([\d.]+ms\) # (.*)$/gm)].map(([, name, reason]) => ({ name, reason }));
}

export function skipExpected(reason, platform = process.platform) {
  return (platform !== "darwin" && NEEDS_A_MAC.test(reason)) || [...RUN_BY_ANOTHER_WORKFLOW, ...RUN_BY_NO_JOB_YET].some((known) => known.test(reason));
}
