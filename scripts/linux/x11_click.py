"""usage: x11_click.py --display DISPLAY (--at X,Y [--button N] | --keys KEYS | --focus | --close WINDOW)

Moves the pointer of an X display to X,Y on its root window and presses and
releases button N (default 1) there through the XTEST extension, so the server
routes it like a person's click: to whichever window takes input at that point.
With --keys it types one chord instead, such as ctrl+t or Escape: the keys are
pressed in order and released in reverse, and go wherever the keyboard focus is.
With --focus it presses nothing and prints that window as JSON, with its parents.
With --close it asks the window with that id to close, as its title bar button does.
The Linux smoke test uses it to right-click Ardia's sidebar, click its page and
open the command bar on X11 without xdotool."""

import argparse
import ctypes
import ctypes.util
import json
import sys

SETTLE_MS = 50


def parse_point(text):
    parts = text.split(',')
    if len(parts) != 2 or not all(part.strip().lstrip('-').isdigit() for part in parts):
        raise argparse.ArgumentTypeError(f'{text!r} is not X,Y')
    return tuple(int(part) for part in parts)


def parse_button(text):
    if not text.isdigit() or not 1 <= int(text) <= 5:
        raise argparse.ArgumentTypeError(f'{text!r} is not a pointer button from 1 to 5')
    return int(text)


MODIFIER_KEYSYMS = {'ctrl': 'Control_L', 'shift': 'Shift_L', 'alt': 'Alt_L', 'super': 'Super_L'}


def parse_keys(text):
    names = [part.strip() for part in text.split('+')]
    if not all(names) or not all(name.replace('_', '').isalnum() for name in names):
        raise argparse.ArgumentTypeError(f'{text!r} is not a chord such as ctrl+t or Escape')
    return [MODIFIER_KEYSYMS.get(name.lower(), name) for name in names]


def load(name):
    path = ctypes.util.find_library(name)
    if not path:
        raise RuntimeError(f'lib{name} is not installed')
    return ctypes.CDLL(path)


def send(display_name, fake):
    xlib = load('X11')
    xtst = load('Xtst')
    xlib.XOpenDisplay.restype = ctypes.c_void_p
    xlib.XOpenDisplay.argtypes = [ctypes.c_char_p]
    xlib.XDefaultScreen.argtypes = [ctypes.c_void_p]
    xlib.XSync.argtypes = [ctypes.c_void_p, ctypes.c_int]
    xlib.XCloseDisplay.argtypes = [ctypes.c_void_p]
    xlib.XStringToKeysym.restype = ctypes.c_ulong
    xlib.XStringToKeysym.argtypes = [ctypes.c_char_p]
    xlib.XKeysymToKeycode.restype = ctypes.c_ubyte
    xlib.XKeysymToKeycode.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
    xtst.XTestQueryExtension.argtypes = [ctypes.c_void_p] + [ctypes.POINTER(ctypes.c_int)] * 4
    xtst.XTestFakeMotionEvent.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_ulong]
    xtst.XTestFakeButtonEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_int, ctypes.c_ulong]
    xtst.XTestFakeKeyEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_int, ctypes.c_ulong]
    display = xlib.XOpenDisplay(display_name.encode())
    if not display:
        raise RuntimeError(f'can not open X display {display_name}')
    try:
        found = [ctypes.c_int() for _ in range(4)]
        if not xtst.XTestQueryExtension(display, *[ctypes.byref(value) for value in found]):
            raise RuntimeError(f'{display_name} has no XTEST extension')
        fake(xlib, xtst, display)
        xlib.XSync(display, 0)
    finally:
        xlib.XCloseDisplay(display)


def window_name(xlib, display, window):
    text = ctypes.c_char_p()
    if not xlib.XFetchName(display, window, ctypes.byref(text)) or not text.value:
        return ''
    name = text.value.decode('utf-8', 'replace')
    xlib.XFree(text)
    return name


def parent_of(xlib, display, window):
    root, parent = ctypes.c_ulong(), ctypes.c_ulong()
    children, count = ctypes.POINTER(ctypes.c_ulong)(), ctypes.c_uint()
    if not xlib.XQueryTree(display, window, ctypes.byref(root), ctypes.byref(parent), ctypes.byref(children), ctypes.byref(count)):
        return 0
    if children:
        xlib.XFree(children)
    return parent.value


def described(window, root, parent, name):
    if window in (0, 1):
        return {'kind': 'none' if window == 0 else 'pointer', 'windows': []}
    windows = []
    while window and window != root and len(windows) < 32:
        windows.append({'id': f'{window:#x}', 'name': name(window)})
        window = parent(window)
    return {'kind': 'window' if windows else 'pointer', 'windows': windows}


