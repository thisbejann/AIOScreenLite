"""Screenshots and recordings for AIOScreenLite verification evidence: the desktop (the cause)
and the LCD mirror, rebuilt from Frame Tap (the effect).

  capture.py shot <out.png> [--monitor N]            desktop screenshot (all monitors, or monitor N)
  capture.py record <out.gif> --seconds S [--fps F] [--monitor N]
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
    p.add_argument("mode", choices=["shot", "record", "lcd-png", "lcd-gif"])
    p.add_argument("src_or_out")
    p.add_argument("out", nargs="?")
    p.add_argument("--monitor", type=int)
    p.add_argument("--seconds", type=float, default=6)
    p.add_argument("--fps", type=float, default=5)
    p.add_argument("--index", type=int, default=-1)
    p.add_argument("--last", type=int, default=60)
    p.add_argument("--since-ms", type=int, default=0)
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
