"""Screenshots and recordings for AIOScreenLite verification evidence: the desktop (the cause)
and the LCD mirror, rebuilt from Frame Tap (the effect).

  capture.py shot <out.png> [--monitor N]            desktop screenshot (all monitors, or monitor N)
  capture.py record <out.gif> --seconds S [--fps F] [--monitor N]
  capture.py window <title> <out.png>                one window, by title, drawn by PrintWindow: only
                                                      that window, even when others cover it
  capture.py menu <pid> <out.png>                    the open popup menus of process <pid> (the tray menu)
  capture.py window-gif <title> <out.gif> --seconds S [--fps F] [--diag EXE --pipe NAME]
                                                      a recording of one window; with --diag, the
                                                      player's Diag (state, reason, theme) beside it
  capture.py lcd-png <tap dir|frame.jpg> <out.png> [--index -1]   one tapped frame (default: the newest)
  capture.py lcd-gif <tap dir> <out.gif> [--last N] [--since-ms MS]
                                                      tapped frames as a GIF, timed by their timestamps

Tapped files are `<seq>_<unix ms>_<playback state>.jpg`. The LCD GIF captions each frame with its
state and wall time, so it lines up with a desktop recording made at the same moment. A static Theme
taps one frame, so its GIF has one frame: that is the point, a still LCD costs nothing.
Needs Python with Pillow. Start `record` in the background, drive the scenario, then wait:
`python capture.py record x.gif --seconds 8 & ...scenario...; wait`.
"""
import argparse
import ctypes
import re
import sys
import time
from datetime import datetime
from pathlib import Path

from PIL import Image, ImageDraw, ImageGrab

ctypes.windll.user32.SetProcessDpiAwarenessContext(ctypes.c_void_p(-4))  # physical pixels


def monitors():
    from ctypes import wintypes

    found = []

    @ctypes.WINFUNCTYPE(ctypes.c_int, ctypes.c_void_p, ctypes.c_void_p, ctypes.POINTER(wintypes.RECT), ctypes.c_void_p)
    def visit(_m, _dc, rect, _d):
        r = rect.contents
        found.append((r.left, r.top, r.right, r.bottom))
        return 1

    ctypes.windll.user32.EnumDisplayMonitors(None, None, visit, None)
    return found


def grab(monitor):
    if monitor is None:
        return ImageGrab.grab(all_screens=True)
    return ImageGrab.grab(bbox=monitors()[monitor], all_screens=True)


def find_windows(match):
    """Visible top-level windows for which match(hwnd, title, class, pid) is true."""
    from ctypes import wintypes

    u = ctypes.windll.user32
    found = []

    @ctypes.WINFUNCTYPE(ctypes.c_int, wintypes.HWND, wintypes.LPARAM)
    def visit(hwnd, _l):
        if not u.IsWindowVisible(hwnd):
            return 1
        title = ctypes.create_unicode_buffer(256)
        u.GetWindowTextW(hwnd, title, 256)
        cls = ctypes.create_unicode_buffer(64)
        u.GetClassNameW(hwnd, cls, 64)
        pid = wintypes.DWORD()
        u.GetWindowThreadProcessId(hwnd, ctypes.byref(pid))
        if match(hwnd, title.value, cls.value, pid.value):
            found.append(hwnd)
        return 1

    u.EnumWindows(visit, 0)
    return found


def window_rect(hwnd):
    from ctypes import wintypes

    r = wintypes.RECT()
    # DWMWA_EXTENDED_FRAME_BOUNDS: the visible frame, without the invisible resize border.
    if ctypes.windll.dwmapi.DwmGetWindowAttribute(hwnd, 9, ctypes.byref(r), ctypes.sizeof(r)) != 0:
        ctypes.windll.user32.GetWindowRect(hwnd, ctypes.byref(r))
    return r.left, r.top, r.right, r.bottom


