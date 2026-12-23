# Sensors

Sensor Widgets read the PC directly (ADR 0002). One sample is taken per player tick, about once a second, and every widget is answered from it.

| Vendor App data source | Reading | Where it comes from |
| --- | --- | --- |
| `cpuLayout_temperature` | CPU Tctl, °C | PawnIO `AMDFamily17` module, SMN register `0x00059800` |
| `cpuLayout_utilization` | CPU load, % | `GetSystemTimes` (kernel counters behind "% Processor Time") |
| `cpuLayout_powerDraw` | CPU package power, W | PawnIO `AMDFamily17` module, RAPL energy counter (MSR `0xC001029B`, unit in `0xC0010299`) over the time between samples |
| `graphics_temperature` | GPU edge temperature, °C | AMD ADLX `GPUTemperature` |
| `graphics_utilization` | GPU load, % | AMD ADLX `GPUUsage` |
| `graphics_powerDraw` | GPU board power, W | AMD ADLX `GPUTotalBoardPower` (else `GPUPower`) |
| `memLayout_utilization` / `_used` / `_total` | RAM, % / GB / GB | `GlobalMemoryStatusEx` |
| `time_current`, `time_current_12h` | the clock | the player's clock |

A reading that cannot be had shows "--". When a sensor cannot start, the player logs one line saying why and carries on.

## Installing PawnIO for CPU temperature and power

CPU temperature and power need the signed PawnIO driver, its `AMDFamily17` module, and an elevated player. The install script (a later ticket) automates this; by hand:

1. Install PawnIO from <https://pawnio.eu>. It installs the driver and `C:\Program Files\PawnIO\PawnIOLib.dll`.
2. Download the PawnIO.Modules release from <https://github.com/namazso/PawnIO.Modules/releases> and copy `AMDFamily17.bin` to `C:\Program Files\PawnIO\modules\`. The player also looks in a `modules` folder beside `aioscreen.exe`, and in the folder named by the environment variable `AIOSCREEN_PAWNIO_MODULES`.
3. Run the player from an elevated terminal.

The module is loaded into a kernel driver, so keep the folder you put it in writable by administrators only (the `Program Files` folder already is).

Without these, `cpuLayout_temperature` and `cpuLayout_powerDraw` show "--" and the player logs `CPU temperature and power show "--": <reason>` (not installed, module missing, or needs elevation).

Only AMD Ryzen (family 17h and later) is supported. GPU readings need an AMD Radeon driver (`amdadlx64.dll`).
