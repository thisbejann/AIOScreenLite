# LCD serial protocol

How the PC talks to the **LCD** (the 6.67" 2400×1080 panel, USB VID `33C3`, PID `7791`, model `D215-NOR-JD9365-6.67inch-hor`, firmware 4.0). Everything here was read out of the **Vendor App**'s `app.asar`, version shipped with LOVINGCOOL MONITOR. Its JavaScript is obfuscated, but property names survive as strings, so the locations below name functions and keys rather than line numbers. `device.js` means `main/_baseClass/device.js`.

The driver is `crates/lcd`. The golden transcripts in `crates/lcd/tests/golden/` show the exact bytes for every sequence below.

## Status of each fact

| Fact | Source | Checked on hardware |
| --- | --- | --- |
| Port settings, packet framing, checksum | code | no |
| Handshake and device-info reply | code; field values from the Vendor App's stored copy of the reply | no |
| Live Mode command and frame format | code | no |
| Frame size 1200×540, JPEG ≤ 120 KB | code (`DEVICE_CONFIG.SIZE_667`) | no |
| Backlight command `0x03` | code (`setLight`), meaning inferred from its name and its 0–100 argument | no |
| Screen off `0x14 [0, 0]` | code (`setMotionBeforeOffScreen`) | no |
| A held port fails to open | Windows behaviour | yes: COM4 open while the Vendor App runs fails with "Access is denied" |

The hardware column stays "no" for the AIO LCD until a session can take COM4 from the Vendor App, which runs elevated (see the PR for #2).

## Fan LCD

The LCD on a Jungle Leopard Interstellar V4 fan speaks the same protocol. Jungle Leopard Display (JLD), its vendor app, is built on the same code base as the **Vendor App**.

| Fact | Value | Source | Checked on hardware |
| --- | --- | --- | --- |
| USB ID | VID `33C3`, PID `7792` | Windows | yes, three fans |
| Handshake and device info | model `TXW818-ST7716-1.5inch-hor`, firmware 3.2, 360×360, `angle` 180, region `fanCoolDevice_v4` | the reply to `aioscreen info --port COMn` | yes, three fans (#56) |
| Live Mode with length and sum around each JPEG | as for firmware above 2.8 | code | yes: a 32 KB 360×360 JPEG shown for 30 s on one fan (#56) |
| Frame size | 360×360, not scaled down | the size it reports | yes, same run |
| Frame budget | at most 80 KB, up to 60 fps | JLD's region profile: 30 KB at 25 fps, 60 KB at 30 fps or 80 KB at 60 fps, by render mode | partly: 56 KB frames at about 22 fps, and 60 fps with small ones |
| Smooth video, and the fps it reaches | 59.9 fps with a 60 fps video, 30.0 with a 30 fps one | `aioscreen play`, 2026-12-24 | yes; not checked by eye |
| Which way is up, and which way `--rotate` turns | the driver turns frames by the reported `angle`, as it does for the AIO LCD, and by `--rotate` clockwise before that. JLD's saved `rotate` does not count from that `angle`: JLD's value plus 180 is ours (ADR 0007) | inferred; JLD's by comparison, 2026-12-24 | JLD's value plus 180, by eye: three fans upright, and the one JLD had at 170 also straight. Not checked alone: that a picture turns clockwise |
| Backlight `0x03` and screen off `0x14` | as for the AIO LCD | inferred | accepted and answered by three fans; not checked by eye |
| Answers | each of `0x03`, `0x11` and `0x14` gets `55 AA 08 00 CC 00` and the sum, 1 to 22 ms later | `aioscreen-lcd` on COM ports, 2026-12-24 | yes, three fans |
| Port closed before the answer is read | the fan stops answering and resets over USB 10 to 20 s after the next open, sometimes under another COM number. `SerialTransport` therefore reads until the LCD is quiet before it closes. A killed process can still cause it. | same | yes: 4 of 4 times when reopened 6 s later, 0 of 12 when the answer was read; reopening within about 1 s often went well |

On the command line, a fan is used only when `--port` names it: without a port, every command takes the AIO LCD. The tray app plays the fans the settings have an `[[lcd]]` table for (ADR 0006). `aioscreen lcds` lists the ports.

## Port

| Setting | Value | Source |
| --- | --- | --- |
| Baud rate | 2,000,000 (`0x1e8480`) | `main/util/serialport.js`, `createClientInstance` |
| DTR | on | same |
| Data bits, parity, stop bits | 8N1 (node-serialport defaults) | same |
| Port lookup | the USB serial port whose VID is in `["33C3"]` and PID in `["7788", "7791"]` | `main/constant/appConstant.js`, `vidWhiteList`, `pidWhiteList` |

Windows lets one process hold a COM port. While the Vendor App runs, opening the port fails with `ERROR_ACCESS_DENIED`.

## Command packets

Every command is one packet (`device.js`, `handleData`):

```
55 AA  LL LL  CC  PP … PP  SS SS
```

| Field | Size | Meaning |
| --- | --- | --- |
| `55 AA` | 2 | magic |
| `LL LL` | 2 | whole packet length, payload + 7, little-endian |
| `CC` | 1 | command |
| `PP …` | n | payload, may be empty |
| `SS SS` | 2 | sum of every preceding byte, `& 0xFFFF`, little-endian |

Example, `getDeviceInfo` with no payload: `55 AA 07 00 06 0C 01` (0x55 + 0xAA + 0x07 + 0x00 + 0x06 = 0x10C).

`device.js` `write` sends a packet and, unless called with `noWait`, waits up to 3 s (`0xbb8`) for a reply.

### Commands we use

| Cmd | Payload | Reply | Vendor App name | Source |
| --- | --- | --- | --- | --- |
| `0x03` | `[level]`, 0–100 | none | `setLight` | `device.js` `getActions().setLight`; called with 100 after connecting (`_baseClass/deviceList.js` `connectDevice`) and 95 (`util/deviceList.js`) |
| `0x06` | none | device-info JSON | `getDeviceInfo` | `device.js` `getActions().getDeviceInfo` |
| `0x11` | none | none | Live Mode on / keep-alive | `device.js` `sendPic`, `keepSending` |
| `0x14` | `[0, 0]` | none | `setMotionBeforeOffScreen`, used for **LCD Off** | `device.js` `getActions().setMotionBeforeOffScreen` |

Other commands seen in the code and not used here: `0x01` restart, `0x0C` firmware upload header, `0x12`/`0x13` startup and standby animation upload, `0x15` motion timeout, `0x16` switch to USB display, `0x20` set region, `0x21` close, `0x23` set serial number, `0x25` motor, `0x26` real-time play timeout (firmware ≥ 4.1).

## Replies

Replies use the same framing as commands. The Vendor App takes bytes 5 to `len − 2` as the payload (`device.js` `listen`, `clientWait`) and does not check the reply's sum. A reply can arrive split across several reads; `clientWait` concatenates chunks until the payload parses.

The payload is either:

- UTF-8 JSON, or
- one status byte from `DeviceConstant.receivedCode` (`appConstant.js`): `01` operation failed, `02` out of memory, `03` internal storage full, `04` SD card full, `05` file not found, `06` file open failed, `07` file write failed.

## Handshake

`device.js` `connect` then `deviceClear`:

1. Open the port.
2. Wait 500 ms.
3. Write raw `FF D9 FF D9` (two JPEG end markers): ends any Live Mode stream still in flight.
4. Write raw `00 00 00 00`: flushes the receive buffer.
5. Wait 200 ms.
6. Send `0x06` and read the reply.

The device-info JSON carries its fields under `data` (the Vendor App reads `{ status, data } = reply`). Fields the driver uses, with this LCD's values as the Vendor App stored them in `%APPDATA%\LOVINGCOOL_MONITOR_INTERNAL\config.json`:

| Field | Value | Meaning |
| --- | --- | --- |
| `model` | `D215-NOR-JD9365-6.67inch-hor` | panel model; `6.67` selects the 6.67" Live Mode profile |
| `uid` | `876E00780422C204000B33020000B004` | serial |
| `version` | `"4.0"` | firmware; above 2.8 frames are wrapped (below) |
| `width`, `height` | 1080, 2400 | panel in its native portrait orientation |
| `angle` | 90 | mounting; at 90 or 270 the Vendor App swaps width and height, so content is 2400×1080 landscape |

The reply also carries storage counters (`i_blocks`, `e_blocks`, …), `diplay_on`, and `region`.

`region` names the panel's region profile: `"lm_v1"` on this LCD. The LCD sends only the name. The Vendor App keeps the profile itself (label `SC70`, `style: {marginTop: 59, borderRadius: 55, overflow: hidden}`) and draws every Theme inside it. The panel is a phone screen with a camera hole at the middle of its top edge, which is the left edge as mounted, so the 59 px margin on that edge (at Live Mode's half scale) keeps the hole on black. AIOScreenLite does the same by default (`DeviceInfo::screen`, issue #18). The `hide_camera_hole = false` setting draws over the whole panel instead.

## Live Mode

`device.js` `sendPic`:

1. Send `0x11` once to enter Live Mode.
2. Send frames, one JPEG per write.
3. While streaming, send `0x11` again every 1.5 s (`keepSending`, interval `0x5dc`).

### Frame format

Firmware above 2.8 (`deviceInfo.version > 2.8`):

```
NN NN NN NN  <JPEG bytes>  SS SS
```

| Field | Size | Meaning |
| --- | --- | --- |
| `NN …` | 4 | JPEG length, little-endian |
| JPEG | n | the frame |
| `SS SS` | 2 | sum of the length bytes and the JPEG, `& 0xFFFF`, little-endian |

Firmware 2.8 and older gets the bare JPEG.

### Frame size and budget

- **Size.** The Vendor App renders the content at its device size (2400×1080 after the `angle` swap) times a scale `rate`, and screenshots that. For models containing `6.67` the rate is 0.5 (`DEVICE_CONFIG.SIZE_667.rate`, applied in `applyDefaultLiveRateScale`), so frames are **1200×540**. The LCD scales them up.
- **Bytes.** At most 120 KB per JPEG for `6.67` models or panels 1024 px or longer (`DEVICE_CONFIG.SIZE_667.maxSize`, `sendPic_getMaxSizeAndRate`). Otherwise 80 KB on firmware above 2.8, 50 KB below. `getSizeBt` starts at quality 100 and steps down by 2 until the JPEG fits. A region profile in the Vendor App's settings can override this (this LCD's `lm_v1` profile allows 200 KB); the driver keeps the 120 KB default.
- **Rate.** 60 fps by default for this model (`SIZE_667.liveRate`); the region profile lowers it to 25 or 30 in the power-saving render modes.
- **Brightness and rotation in the image.** The Vendor App also dims frames in software (`brightnessRatio` 0.8 times the user's level) and rotates the Theme with CSS by the user's `rotate` setting before capture. Neither is part of the wire protocol. `aioscreen show` sends the image undimmed and unrotated unless `--rotate` is given.

### Ending Live Mode

Write raw `FF D9 FF D9` (`getActions().stop`, firmware ≥ 2.8). Without frames or keep-alives the LCD falls back to its own content after a timeout (`setRealTimePlayTimeout`, default 10 s, firmware ≥ 4.1).

## Backlight

- **Level:** `0x03 [level]`, 0–100.
- **Off:** what the Vendor App does when Windows locks or suspends (`main/util/deviceList.js`, `powerMonitor` `lock-screen` and `suspend` handlers): end Live Mode (`FF D9 FF D9`), wait 500 ms, send `0x14 [0, 0]`.
- **On:** the Vendor App's `resume` handler reconnects (handshake), sends `0x03` with the level, and restarts Live Mode. `aioscreen on` does the handshake and `0x03`.