def print_window(hwnd):
    """The window's own pixels (PW_RENDERFULLCONTENT), cropped to its visible frame."""
    from ctypes import wintypes

    u, g = ctypes.windll.user32, ctypes.windll.gdi32
    full = wintypes.RECT()
    u.GetWindowRect(hwnd, ctypes.byref(full))
    w, h = full.right - full.left, full.bottom - full.top
    hdc = u.GetDC(hwnd)
    mem = g.CreateCompatibleDC(hdc)
    bmp = g.CreateCompatibleBitmap(hdc, w, h)
    g.SelectObject(mem, bmp)
    u.PrintWindow(hwnd, mem, 2)
    buf = ctypes.create_string_buffer(w * h * 4)
    info = (ctypes.c_uint32 * 10)(40, w, -h, 1 | (32 << 16), 0, 0, 0, 0, 0, 0)
    g.GetDIBits(mem, bmp, 0, h, buf, info, 0)
    g.DeleteObject(bmp)
    g.DeleteDC(mem)
    u.ReleaseDC(hwnd, hdc)
    img = Image.frombuffer("RGBA", (w, h), buf, "raw", "BGRA", 0, 1).convert("RGB")
    l, t, r, b = window_rect(hwnd)
    return img.crop((l - full.left, t - full.top, r - full.left, b - full.top))


def one_window(title):
    hits = find_windows(lambda _h, t, _c, _p: title in t)
    if len(hits) != 1:
        sys.exit(f"expected one visible window titled '*{title}*', found {len(hits)}")
    return hits[0]


def beside_diag(shot, exe, pipe):
    """The window with a panel of the player's Diag lines that matter, read at the same moment."""
    import subprocess

    out = subprocess.run([exe, "diag", "--pipe", pipe], capture_output=True, text=True).stdout
    keep = [l for l in out.splitlines() if l.split("=", 1)[0] in ("state", "reason", "theme", "frames_sent", "settings")]
    panel = Image.new("RGB", (420, shot.height), (24, 24, 24))
    d = ImageDraw.Draw(panel)
    d.text((16, 16), f"aioscreen diag --pipe {pipe}   {datetime.now():%H:%M:%S}", fill=(160, 160, 160))
    for i, line in enumerate(keep):
        d.text((16, 48 + i * 22), line[:60], fill=(235, 235, 235) if line.startswith(("state", "reason")) else (190, 190, 190))
    out_img = Image.new("RGB", (shot.width + panel.width, shot.height))
    out_img.paste(shot, (0, 0))
    out_img.paste(panel, (shot.width, 0))
    return out_img


def shrink(img, width=1280):
    """GIFs of a multi-monitor desktop get huge; keep them readable at a fixed width."""
    if img.width <= width:
        return img
    return img.resize((width, round(img.height * width / img.width)))


def tapped_frames(path):
    p = Path(path)
    if p.is_file():
        return [p]
    frames = sorted(p.glob("*.jpg"))
    if not frames:
        sys.exit(f"no tapped frames in {p}")
    return frames


def frame_meta(path):
    m = re.match(r"(\d+)_(\d+)_(.+)\.jpg", path.name)
    return (int(m[1]), int(m[2]), m[3]) if m else (0, int(path.stat().st_mtime * 1000), "?")


def captioned(path):
    seq, ms, state = frame_meta(path)
    img = Image.open(path).convert("RGB")
    bar = 22
    out = Image.new("RGB", (img.width, img.height + bar), (16, 16, 16))
    out.paste(img, (0, bar))
    when = datetime.fromtimestamp(ms / 1000).strftime("%H:%M:%S")
    ImageDraw.Draw(out).text((8, 5), f"LCD mirror  #{seq}  {state}  {when}", fill=(230, 230, 230))
    return out, ms


