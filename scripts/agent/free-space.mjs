import fs from "node:fs";
import path from "node:path";

export function nearestExisting(file) {
  let current = path.resolve(file);
  while (!fs.lstatSync(current, { throwIfNoEntry: false })) {
    const parent = path.dirname(current);
    if (parent === current) return current;
    current = parent;
  }
  return current;
}

export function freeBytesOn(dir) {
  const stats = fs.statfsSync(nearestExisting(dir));
  return Number(stats.bavail) * Number(stats.bsize);
}

export function processAlive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return error.code === "EPERM";
  }
}

export function writeWithoutFollowing(file, text) {
  fs.rmSync(file, { force: true });
  fs.writeFileSync(file, text, { flag: "wx" });
}
