import json, os, pathlib, pwd, re, socket, struct, subprocess, sys, time
side, turn = sys.argv[1:3]
user = pwd.getpwnam("lab")
SITE = "http://127.0.0.1:8791/"
runtime = f"/run/user/{user.pw_uid}"
data = pathlib.Path(f"/home/lab/data-{side}-{turn}")
who = ["sudo", "-u", "lab", f"XDG_RUNTIME_DIR={runtime}", f"DBUS_SESSION_BUS_ADDRESS=unix:path={runtime}/bus"]


def as_lab(*args, **more):
    return subprocess.run([*who, *args], capture_output=True, text=True, **more)


def wait(what, test, limit):
    until = time.monotonic() + limit
    while time.monotonic() < until:
        found = test()
        if found:
            return found
        time.sleep(0.1)
    raise SystemExit(f"RESULT {side} {turn} NOTHING: no {what} in {limit} s")


class Control:
    def __init__(self, path):
        self.s = socket.socket(socket.AF_UNIX)
        self.s.settimeout(15)
        self.s.connect(str(path))
        self.rest, self.n = b"", 0
        self("hello", protocol=4)

    def __call__(self, method, **params):
        self.n += 1
        self.s.sendall((json.dumps({"id": self.n, "method": method, "params": params}) + "\n").encode())
        while True:
            while b"\n" in self.rest:
                line, self.rest = self.rest.split(b"\n", 1)
                reply = json.loads(line)
                if reply.get("id") == self.n:
                    if reply.get("error"):
                        raise RuntimeError(reply["error"])
                    return reply.get("result")
            chunk = self.s.recv(1 << 16)
            if not chunk:
                raise RuntimeError("closed")
            self.rest += chunk


def main_process():
    for entry in pathlib.Path("/proc").iterdir():
        if entry.name.isdigit():
            try:
                command = (entry / "cmdline").read_bytes()
                exe = os.readlink(entry / "exe")
            except OSError:
                continue
            if f"/home/lab/{side}/" in exe and exe.endswith("/ardia") and b"--type=" not in command:
                return int(entry.name)
    return None


def state(pid):
    try:
        return pathlib.Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()[0] not in "ZX"
    except OSError:
        return False


subprocess.run(["systemd-run", "--quiet", "--collect", f"--unit=lab-login-{side}-{turn}", "-p", "User=lab", "-p", "PAMName=login", "-p", "Type=exec",
                "env", "XDG_SESSION_TYPE=wayland", "XDG_CURRENT_DESKTOP=GNOME", "XDG_SESSION_CLASS=user", "gnome-session", "--session=gnome"], check=True)
display = wait("GNOME display", lambda: next((p.name for p in pathlib.Path(runtime).glob("wayland-?") if p.is_socket()), None) if os.path.isdir(runtime) else None, 60)
wait("running GNOME session", lambda: "true" in as_lab("gdbus", "call", "--session", "--dest", "org.gnome.SessionManager", "--object-path", "/org/gnome/SessionManager", "--method", "org.gnome.SessionManager.IsSessionRunning").stdout, 60)
as_lab("mkdir", "-m", "700", str(data))
session = {"version": 2, "profiles": {"default": {"id": "default", "name": "Personal", "color": "#007AFF", "icon": None, "createdAt": 1}}, "profileOrder": ["default"], "windows": [{"id": "w1", "profileId": "default", "incognito": False, "sidebarOpen": True, "frame": [40, 40, 1080, 720], "createdAt": 1, "tabIds": [], "activeTabIds": {}}], "windowOrder": ["w1"], "focusedWindowId": "w1", "tabs": [], "groups": [], "splits": [], "closedTabs": [], "closedWindows": [], "closedGroups": [], "cleanedTabs": [], "settings": {"defaultProfileId": "default", "onboardingCompleted": True, "cliControl": True, "restoreSession": True, "warnBeforeQuitting": False}}
for name, value in {"session.json": session, "telemetry.json": {"version": 2, "sharing": False, "installId": "99999999-2222-4333-8444-555555555555", "decidedAt": 1, "askDoneAt": 1, "epoch": "q", "crashCursor": 1}}.items():
    (data / name).write_text(json.dumps(value))
    os.chown(data / name, user.pw_uid, user.pw_gid)
app = subprocess.run(["find", f"/home/lab/{side}", "-maxdepth", "3", "-path", "*bin/ardia"], capture_output=True, text=True).stdout.split()[0]
subprocess.Popen([*who, "systemd-run", "--user", "--quiet", "--scope", "--slice=app.slice", f"--unit=app-gnome-ardia-{turn}.scope", "env", f"WAYLAND_DISPLAY={display}", "XDG_SESSION_TYPE=wayland", "XDG_CURRENT_DESKTOP=GNOME",
                  f"ARDIA_DATA_DIR={data}", "ARDIA_TEST_TELEMETRY_ENDPOINT=http://127.0.0.1:9/x", app, "--no-onboarding", "--password-store=basic"],
                 stdout=open(f"/home/lab/{side}-{turn}.log", "ab"), stderr=subprocess.STDOUT, start_new_session=True)


def connect():
    try:
        return Control(data / "ArdiaControl.sock")
    except (OSError, RuntimeError):
        return None


control = wait("Ardia", connect, 45)
control("new_tab", url=f"{SITE}a.html")
time.sleep(14)
pid = main_process()
fds = as_lab("sh", "-c", f"tr '\\0' '\\n' < /proc/{pid}/cmdline | grep ozone").stdout.strip()
control("new_tab", url=f"{SITE}e.html")
time.sleep(0.2)
early = f"{SITE}e.html" in (data / "session.json").read_text()
asked = time.monotonic()
quit_ = as_lab("gnome-session-quit", "--logout", "--no-prompt")
order = {}
while time.monotonic() - asked < 60:
    if "ardia" not in order and not state(pid):
        order["ardia"] = round(time.monotonic() - asked, 2)
    if "display" not in order and not os.path.exists(f"{runtime}/{display}"):
        order["display"] = round(time.monotonic() - asked, 2)
    if len(order) == 2:
        break
    time.sleep(0.01)
time.sleep(1)
print("RESULT", json.dumps({"side": side, "try": turn, "on": fds, "saved_before": early, "tab_saved": f"{SITE}e.html" in (data / "session.json").read_text(), "session_open": json.loads((data / "telemetry.json").read_text()).get("sessionOpen"), "gone_after_s": order, "quit": quit_.stderr.strip()[:120]}), flush=True)
subprocess.run(["loginctl", "terminate-user", "lab"])
time.sleep(4)
