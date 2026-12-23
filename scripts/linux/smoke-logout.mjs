import { existsSync, readFileSync, realpathSync } from "node:fs";
import { join } from "node:path";

const CHANGE_TO_LOGOUT_MS = 150;

function read(path) {
  try {
    return readFileSync(path, "utf8");
  } catch {
    return "";
  }
}

export function browserProcess({ pids, browser, procRoot = "/proc" }) {
  const wanted = realpathSync(browser);
  const found = pids.filter((pid) => {
    const folder = join(procRoot, String(pid));
    try {
      if (realpathSync(join(folder, "exe")) !== wanted) return false;
    } catch {
      return false;
    }
    return !/(^|\0)--type=/.test(read(join(folder, "cmdline")));
  });
  if (found.length !== 1) throw new Error(`logout: ${found.length} main processes run ${wanted}, not 1`);
  return found[0];
}

export async function verifyLogoutSaves({ dataDir, url, openTab, main, exited, results, kill = process.kill.bind(process), limitMs = 15_000 }) {
  const session = join(dataDir, "session.json");
  const tick = (ms) => new Promise((settle) => setTimeout(settle, ms));
  await openTab(url);
  await tick(CHANGE_TO_LOGOUT_MS);
  if (read(session).includes(url)) throw new Error(`logout: ${url} was saved before the logout, so this proves nothing`);
  const asked = Date.now();
  kill(main(), "SIGTERM");
  while (!exited()) {
    if (Date.now() - asked > limitMs) throw new Error(`logout: Ardia still runs ${limitMs} ms after SIGTERM`);
    await tick(20);
  }
  const took = Date.now() - asked;
  if (!read(session).includes(url)) throw new Error(`logout: ${url}, opened ${CHANGE_TO_LOGOUT_MS} ms before SIGTERM, isn't in session.json; Ardia ended ${took} ms after it. Chromium may answer the signal before Ardia's own handler does (crates/ardia-app/src/hosted_desktop/session_end.rs)`);
  const telemetry = join(dataDir, "telemetry.json");
  if (existsSync(telemetry) && JSON.parse(read(telemetry)).sessionOpen !== false) throw new Error("logout: the session isn't marked as ended, so the next start would take the logout for a crash");
  results.push(`PASS  logout -> SIGTERM ${CHANGE_TO_LOGOUT_MS} ms after a tab opened: the tab is saved, the session marked as ended, Ardia gone after ${took} ms`);
}
