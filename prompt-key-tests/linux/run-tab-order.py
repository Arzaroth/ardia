import http.server, json, os, pathlib, subprocess, sys, threading, time

HERE = pathlib.Path(__file__).resolve().parent
APP, OUT = pathlib.Path(sys.argv[1]).resolve(), pathlib.Path(sys.argv[2]).resolve()
ONLY = set(sys.argv[3].split(",")) if len(sys.argv) > 3 else None
OUT.mkdir(parents=True, exist_ok=True)
HOME = pathlib.Path.home() / "k"
DATA = HOME / "data"
DATA.mkdir(parents=True, exist_ok=True)
FIRST_PORT, PORTS = 8801, 60
X = {"enter": "Return", "space": "space", "escape": "Escape", "tab": "Tab", "down": "Down", "letter": "a", "back": "shift+Tab"}
rows = []


class Pages(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        page = HERE / (self.path.split("?")[0].strip("/") + ".html")
        found = page.is_file()
        body = page.read_bytes() if found else b"not found"
        self.send_response(200 if found else 404)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


def sh(*command, check=False):
    done = subprocess.run(command, capture_output=True, text=True, timeout=30)
    if check and done.returncode:
        raise RuntimeError(f"{command}: {done.stderr}")
    return done.stdout.strip()


def x(*command):
    return sh("xdotool", *command)


def key(name):
    x("key", X[name])
    time.sleep(0.5)


def shot(name):
    sh("import", "-window", "root", str(OUT / f"{name}.png"), check=True)
    focus = x("getwindowfocus")
    rows.append({"shot": name, "focus": focus, "name": x("getwindowname", focus), "class": sh("xprop", "-id", focus, "WM_CLASS") if focus else "",
                 "active": sh("xprop", "-root", "_NET_ACTIVE_WINDOW")})


def visit(url):
    x("key", "ctrl+t")
    time.sleep(0.8)
    x("type", "--delay", "8", url)
    x("key", "Return")
    time.sleep(2.2)


def click(at):
    x("mousemove", *map(str, at), "click", "1")


def session(width, height):
    settings = {"defaultProfileId": "default", "onboardingCompleted": True, "restoreSession": True, "warnBeforeQuitting": False,
                "warnBeforeClosingWindow": False, "warnBeforeClosingLastTab": False}
    return {"version": 2, "profileOrder": ["default"], "windowOrder": ["keys-w1"], "focusedWindowId": "keys-w1",
            "profiles": {"default": {"id": "default", "name": "Personal", "color": "#E8833A", "icon": None, "createdAt": 1}},
            "windows": [{"id": "keys-w1", "profileId": "default", "incognito": False, "sidebarOpen": True, "frame": [8, 8, width - 16, height - 40],
                         "createdAt": 1, "tabIds": [], "activeTabIds": {}}],
            "tabs": [], "groups": [], "splits": [], "closedTabs": [], "closedWindows": [], "closedGroups": [], "cleanedTabs": [], "settings": settings}


def runs():
    port = iter(range(FIRST_PORT, FIRST_PORT + PORTS))
    page = (640, 640)

    def ask(name):
        url = f"http://127.0.0.1:{next(port)}/{name}"
        return lambda: (visit(url), click(page))

    numbers = iter(["4111111111111111", "5555555555554444", "378282246310005", "6011111111111117", "3530111333300000", "4012888888881881",
                    "5105105105105100", "371449635398431", "6011000990139424", "3566002020360505"])

    def card():
        url, number = f"http://127.0.0.1:{next(port)}/keys-card", next(numbers)

        def fill():
            visit(url)
            click(page)
            for text in ("Sam Madeup", number, "12/30"):
                x("type", "--delay", "8", text)
                x("key", "Tab" if text != "12/30" else "Return")
        return fill

    def pressed(prompt, *presses):
        def then():
            time.sleep(1.8)
            click(prompt)
        return then

    for name in ("geo", "notify", "usb"):
        yield name, "tabs", ask(f"keys-{name}"), ["tab"] * 6
        yield name, "backs", ask(f"keys-{name}"), ["back"] * 6
    for label, keys in {"enter": ["enter"], "space": ["space"], "escape": ["escape"], "down": ["down"]}.items():
        yield "notify", label, ask("keys-notify"), keys
    yield "card", "tabs", card(), ["tab"] * 7
    yield "card", "backs", card(), ["back"] * 7
    yield "card", "tab-space", card(), ["tab", "tab", "tab", "escape"]
    for label in ("enter", "space", "escape", "down", "tab"):
        fill = card()

        def clicked(fill=fill):
            fill()
            time.sleep(2)
            click((1130, 60))
        yield "cardclick", label, clicked, [label]


def main():
    for port in range(FIRST_PORT, FIRST_PORT + PORTS):
        server = http.server.ThreadingHTTPServer(("127.0.0.1", port), Pages)
        threading.Thread(target=server.serve_forever, daemon=True).start()
    width, height = map(int, x("getdisplaygeometry").split())
    (DATA / "session.json").write_text(json.dumps(session(width, height)))
    env = {**os.environ, "HOME": str(HOME / "home"), "ARDIA_DATA_DIR": str(DATA), "XDG_SESSION_TYPE": "x11"}
    for name in ("WAYLAND_DISPLAY", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME"):
        env.pop(name, None)
    pathlib.Path(env["HOME"]).mkdir(parents=True, exist_ok=True)
    log = open(OUT / "app.log", "w")
    app = subprocess.Popen([str(APP / "bin/ardia"), "--no-onboarding", "--ozone-platform=x11", "--password-store=basic", "--no-sandbox"],
                           env=env, stdout=log, stderr=log)
    try:
        deadline = time.time() + 60
        while not x("getwindowfocus", "getwindowname").lower().count("ardia") and time.time() < deadline:
            time.sleep(1)
        time.sleep(4)
        shot("started")
        for prompt, label, open_it, presses in runs():
            if ONLY and prompt not in ONLY:
                continue
            if app.poll() is not None:
                raise RuntimeError(f"Ardia closed by itself ({app.returncode})")
            open_it()
            early = isinstance(presses[0], tuple)
            if not early:
                time.sleep(1.8)
                shot(f"{prompt}-{label}-open")
            for number, press in enumerate(presses, 1):
                if early and press[0] == "again":
                    for _ in range(12):
                        x("key", X[press[1]])
                        time.sleep(0.15)
                elif early:
                    x("keydown", X[press[1]])
                    time.sleep(3)
                    shot(f"{prompt}-{label}-while")
                    x("keyup", X[press[1]])
                else:
                    key(press)
                    if len(presses) > 1:
                        shot(f"{prompt}-{label}-{number}")
            time.sleep(0.9)
            shot(f"{prompt}-{label}-then")
    finally:
        (OUT / "focus.json").write_text(json.dumps(rows, indent=1))
        app.terminate()


main()
