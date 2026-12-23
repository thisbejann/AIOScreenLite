# Read sensors directly through PawnIO and ADLX

Sensor Widgets need CPU temperature, GPU temperature and load. On a Ryzen CPU, the temperature is readable only from kernel mode. We read it through the signed PawnIO driver (the same route LibreHardwareMonitor takes), read the GPU through AMD's ADLX, and read CPU load from Windows performance counters, all from the player itself. Reading HWiNFO or LibreHardwareMonitor shared memory would need another resident tool, and a bundled LibreHardwareMonitor .NET sidecar costs about 40 MB by itself. Either would break the 50 MB budget.

## Consequences

PawnIO is installed once, and the player must run elevated to talk to it. Supporting NVIDIA or Intel GPUs later means adding another vendor API.

CPU load comes from `GetSystemTimes`, the kernel counters that "% Processor Time" is built from, not from PDH: same number, without PDH's start-up time and memory. It matches Task Manager's older "Processor Time", not the newer frequency-scaled "Utility". Memory comes from `GlobalMemoryStatusEx`.

CPU package power comes from the RAPL energy counter, read through the same PawnIO module as the temperature. The counter is 32 bits and wraps within minutes under load, so a difference over more than 60 seconds (paused playback, sleep) is dropped, and the widget shows "--" until the next sample.