def keyboard_focus(display_name):
    found = {}

    def fake(xlib, xtst, display):
        ignore = ctypes.CFUNCTYPE(ctypes.c_int, ctypes.c_void_p, ctypes.c_void_p)(lambda *_: 0)
        xlib.XSetErrorHandler(ignore)
        xlib.XDefaultRootWindow.restype = ctypes.c_ulong
        xlib.XDefaultRootWindow.argtypes = [ctypes.c_void_p]
        xlib.XGetInputFocus.argtypes = [ctypes.c_void_p, ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.c_int)]
        xlib.XFetchName.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.POINTER(ctypes.c_char_p)]
        xlib.XQueryTree.argtypes = [ctypes.c_void_p, ctypes.c_ulong] + [ctypes.c_void_p] * 4
        xlib.XFree.argtypes = [ctypes.c_void_p]
        window, revert = ctypes.c_ulong(), ctypes.c_int()
        xlib.XGetInputFocus(display, ctypes.byref(window), ctypes.byref(revert))
        found.update(described(window.value, xlib.XDefaultRootWindow(display), lambda held: parent_of(xlib, display, held),
                               lambda held: window_name(xlib, display, held)))
        xlib.XSync(display, 0)
        xlib.XSetErrorHandler(None)

    send(display_name, fake)
    return found


def parse_window(text):
    try:
        window = int(text, 0)
    except ValueError:
        window = 0
    if not 1 < window < 1 << 32:
        raise argparse.ArgumentTypeError(f'{text!r} is not a window id such as 0x1a00004')
    return window


class CloseRequest(ctypes.Structure):
    _fields_ = [('type', ctypes.c_int), ('serial', ctypes.c_ulong), ('send_event', ctypes.c_int), ('display', ctypes.c_void_p),
                ('window', ctypes.c_ulong), ('message_type', ctypes.c_ulong), ('format', ctypes.c_int), ('data', ctypes.c_long * 5),
                ('padding', ctypes.c_long * 24)]


CLIENT_MESSAGE = 33


def close_window(display_name, window):
    def fake(xlib, xtst, display):
        xlib.XInternAtom.restype = ctypes.c_ulong
        xlib.XInternAtom.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_int]
        xlib.XSendEvent.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_long, ctypes.c_void_p]
        request = CloseRequest(type=CLIENT_MESSAGE, window=window, message_type=xlib.XInternAtom(display, b'WM_PROTOCOLS', 0), format=32)
        request.data[0] = xlib.XInternAtom(display, b'WM_DELETE_WINDOW', 0)
        if not xlib.XSendEvent(display, window, 0, 0, ctypes.byref(request)):
            raise RuntimeError(f'{display_name} took no close request for {window:#x}')

    send(display_name, fake)


def click(display_name, point, button):
    def fake(xlib, xtst, display):
        x, y = point
        xtst.XTestFakeMotionEvent(display, xlib.XDefaultScreen(display), x, y, 0)
        xtst.XTestFakeButtonEvent(display, button, 1, SETTLE_MS)
        xtst.XTestFakeButtonEvent(display, button, 0, SETTLE_MS)

    send(display_name, fake)


def type_chord(display_name, keysyms):
    def fake(xlib, xtst, display):
        codes = []
        for name in keysyms:
            keysym = xlib.XStringToKeysym(name.encode())
            code = xlib.XKeysymToKeycode(display, keysym) if keysym else 0
            if not code:
                raise RuntimeError(f'{display_name} has no key for {name}')
            codes.append(code)
        for code in codes:
            xtst.XTestFakeKeyEvent(display, code, 1, SETTLE_MS)
        for code in reversed(codes):
            xtst.XTestFakeKeyEvent(display, code, 0, SETTLE_MS)

    send(display_name, fake)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--display', required=True)
    target = parser.add_mutually_exclusive_group(required=True)
    target.add_argument('--at', type=parse_point)
    target.add_argument('--keys', type=parse_keys)
    target.add_argument('--focus', action='store_true')
    target.add_argument('--close', type=parse_window)
    parser.add_argument('--button', type=parse_button, default=1)
    args = parser.parse_args(argv)
    try:
        if args.focus:
            print(json.dumps(keyboard_focus(args.display)))
        elif args.close:
            close_window(args.display, args.close)
        elif args.keys:
            type_chord(args.display, args.keys)
        else:
            click(args.display, args.at, args.button)
    except RuntimeError as error:
        print(f'x11_click.py: {error}', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())
