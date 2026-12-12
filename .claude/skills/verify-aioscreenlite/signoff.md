# Full sign-off

For "verify / QA / sign off this PR": every feature in [`features/`](features/README.md), plus the audits below, written up as one report. For a single change, drive only the features it touches.

## 1. Setup

1. Launch and doctor as in SKILL.md; say whether the LCD was real or fake.
2. `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings`; record the counts and any `SKIPPED` scenarios.
3. Baseline Diag → `baseline-diag.txt`.

## 2. Functionality

Run every feature file's recipe. BLOCKED checks are listed with what was tried.

## 3. Cost

| ID | Check | Pass when |
| --- | --- | --- |
| C1 | `perf.ps1` static row | About 1 % CPU or less, working set at most 50 MB |
| C2 | Frame Tap and Diag off | `aioscreen diag` finds no pipe; no tap folder is created |
| C3 | Idle frames | A static Theme's `frames_sent` stays flat across 10 s |

## 4. Safety

| ID | Check | Pass when |
| --- | --- | --- |
| S1 | Clean quit | After Ctrl+C, a real LCD is off (BLOCKED — needs human to look); with `-Fake`, the run exits 0 |
| S2 | No network | `Get-NetTCPConnection -OwningProcess <pid>` and UDP are empty |
| S3 | Pipe surface | The Diag pipe serves read-only text; nothing is accepted from clients |
| S4 | Frame Tap growth | `--tap-keep N` bounds the folder |

## 5. Report

One Markdown file in the evidence folder: commit, LCD real or fake, each check as PASS, FAIL or BLOCKED — needs human, linked evidence, and the perf table.
