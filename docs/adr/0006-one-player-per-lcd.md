# Every LCD has its own player, and one thread finds the fan LCDs

The tray app plays the AIO LCD and up to three Jungle Leopard fan LCDs at once (spec #56). Each LCD has its own player, settings and connection, so an LCD that is lost, slow or stuck affects no other. The players share what describes the PC and not an LCD.

| Each LCD has its own | All LCDs share |
| --- | --- |
| player thread (`run` in `crates/app/src/engine.rs`), port, Playback State, Theme, rotation, brightness | the sensors, on one thread (`SensorHub`) |
| `Status`, which the tray and the windows read | the Trigger watchers (`WatchedSignals::share`) and the tray's Pause |
| Theme watcher and fonts | the Frame Cache folder and its size limit |

## Settings

```toml
theme = "1796304118000_77aM"  # the top level is the AIO LCD's, as it always was
brightness = 100

[[lcd]]
uid = "FA0000000001"          # the uid the LCD reports
theme = "1788888888888_abcd"  # left out: the first Theme that fits
rotation = 178                # whole degrees clockwise; left out: 0
brightness = 80               # left out: 100
```

- **An LCD is known by its uid**, because Windows can give it another port after a replug.
- **The top level goes on meaning the AIO LCD.** An old file needs no change and the player never rewrites it. The first window edit that saves a file adds no table.
- **The AIO LCD may have a table too.** It needs one to be rotated. What its table leaves out comes from the top level. The settings window saves a value where the value in force came from.
- **A fan never takes a value from the top level.** Otherwise the AIO LCD's brightness slider would dim the fans.
- `Settings::for_lcd(kind, uid)` is the only place that resolves this. It returns plain `Settings`, so the player and the Scene code do not know there are several LCDs.

## A fan plays only when it has a table

A fan LCD with no `[[lcd]]` table is not played, and with no fan's table in the file the app opens no fan port at all. Jungle Leopard Display (JLD) therefore keeps its fans after an update to this version. The settings window offers to add them, and one click does it (below).

A fan tells its uid only after its port is open. When a table waits for its LCD, the app must open ports to find it, so a fan that is not in the settings can be asked who it is. It is asked once, its port is closed again, and nothing is drawn on it. It is asked again only after it was unplugged or after a playing fan was lost.

The table's uid can also be the AIO LCD's own. The fans wait until the AIO LCD was found, or could not be opened, before any fan port is opened. If the AIO LCD is missing, its table cannot be told from a fan's, and the free fan ports are asked once.

## One thread opens the fan ports

`crates/app/src/engine/fans.rs` has one thread that follows the settings, lists the ports by USB ID and matches LCDs to tables. It hands an opened LCD to the player of its uid. A player that loses its LCD says so once and then checks for a new one each second. If each player looked for its own fan, two lost fans would hold the ports the other one needs.

- Each port is opened on a short-lived thread, so a port that hangs does not hold up the search.
- A port another program holds is tried every 10 s, and a port that failed for another reason every 2 s. Only the fan's own status says why it waits. The tray line stays about the AIO LCD.
- Ports are listed only while a listed fan is missing. Listing took 4 ms and opens nothing.
- The AIO LCD opens its own port on its own thread, as before, so the fans cannot delay it.
- When a table is removed, that fan is turned off and its port closed.

## What sharing needed

- **Sensors.** A sample younger than 0.8 s answers every player. The sensor thread reads the hardware only when a player asks, so nothing is read while all LCDs are off.
- **Triggers.** Each player keeps its own place in the one stream of changes, and all of them read the same Triggers and App Rules.
- **Frame Cache.** Loading a video evicts the least recently used caches. A Scene now holds its cache (`CacheHold`), also while Stopped, so one LCD's load cannot delete the cache another LCD plays. The caches in use can together exceed `cache_limit_mb`.

## The settings window

With one LCD the window is as it was before there were fans. With more, the first page has a picker, and its Theme gallery, rotation and brightness are the picked LCD's. Triggers, App Rules and the General page say or show that they are for all.

- **A fan is "Fan 1", "Fan 2", in the file's order.** `Engine::identify` shows that number on each connected fan for five seconds, turned as its Theme is, also while the LCD is off. While the AIO LCD has a table and has not been found yet, its table cannot be told from a fan's, so it is listed as a fan too. Its table is written last, so the fans keep their numbers.
- **Connected fans without a table are offered.** `Engine::new_fans` counts them from the USB list, which opens nothing. The click asks each free port who it is (`Engine::look_for_fans`). If another program holds one, nothing is copied or written and the window says so. Otherwise the import with the fans runs (ADR 0007), and a fan JLD has nothing for plays the first Theme that fits.
- **A rotation applies on release or on each step of the number.** A video's Frame Cache is turned too, so each angle is built once. `Preparing` cancels its build when dropped, so quick steps leave no queue.

## What other code can rely on

- Adding, changing or removing a `[[lcd]]` table in the file takes effect while the app runs. No restart and no command is needed; `Command::SettingsSaved` only makes it immediate.
- A uid must not be empty or appear twice, or the whole file is refused and the last good settings stay.
- `Status::fans` has a `FanStatus` for each fan's table, in the file's order, also while the fan is disconnected. `connected`, `note` and `device` say which, and `themes` lists the Themes that fit it.
- The Edit Preview, `Status::themes`, Diag and `--preview-file` are the AIO LCD's alone. Frame Tap writes a fan's frames to a subfolder named by its uid.

## Cost

Four LCDs cost about 1.7 times the CPU of one. One LCD costs what it did before this change. Median and range of 60 s runs on a Ryzen 5 5600X3D (12 threads), release build, a different 30 fps video on each LCD, two or three Sensor Widgets each, fans turned by 5 degrees:

| LCDs | Runs | CPU (whole machine) | Private memory | Working set |
| --- | --- | --- | --- | --- |
| AIO, before this change | 3 | 2.34 % (2.28 to 2.35) | 14.0 MB (13.8 to 14.6) | 30.5 MB (30.3 to 30.5) |
| AIO | 5 | 2.31 % (2.27 to 2.32) | 15.0 MB (14.5 to 16.9) | 31.3 MB (31.0 to 33.0) |
| AIO and three fans | 5 | 4.00 % (3.94 to 4.31) | 28.2 MB (26.9 to 31.5) | 43.9 MB (43.1 to 46.4) |

Every LCD got 30.0 new pictures a second in every run. The made-up LCDs leave out the USB writes, and the runs were not elevated, so CPU temperature and power were not read. The CPU goes with the pixels drawn: three 360×360 fans have 0.6 times the pixels of the AIO LCD's 1200×540 canvas and added 0.7 times its CPU. `cost` in `crates/app/tests/every_lcd.rs` repeats the measurement.

## Considered

- **One thread that draws every LCD:** fewer threads, but one blocked serial write would stop all four LCDs.
- **Move the AIO LCD's settings into a table on load:** one shape for every LCD, but it rewrites the user's file, and the uid is unknown until the LCD is connected.
- **Play every fan that is connected, with a default Theme:** no setup, but an update would take the fans from JLD.
- **A process per LCD:** full isolation, but it takes four sets of sensors and Trigger watchers.

## Not known yet

- Whether a fan obeys the backlight command. Brightness is sent as a backlight level and also dimmed in the pixels. A fan that obeys both would be darker than the AIO LCD at the same setting. #62 checks it on the hardware.
- Four LCDs over real USB. The cost above leaves the serial writes out.