def main():
    p = argparse.ArgumentParser()
    p.add_argument("mode", choices=["shot", "record", "window", "window-gif", "menu", "lcd-png", "lcd-gif"])
    p.add_argument("src_or_out")
    p.add_argument("out", nargs="?")
    p.add_argument("--monitor", type=int)
    p.add_argument("--seconds", type=float, default=6)
    p.add_argument("--fps", type=float, default=5)
    p.add_argument("--index", type=int, default=-1)
    p.add_argument("--last", type=int, default=60)
    p.add_argument("--since-ms", type=int, default=0)
    p.add_argument("--diag")
    p.add_argument("--pipe")
    a = p.parse_args()

    if a.mode == "shot":
        img = grab(a.monitor)
        img.save(a.src_or_out)
        print(f"saved {a.src_or_out} {img.width}x{img.height}")
    elif a.mode == "record":
        frames, delay, end = [], 1.0 / a.fps, time.time() + a.seconds
        while time.time() < end:
            started = time.time()
            frames.append(shrink(grab(a.monitor)))
            time.sleep(max(0, delay - (time.time() - started)))
        frames[0].save(a.src_or_out, save_all=True, append_images=frames[1:], duration=int(delay * 1000), loop=0, optimize=True)
        print(f"saved {a.src_or_out} {len(frames)} frames {frames[0].width}x{frames[0].height}")
    elif a.mode == "window":
        img = print_window(one_window(a.src_or_out))
        img.save(a.out)
        print(f"saved {a.out} {img.width}x{img.height}")
    elif a.mode == "window-gif":
        hwnd = one_window(a.src_or_out)
        frames, delay, end = [], 1.0 / a.fps, time.time() + a.seconds
        while time.time() < end:
            started = time.time()
            shot = print_window(hwnd)
            if a.diag:
                shot = beside_diag(shot, a.diag, a.pipe)
            frames.append(shrink(shot, 1280))
            time.sleep(max(0, delay - (time.time() - started)))
        frames[0].save(a.out, save_all=True, append_images=frames[1:], duration=int(delay * 1000), loop=0, optimize=True)
        print(f"saved {a.out} {len(frames)} frames {frames[0].width}x{frames[0].height}")
    elif a.mode == "menu":
        pid = int(a.src_or_out)
        menus = find_windows(lambda _h, _t, c, p: c == "#32768" and p == pid)
        if not menus:
            sys.exit(f"no open menu of pid {pid}")
        # Each menu alone, side by side on a plain ground: never the desktop around them.
        shots = [ImageGrab.grab(bbox=window_rect(m), all_screens=True) for m in sorted(menus, key=lambda m: window_rect(m)[0])]
        pad = 16
        ground = shots[0].getpixel((shots[0].width // 2, shots[0].height - 3))
        img = Image.new("RGB", (sum(s.width for s in shots) + pad * (len(shots) + 1), max(s.height for s in shots) + 2 * pad), ground)
        x = pad
        for shot in shots:
            img.paste(shot, (x, pad))
            x += shot.width + pad
        img.save(a.out)
        print(f"saved {a.out} {img.width}x{img.height} ({len(menus)} menu(s))")
    elif a.mode == "lcd-png":
        if not a.out:
            sys.exit("lcd-png needs <src> <out.png>")
        frame = tapped_frames(a.src_or_out)[a.index]
        img, _ = captioned(frame)
        img.save(a.out)
        print(f"saved {a.out} from {frame.name} {img.width}x{img.height}")
    else:
        if not a.out:
            sys.exit("lcd-gif needs <tap dir> <out.gif>")
        picked = [f for f in tapped_frames(a.src_or_out) if frame_meta(f)[1] >= a.since_ms][-a.last:]
        if not picked:
            sys.exit("no tapped frame at or after --since-ms")
        images, stamps = zip(*(captioned(f) for f in picked))
        durations = [max(100, min(2000, b - a_)) for a_, b in zip(stamps, stamps[1:])] + [1000]
        images[0].save(a.out, save_all=True, append_images=list(images[1:]), duration=durations, loop=0, optimize=True)
        print(f"saved {a.out} {len(images)} frame(s) {images[0].width}x{images[0].height}")


if __name__ == "__main__":
    main()
