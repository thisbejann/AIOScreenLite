# AIOScreenLite

Drives the LCD on the user's AIO cooler with far less CPU and memory than the vendor app, and adds Wallpaper Engine–style rules for when the animation plays.

## Hardware and vendor app

**LCD**:
The display on the AIO cooler pump: a 6.67" 2400×1080 panel reached over USB serial.
_Avoid_: screen, monitor, device (ambiguous with the PC's own monitors)

**Fan LCD**:
The round 1.5" 360×360 panel on a Jungle Leopard fan. It speaks the **LCD**'s protocol. The command line uses one only when named by its port, and the tray app plays one only when the settings have an **LCD table** for it. Where the two must be told apart, the cooler's own is the **AIO LCD**.

**LCD table**:
The `[[lcd]]` part of the settings file that gives one **LCD**, known by the uid it reports, its own **Theme**, **Rotation** and brightness (ADR 0006). The top of the file says these for the **AIO LCD**.
_Avoid_: profile, entry

**Rotation**:
How far the finished picture is turned clockwise on an **LCD**, in whole degrees, because a fan can be mounted at any angle. What turns out of view is cut off and the corners left are black.
_Avoid_: angle (the mounting the **LCD** itself reports)

**Fan number**:
What a **Fan LCD** is called in the settings window: "Fan 1" is the first with an **LCD table** in the settings file. **Identify** shows each fan its number for five seconds.
_Avoid_: the uid as a name

**JLD**:
Jungle Leopard Display, the vendor app of the **Fan LCDs**, built on the same code base as the **Vendor App**. Its **Themes** use the same files.

**Vendor App**:
LOVINGCOOL MONITOR, the Electron app that ships with the cooler and that this project replaces at runtime.
_Avoid_: original app, LOVINGCOOL

**Live Mode**:
The **LCD** mode where the PC streams every frame to it, as opposed to the **LCD** playing content from its own storage.

## Content

**Library**:
Our own folder of **Themes** and their media, `%APPDATA%\AIOScreenLite\library`, laid out as the **Vendor App**'s. The player reads **Themes** from nowhere else (ADR 0007).

**Import**:
Copying the **Themes** and media of the **Vendor App** and **JLD** into the **Library**, and, only when asked, each **Fan LCD**'s choices in **JLD** into an **LCD table**. The vendor folders are only read.

**Take over**:
The click in the settings window that runs the **Import** with the fans' choices in **JLD** and gives every connected **Fan LCD** an **LCD table**. **JLD** must be closed.

**Theme**:
A layout the **Vendor App** saved: a **Background** plus **Sensor Widgets**, positioned for the **LCD**.
_Avoid_: skin, wallpaper

**Background**:
The video or image that fills a **Theme**.

**Sensor Widget**:
An element of a **Theme** that shows live PC data, such as a temperature, a load or the clock.
_Avoid_: overlay, gauge (unless it is literally a gauge)

**Item**:
Any element of a **Theme**'s `children[]`: a **Sensor Widget**, a fixed text, a **block** (a coloured box), or a kind the player does not draw yet (chart, picture, group).
_Avoid_: element, layer, node (the **Theme Editor**'s "layer list" is its list of **Items**)

**Item id**:
The stable `id` the **Vendor App** gives each **Item**, such as `1796861900002_st02`. Tools name an **Item** by any unique ending of it (`st02`).

## Editing

Spec #24, ADR 0005. So far the **Edited Copy**, `aioscreen theme show|move|set|add|remove`, the **Edit Preview** in the player, the window (open, select, move, scale, duplicate, copy, delete, reorder, undo, save, the inspector, adding readings and texts), Theme management (New Theme, rename, delete, use) and Background editing (swap, position, zoom, still frame) exist.

**Theme Editor**:
The tray app's window for changing a **Theme**: moving, scaling, adding and deleting **Items**, styling them, and swapping the **Background**. `aioscreen theme …` makes the same edits on the command line.
_Avoid_: designer, builder

**Canvas**:
The centre of the **Theme Editor**: the picture the player's own renderer draws of the document, fitted to the window (Ctrl+wheel zooms, a middle drag pans), with selection boxes, scale handles, snap guides and, with "Hide the camera hole" on, the hidden strip, the margin and the hole drawn over it. It uses the same Background, fonts and readings as the **LCD**, at the LCD's frame size. What the panel does not show of it is black.

**Edited Copy**:
The **Theme** the first edit of a **Vendor App** **Theme** makes, named "<name> (edited)" (or the new name, when that edit renames it) and marked as ours. Later edits save into it; the original is never written.

**Edit Preview**:
The **LCD** playing the **Theme Editor**'s unsaved edits while the editor is open, ignoring **Triggers** and **App Rules** except display asleep. The player takes the document from the tray app (or, for a developer, from a file) and applies the newest at most four times a second; a new video **Background** builds its **Frame Cache** aside while the previous frame stays up.

**Still Frame**:
The one frame of a video or moving GIF **Background** the **Canvas** and the card picture show. The **LCD** plays the whole video.

**Blank Theme**:
The empty 2400×1080 **Theme** that **New Theme** writes, named "New Theme" ("New Theme 2", …) and marked as ours, so it saves in place.

**Placeholder**:
A labelled dashed box the **Theme Editor** shows for an **Item** the player cannot draw yet; it can be moved and deleted.

## Playback

**Playback State**:
One of **Playing**, **Paused**, **Stopped** or **LCD Off**.

**Playing**:
The **Background** animates and frames stream to the **LCD**.

**Paused**:
The **Background** is frozen on its last frame, kept ready for an instant resume; **Sensor Widgets** still refresh about once a second.
_Avoid_: suspended

**Stopped**:
The **Background** is unloaded to free memory and the **LCD** shows a static snapshot; **Sensor Widgets** still refresh about once a second.
_Avoid_: off, killed

**LCD Off**:
The **LCD** backlight is off; nothing is drawn and nothing streams.
_Avoid_: blank, sleep

**Frame Cache**:
A **Background** video turned, once, into ready-to-send frames at the **LCD**'s resolution and **Rotation**, so playback doesn't decode the video again.

**Theme watcher**:
The player's watch on the **Library**'s `themes` folder. A **Theme** saved, added or removed there plays or shows in the Theme list within about a second, without a restart; temporary files never count.

**Frame Tap**:
A developer option that writes every frame sent to the **LCD** into a folder, stamped with the **Playback State**. It is the screenshot of the **LCD**.

**Diag**:
A developer option by which the running player reports its own **Playback State**, the reason, frame counts, CPU and memory, read with `aioscreen diag`.

**Trigger**:
A condition on the PC that can change the **Playback State**: another app focused, maximized, fullscreen or playing audio, or the display asleep. A fullscreen window covers its whole monitor with no title bar; a maximized one keeps its title bar. Audio counts only as a real signal for about a second; silent sessions are ignored.

**Trigger Action**:
What a **Trigger** does when it fires: keep running, pause, stop, or turn the **LCD Off**. When several fire, the strongest wins, in that order.

**App Rule**:
A **Trigger Action** bound to a specific program (an executable name) while it is running or while it is focused; it takes precedence over the general **Triggers**, and the strongest of several matching rules wins.
_Avoid_: application rule, per-app setting

**Debounce**:
How long a change must hold before the player follows it (500 ms by default). A flicker, such as alt-tabbing past a maximized window, changes nothing.
