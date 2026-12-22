const NEEDS_A_MAC = /\b(?:macos|mac|appkit|mach-o|plutil|lipo|codesign)\b/i;
const NOT_IN_THIS_JOB = new Set([
  "no v* tags in this clone",
  "needs cargo and this workspace's dependencies already fetched",
]);

export function skippedTests(output) {
  return [...output.matchAll(/^\s*﹣ (.+?) \([\d.]+ms\) # (.*)$/gm)].map(([, name, reason]) => ({ name, reason }));
}

export function skipExpected(reason, platform = process.platform) {
  return NOT_IN_THIS_JOB.has(reason) || (platform !== "darwin" && NEEDS_A_MAC.test(reason));
}
