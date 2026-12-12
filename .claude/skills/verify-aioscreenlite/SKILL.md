---
name: verify-aioscreenlite
description: Verify AIOScreenLite end to end with proof. Use to verify, QA, smoke-test or sign off a player change or PR, to capture screenshots, GIFs or LCD-mirror frames as PR evidence, to exercise Triggers with real windows and audio, or to measure CPU and memory.
---

# Verify AIOScreenLite

You run the real player, put the PC into real states, and read the answer back from the player itself. The LCD cannot be screenshotted, so **Frame Tap** is its screenshot: the player writes every frame it sends to a folder. **Diag** (`aioscreen diag`) is ground truth: Playback State, reason, fps, frames, widget texts, CPU and memory, LCD connection.

Run from the repo root with `S=.claude/skills/verify-aioscreenlite/scripts`. Each script's header comment is its manual; read it before first use. Evidence goes in `artifacts/verification/<yyyy-mm-dd>/` (gitignored), named `<feature-id>-<what>.png|gif|txt`.

Read [`features/README.md`](features/README.md) for the recipe of the feature under test. A full sign-off is [`signoff.md`](signoff.md).

## Proof standard

- **Diag is the proof.** A check passes when Diag (or Frame Tap) shows the result. A window or a log line that looks right is a hint.
- **Pair cause and effect.** Every check has a desktop GIF (`capture.py record`, the cause) and an LCD-mirror GIF or PNG (`capture.py lcd-gif`, the effect), recorded over the same moments, plus the Diag text before and after.
- **Look at every image you take.** An image you have not opened is not evidence.
- **BLOCKED — needs human** marks what only a person can do: looking at the physical LCD, unplugging it, listening. State what you tried. Never report one entry point as verified through another, and never pass a BLOCKED check.
- **A fake LCD proves the player, not the panel.** Say "fake transport" in every report that used `-Fake`.

## Steps

1. **Launch.** `session.ps1 launch [-Fake]` builds the commit under test in its own worktree (`../AIOScreenLite-verify`), starts the player with Frame Tap and Diag on, and returns after its first frame. Done when it prints `ready:`.
   - It refuses while the **Vendor App** runs: that app holds COM4, runs elevated, and an agent cannot close it. Ask the user to quit it from its tray icon, or use `-Fake`, which plays on a made-up LCD and never opens COM4.
2. **Doctor.** `session.ps1 doctor`. Done when it prints `OK`. Run it again before each feature and whenever a result surprises you; a `FAIL` means redo the checks since the last `OK`.
3. **Baseline.** Save `aioscreen diag --pipe aioscreenlite-verify` as `baseline-diag.txt`.
4. **Drive.** Follow the feature recipe. `scenario.ps1` creates real Trigger states with windows it spawns; `ui.ps1` drives the tray and settings window. Touch only windows this skill spawned.
5. **Capture.** Start `capture.py record` in the background in the same command as the scenario: `python $S/capture.py record x.gif --seconds 8 & ...scenario...; wait`. Then `capture.py lcd-gif <tap> y.gif --since-ms <start>`. Done when each check has its pair and Diag text.
6. **Clean up.** `scenario.ps1 clear`, then `session.ps1 cleanup` (stops only the player this run started, and turns a real LCD off), then `git worktree remove --force ../AIOScreenLite-verify`. Done when `scenario.ps1 list` is empty and the evidence folder holds every file the report links.

## PR evidence

A PR that changes what the user sees or what the LCD shows carries desktop and LCD-mirror evidence. Commit the images to `pr-<number>/` on the orphan `pr-screenshots` branch (never the feature branch) and embed them as `https://github.com/thisbejann/AIOScreenLite/blob/pr-screenshots/pr-<number>/<file>?raw=true`.

## Measuring

`perf.ps1` runs the player for 60 s per scenario and prints a table of CPU (of the whole machine) and working set. The targets are about 1 % CPU and at most 50 MB. Paste the table into the PR.

## Tests that guard the same things

`cargo test -p aioscreen --test e2e` runs the real binary with a fake LCD against real windows and reads Diag and Frame Tap. It is the repeatable form of these recipes and runs in CI. Scenarios the machine cannot run (no audio device, foreground refused) print `SKIPPED` with the reason; run with `-- --nocapture` to see them.

## Gotchas

- Triggers arrive with #6. Until then the player ignores the PC and Diag reports `state=playing reason=no Triggers yet`; the scenarios still prove the harness creates the state, and `expected_state` in `crates/cli/tests/e2e.rs` is where assertions change.
- A static Theme sends one frame and then only keep-alives, so its LCD GIF has one frame. That is the proof it costs nothing.
- `display-off` blanks the real monitors. Run it only when nobody is at the PC, after asking.
- Diag's `cpu_percent` is since the previous report; the first report covers the whole run.
- `aioscreen diag` without `--pipe` reads the default pipe `aioscreenlite-diag`; this skill's player uses `aioscreenlite-verify`.
