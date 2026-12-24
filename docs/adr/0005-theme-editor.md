# AIOScreenLite edits Themes itself, by patching the Vendor App's own files

The first spec (issue #1) left Theme editing to the Vendor App. That keeps a 520 MB Electron app installed only to move a clock 20 px, and its editor cannot show what our renderer will draw. The Vendor App's layout and ours differ slightly (ADR 0001), so a Theme laid out there can land a few pixels off on the LCD. We reverse that decision: the tray app gets a **Theme Editor** window, and `aioscreen theme …` gives the same edits on the command line.

## Decisions

- **The files stay the Vendor App's format, in its folder.** An edited Theme is still a `themes\<n>_<w>_<h>_<label>_<id>.json` file with its media under `media\`, so the Vendor App and the Theme picker both read it. We add no library of our own.
- **Vendor originals are never written.** The first edit of a Theme without our marker makes an **Edited Copy**, "<name> (edited)". The copy carries `"aioscreenlite": {"editedFrom": "<original id>"}`, and later edits save it in place. A blank Theme from New Theme carries `"aioscreenlite": {}` (it was edited from nothing), so it saves in place too; any object there marks a Theme as ours. Renaming one of ours renames its file, keeping the number and id; renaming a Vendor original names the Edited Copy. If the Vendor App re-saves the file and drops the marker, the next edit makes another copy, which costs a file but never an original. Delete is the exception: it sends any Theme, original included, to the Recycle Bin after a confirmation.
- **Edits patch the raw JSON.** The editing code keeps the document as JSON and changes only the fields an edit touches. The lossy parser (`aioscreen_theme`) still turns the result into the model the renderer draws. Fields and Item types we do not understand round-trip unchanged. A typed model of every Vendor field would have to chase the Vendor App's editor, and every gap would lose data on save.
- **Items are addressed by their Item id.** Each entry of `children[]` already has a stable `id` (`1796861900002_st02`). The editor, undo and the CLI all name Items by it. New Items get ids in the same `<ms timestamp>_<4 letters>` form.
- **One editing module, two front ends.** The window and `aioscreen theme show|move|set|add|remove` call the same edit operations, so an agent can make and check any edit through the Frame Tap without driving the window.
- **The canvas is the player's renderer.** The window shows the frame our renderer produces and draws only selection boxes, handles, guides and what the panel hides for the camera hole on top. What you see is what the LCD gets.
- **The LCD previews unsaved edits.** While the editor is open, the player plays the edited Theme at a few updates a second, ignoring Triggers and App Rules except display asleep, and returns to normal on close. Cancel reverts.
- **Writes are atomic.** Each save writes a temporary file in the same folder and replaces the Theme with it in one step. A rename first moves the file to its new name, then writes it the same way. The Theme watcher skips temporary files, and a Theme reloads only when what it parses to differs from what is playing, so a save that matches the LCD changes nothing.
- **Saving renders the preview picture.** Save writes `media\image\<id>.jpg` from our renderer and points `preView` at it.
- **Fonts are found by family name.** The renderer and the font picker share one font database built from the Windows font folders, replacing the `<family>.ttf` file-name guess.

## Considered

- **Keep the Vendor App as the editor:** no work, but it keeps a heavy app installed and shows a different render.
- **Our own Theme format beside the Vendor's:** freedom to add fields, but two libraries, an import step, and Themes the Vendor App no longer sees.
- **Edit the original in place with a backup:** simpler names, but a Vendor update or re-import could clobber the user's work, and an editor bug could damage a Theme the user cannot download again.

## Consequences

- New Item types (charts, pictures) are not editable until the renderer draws them (#23). Until then they show as labelled dashed boxes that can be moved and deleted. Bars, arcs and blocks are drawn, and can be moved and scaled, but have no fields for their colours or measures yet.
- The editor opens only Themes made for the LCD's size (2400×1080).
- Copies add files to the Vendor App's folder. They show up in the Vendor App's own list as well.
