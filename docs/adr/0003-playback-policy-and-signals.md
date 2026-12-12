# Playback policy is a pure function; signals are events, not polls

Which Playback State the LCD is in comes from `decide(settings, PC state)`, a pure function, and a player that applies the answer after a debounce. The PC state comes from a `Signals` source the player takes as an injected piece, like the LCD transport and the clock, so tests script the PC and read what reached the fake LCD.

The real source watches Windows by events where Windows has them: WinEvent hooks for the foreground window, minimize, show, hide, destroy and move (a hook only arms a 100 ms timer, so one pass over the windows follows a burst of events), and `GUID_CONSOLE_DISPLAY_STATE` power notifications for the display. Two signals have no event, and are read only while a setting needs them: audio (a session can be active and silent, and Windows has no "signal started" notification, so the default output's peak meter is read five times a second while the audio Trigger is not Keep running) and running programs (a process snapshot every 2 s while an App Rule asks "when running").

## Decisions worth knowing

- **App Rules take precedence over every general Trigger**, display asleep included. A rule that says "keep running while OBS runs" keeps the LCD lit when the display sleeps. That is what "takes precedence" says, and we did not special-case it.
- **Several App Rules that match: the strongest wins**, the same order as Triggers.
- **A fullscreen window is one that covers its whole monitor without a title bar; a maximized one has the title bar.** A borderless game is fullscreen, a maximized browser is maximized, a browser in F11 is fullscreen. Cloaked, minimized, tool and shell windows never count.
- **The first wish is followed at once, and the debounce starts after that.** Starting the player with a game already fullscreen does not show a frame first.
- **Stopped** drops the Background and keeps one snapshot picture; leaving it loads the Background again (a built Frame Cache loads in moments). **Paused** keeps the Background loaded and stops its clock, so resuming continues where it left off.
- **A lost LCD is retried once a second** and put back in the state it should be in; the transport failing never ends the player.

## Consequences

The signal thread and the audio thread cost nothing while the PC is quiet, and the audio thread does not exist as work unless the audio Trigger is set to act. Display sleep is verified in tests by a developer message (`--test-signals`) standing in for the power broadcast; the real broadcast is only checked by a person.
