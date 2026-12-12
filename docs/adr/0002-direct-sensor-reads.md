# Read sensors directly through PawnIO and ADLX

Sensor Widgets need CPU temperature, GPU temperature and load. On a Ryzen CPU, the temperature is readable only from kernel mode. We read it through the signed PawnIO driver (the same route LibreHardwareMonitor takes), read the GPU through AMD's ADLX, and read CPU load from Windows performance counters, all from the player itself. Reading HWiNFO or LibreHardwareMonitor shared memory would need another resident tool, and a bundled LibreHardwareMonitor .NET sidecar costs about 40 MB by itself. Either would break the 50 MB budget.

## Consequences

PawnIO is installed once, and the player must run elevated to talk to it. Supporting NVIDIA or Intel GPUs later means adding another vendor API.
