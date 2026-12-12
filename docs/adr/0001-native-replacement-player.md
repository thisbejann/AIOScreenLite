# Replace the Vendor App with a native player instead of patching it

The Vendor App renders each Theme in a hidden Chromium window, screenshots it, and re-encodes the result as a JPEG for every frame it streams to the LCD in Live Mode. That costs about 7% CPU and 520 MB on a Ryzen 5 5600X3D. The targets are about 1% CPU and 50 MB. We will write our own native player that speaks the LCD's serial protocol and reads the Vendor App's Theme files. The Vendor App stays installed only for making and importing Themes and does not run alongside the player.

## Considered Options

- **Patch the Vendor App's `app.asar`**: keeps exact Theme parity, but Chromium and the capture loop set a floor of roughly 300–400 MB and several percent CPU. Every vendor update overwrites the patch, and the code is obfuscated.
- **Wrap the Vendor App** (suspend or kill it on Triggers): little work, but no saving while Playing, and resuming from a kill is a slow cold start.

## Consequences

We own the serial protocol, Theme parsing, Sensor Widget rendering and sensor reading. Widgets may not be pixel-identical to the Vendor App at first.
