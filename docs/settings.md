# Settings

The tray app's settings window and `aioscreen play` both use `%APPDATA%\AIOScreenLite\settings.toml` (or the file `--settings` names). The window saves it on every change; the player applies a save within a second, whoever made it. A missing file means the defaults; a file that does not parse leaves the last good settings in force and says so in `aioscreen diag` (`settings=`).

```toml
# The Theme the tray app plays: its id, as `aioscreen themes` lists it.
# Left out: the first Theme that fits the LCD.
theme = "1796304118000_77aM"

# How long a change must hold before the LCD follows it. Alt-tabbing past a
# maximized window changes nothing.
debounce_ms = 500

# Video Backgrounds play at this rate, 1 to 60. A change reloads the Theme
# (the Frame Cache for a new rate is built once).
fps = 30

# The LCD backlight, 0 to 100. Applies at once.
brightness = 100

# Frame Caches together stay under this many MB; the least recently used go first.
cache_limit_mb = 2048

# What each Trigger does: "keep" (keep running), "pause", "stop" or "lcd-off".
# When several fire, the strongest wins: lcd-off > stop > pause > keep.
[triggers]
focused = "keep"          # another app has the focus
maximized = "pause"       # another app is maximized, on any monitor
fullscreen = "stop"       # another app covers a whole monitor
audio = "keep"            # another app has played a real signal for about a second
display_asleep = "lcd-off"

# An App Rule binds an action to a program (its executable name, any case,
# a path is reduced to the name) while it is running or focused. A matching
# rule takes precedence over every Trigger above; the strongest matching rule wins.
[[app_rule]]
program = "obs64.exe"
when = "running"          # or "focused"
action = "keep"
```

Every key is optional. See `docs/adr/0003-playback-policy-and-signals.md` for how the policy decides and what it watches.
