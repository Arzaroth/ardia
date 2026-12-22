import { spawnSync } from "node:child_process";

function processesNaming(folder) {
  const { status, stdout, stderr, error } = spawnSync("ps", ["-A", "-ww", "-o", "pid=,args="], { encoding: "utf8", maxBuffer: 1 << 26 });
  if (error || status !== 0) throw error ?? new Error(`ps ended with ${status}: ${stderr}`);
  return stdout.split("\n").filter((line) => line.includes(folder)).map((line) => ({ pid: Number.parseInt(line, 10), line: line.trim() }));
}

function end(pid) {
  try {
    process.kill(pid, "SIGKILL");
  } catch (error) {
    if (error.code !== "ESRCH") throw error;
  }
}

export async function endProcessesNaming(folder, patience = 10_000) {
  if (process.platform === "win32") return;
  for (const deadline = Date.now() + patience; ; ) {
    const left = processesNaming(folder);
    if (left.length === 0) return;
    if (Date.now() > deadline) throw new Error(`still running in ${folder}:\n${left.map(({ line }) => line).join("\n")}`);
    for (const { pid } of left) end(pid);
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
}
