# Getting started

A Rust desktop editor and standalone player for pixel displays. This first version focuses on composing scenes, sequencing short animations and driving an Action BK-Light panel.

## Run

For a portable installation, download the [Studio release](https://github.com/Zeffuro/fay-pixel-studio/releases) for your system. On Windows, extract the full `windows-msvc.zip` archive to a writable folder and open `fay-pixel-studio.exe`. The Stream Deck installer is optional. Continue with [First launch](#first-launch).

### Build from source

Use stable Rust with the platform's native build tools. Windows builds use the MSVC toolchain and Windows SDK. On Linux, install pkg-config, D-Bus and ALSA development headers and an OpenGL-capable desktop. On X11, install the xkbcommon X11 runtime (`libxkbcommon-x11-0` on Ubuntu). Bluetooth output also needs a working system Bluetooth service and permission to use it.

```sh
cargo run --locked --release
cargo run --locked --release -p fay-player -- projects/north-pole/north-pole.json
```

## First launch

1. Pick your language and theme. Choose **Explore without a display** or scan for your Bluetooth panel. Check the dimensions. **Test connection** checks the link without displaying anything.
2. Choose standalone scenes such as **Audio EQ**, **Clock** and **Text**. They appear in **Scenes**. Add them to a playlist when you want them to rotate. In an empty profile you can also load the six-cue **North Pole** example. Configure EQ in **Plugins → Audio EQ**.
3. Pick the plugin tabs you want beside Canvas. Open a hidden tab again from **Plugins**. Choose teams in Football and connect accounts in Stream Alerts.
4. Choose the output monitor position, LED appearance and editing preferences. **Finish setup** saves your choices. **Save and play on display** starts an eligible playlist when offered. [Panel memory](#how-panel-memory-works) stays opt-in.

To revisit setup, close any open drawing and choose **Settings → General → Run setup again** in a managed profile. During playback, choose **Stop playback and run setup**. Scheduling pauses during setup and resumes from the current minute when you leave the wizard.

Right-click the output monitor during playback to move it between the top and bottom bars or toggle LED gaps.

Choose a language in **Settings → General** or follow the system language. Studio, its source controls and the football plugin support English, Dutch, German, Spanish, French, Italian, Polish, Brazilian Portuguese, Russian, Japanese, Korean, Simplified Chinese and Traditional Chinese. New clock and date layers follow the interface language. You can override it per layer. For text beyond the bundled character set, choose an installed font that covers your script.

### Start with Windows

In setup or **Settings → General**, turn on **Start with Windows** to open Studio when you sign in. It's off by default. Choose **Start minimized to the system tray** to keep the window hidden at sign-in. Open Studio again to show it. **Close to system tray** controls what happens when you close the window.

Automatic playback still follows **Displays → Play on startup** and your schedule. If Studio doesn't launch, check **Startup apps** in Windows Settings. Turn off **Start with Windows** before removing the portable folder. If you move Studio, enable it again from the new location.

### Control playback from the tray

Right-click the Studio icon. **Panel mode** switches between **Manual scenes** and **Timed playlist**. Pick a name under **Scenes** or **Playlists** to switch directly. A checkmark shows what's playing. Choosing a playlist here leaves your editing selection intact. If you're previewing, the switch stays in preview. From idle, Studio uses the configured display or starts a preview if there isn't one.

- **Blank display** holds the output black and keeps the connection open. Use **Resume playback** to continue. Alerts received while blanked won't play afterward.
- **Stop playback** clears the output and disconnects. Schedules and idle alerts can start output again. Use **Resume playback** to restart the last available scene or playlist from the beginning.

If switching is unavailable, check the message beside **Show Studio**. Resume paused or blanked playback, finish any open dialog or wait for a temporary item to finish. Empty playlists are marked in the menu.

The playback bar also has a blank display button. If a transfer is in progress, the panel may take a moment to go dark.

### Global shortcuts

In **Settings → General**, turn on **Global shortcuts** to assign keys to show Studio, switch scenes or playback mode, stop, blank or resume. Shortcuts take effect immediately, work while Studio is hidden and can change live output. Duplicate assignments disable both actions. If another app holds a shortcut, change the combination or release it and retry. Supported on Windows, macOS and X11.

### Find a command

Press **Ctrl+K** (**Cmd+K** on macOS) and type a scene, playlist, plugin, setting or action. Use the arrow keys and Enter to choose a result, or Escape to close the search. Choosing a scene or playlist opens it for editing. The palette asks before refreshing external data or resetting session counters.

### Troubleshoot playback

- **Actions → Output inspector** shows the current output, what started it, the next playlist cue and any waiting alerts. During a scheduled insert or alert, check the playlist cue underneath it. The last external command is shown separately. Click the preview to open Output.
- **Actions → Preflight** checks linked files, scene and playlist references, OBS mappings, alert rules, schedule conflicts and display status. Click a section name to investigate a warning, then run the checks again after editing. For a missing file on an unlocked scene layer, choose **Relink…** and select the replacement media or UTF-8 text file. Studio checks local file availability and existing connections without playing media or connecting to a display.
- **Actions → Event history** keeps the last 200 Football and Stream Alerts decisions in memory for this session. Search by source or reason, or use **Skipped only**. **Started** means Studio began playback. The history doesn't record message text or confirm what appeared on the panel.
- **Actions → Display diagnostics** shows the output mode, saved slots and transfer errors. During live frame playback, compare completed sends per second, the duration and age of the last send, and dropped frames for each display. Studio can't measure the panel's internal animation speed or the time it takes the LEDs to respond.

If live frames work but the panel loops old clips, open **Displays → Re-upload on next play**, stop and restart the playlist. Studio remembers successful uploads by Bluetooth address. It cannot read the artwork back. Re-uploading can replace the clips in the managed range. For a panel also used by another app or computer, **Shared panel** refreshes managed clips at every playlist start. To avoid writing slots, stop playback and select **Manage slots → Use temporary memory**.

During setup the counter counts finished clips. The percentage tracks the current slot, which still needs the panel’s acknowledgement at 100%. If an upload times out, disconnect other controllers and reconnect with Bluetooth writes set to **Automatic**. Studio keeps completed clips in normal mode. If the panel still shows the wrong content, use **Actions → Display diagnostics → Export diagnostics**. Inspect the ZIP before sharing it. Studio keeps two local logs of up to 256 KiB each. Reports include firmware, timing, slot numbers and error categories. They exclude addresses, scene names, media, accounts and raw error messages.

Expand **Playlist** in diagnostics to compare slot assignments with the playback mode observed when each cue runs. The graph samples the last 90 observed writes per route. P50 shows the median send time and P95 shows the slow end of the range. Recent errors stay available across reconnects in the same session.

With playback stopped, set **Displays → Bluetooth retries** to 1–8 to retry failed connections and interrupted playback. The default is off. Studio waits 2 seconds, then doubles the delay up to 32 seconds. **Cancel** or **Stop** ends recovery. A reconnect starts the playlist from the beginning or restores the manual scene. Temporary takeovers and one-off alerts are excluded.

On compatible 64×16 panels, **Direct return after live frames** selects the saved clips before leaving live mode. It also starts sending the first live frame early so the panel has time to receive it before its saved loop repeats. Turn it off if transitions look worse or the saved loop fails to resume. The delay adjusts the preview only.

On supported 64×16 panels with direct return enabled, **Auto-calibrate from Bluetooth** adjusts when Studio starts sending the first live frame after saved clips. It begins at 550 ms and adapts after three successful switches per connection. The lead never exceeds a quarter of the outgoing cue. It measures acknowledgements, so a visible flash can still depend on firmware. Stop playback to set a fixed lead instead. The separate slot delay controls the opposite direction.

### Show playback in OBS

Open **Actions → OBS Studio** and enable **Share output with OBS** once. Studio remembers this choice and starts the local feed on future normal launches. The feed includes playback and alerts. Turn sharing off to stop it. Keep the links private.

1. Choose **Add to OBS…**. On Windows the chooser opens in a small Edge window when available. Elsewhere it opens in your browser.
2. Hover over the four links to preview them. **LED preview** shows round dots with the canvas lighting. **Pixels** shows square pixels. Choose **Black background** for a panel or **Transparent** to overlay the image on video.
3. Drag one link onto the OBS preview. Each link adds a separate Browser source. If you see squares behind the dots, hide the old source with its eye icon.

To change an existing source, choose **Copy URL**, pick a style and replace the URL in the source’s **Properties**. Other sources keep their own styles. For a 64×16 panel, use 1024×256 at 30 FPS. Studio supplies up to about 15 updates per second. For crisp pixels when resizing, choose **Scale Filtering → Point**. If OBS opened before Studio, refresh the source once the feed is available.

### Switch the panel from OBS

In OBS, open **Tools → WebSocket Server Settings** and enable the server and authentication. In Studio’s **OBS Studio** dock, enter the port and password. **Remember password** saves the password in the system credential store after a successful connection. Disconnect to use **Forget password**.

Assign scenes or playlists and choose **Dry run**. Select an OBS scene to check its destination, or leave **Program** selected to watch changes without switching the panel. Enable **Sync with OBS scenes** when ready. Changes to the on-air scene switch Studio’s output even in **Studio Mode**. Previewing a scene in OBS has no effect.

Studio saves links locally by profile, OBS port, collection and scene ID. Scenes without IDs have temporary links. A fresh connection requires enabling sync again. An automatic reconnect to the same scenes resumes active sync without replaying missed changes. Sharing and sync work independently.

## Updating Studio

If you're using v0.1.0, close Studio and extract the full [new release](https://github.com/Zeffuro/fay-pixel-studio/releases) into a new writable folder once. Launch Studio from there. Keep the old folder if you have linked media in it.

From v0.1.1, open **Project → Check for updates**. In **Settings → Updates**, enable **Include prereleases** to follow test builds. Portable installations check GitHub daily by default. You can turn off **Check daily** and still check manually. **Skip this version** hides the reminder.

Choose **Update and restart** when you're ready to interrupt playback and reset session counters. Finish open drawings and transfers first. Studio saves your profile and preferences, replaces the app, player and documentation, then relaunches. Keep the original file names and folder structure. Source builds and standalone copies of the executable require manual updates.

Studio checks the download size and SHA-256 digest against GitHub's release metadata. You can also [verify the build provenance](https://github.com/Zeffuro/fay-pixel-studio/blob/main/docs/releasing.md#verify-a-download). Windows builds are unsigned and may trigger a SmartScreen warning.

Studio keeps one previous version in `.fay-pixel-studio-previous` and attempts to roll back if replacement or relaunch fails. Your profiles, linked media, North Pole sample and installed Stream Deck plugin stay in place.

Before switching back manually, back up your profiles and workspace settings. Older versions can discard newer settings, folders, keyframes and transitions when they autosave. Close Studio and copy the contents of the previous version folder except `.portable-backup` back into the installation folder. Open a copy of your older profile and keep the newer one for when you upgrade again.

## Output styles

Use **Settings → Text** to set the font, color, spacing and scrolling for new text layers. Existing layers keep their settings.

In **Settings**, search for **Output styles**. Save a named style, then choose which groups to apply. **Football** covers the scoreboard, next match, kickoff countdown and event lettering. Turn on the separate wording options to restore saved football or Stream Alerts text. Your custom icons, alert routing and saved scenes stay in place.

## Scenes and playlists

Under **Display mode**, choose **Manual scenes** to keep one scene on screen. Click another scene to switch immediately. **Timed playlist** plays scenes in order for their assigned durations. While the playlist runs, selecting a scene opens it for editing. **Show on display** switches to manual control. Returning to a saved loop restarts the interrupted cue from its slot.

Turn on **Studio Mode** in the toolbar to edit the next scene while the current output continues in the corner monitor. Select a scene or use the scene arrows, edit it and click **Send to output**. The selected scene takes over until you return to the playlist or send another scene. Timed cues, events and explicit external controls stay active.

Use the **Cut** menu beside **Send to output** to choose an immediate cut, fade, directional wipe, slide or pixel dissolve. Set the duration for animated transitions. Studio blends the current frame into the new scene on a manual send. A stopped output starts immediately.

### Reuse a scene or playlist

In **Playlist**, drag a row to change its position. Each row is a cue with its own duration. Right-click a cue or a scene to choose a destination.

| What you want | What to choose |
| --- | --- |
| Keep one scene in sync across playlists | **Add to playlist**. Edits to the scene appear everywhere it’s used. |
| Change a scene for another playlist | **Copy to playlist**. You get a separate scene with its own layers. |
| Change just one occurrence of a scene | **Make independent**. The copy replaces that cue in place and keeps its duration. |
| Start with a whole playlist | **Duplicate playlist** beside the playlist name. Check **Make independent copies** to copy the scenes and nested playlists too. |

Copies still use the same media files. To find every direct use of a scene, select it in **Scenes** and open **Linked playlists** in the Inspector. Choose a cue number to jump to that exact occurrence. For a nested playlist, select its row and choose **Edit playlist** in the Inspector.

Select a scene, open **Templates** and check **Use as template**. You can also mark it from its right-click menu. Choose a template, name your copy and customize its text, images and colors. Check **Add to playlist** to choose a destination and cue duration. Leave it unchecked to save the copy in **Scenes** only.

The new scene and its nested scenes are independent. Image files stay linked. Live data and linked text files are omitted from the template preview.

### Organize scenes and layers

Star scenes for quick access. Use **Folders** to create a folder, then right-click a scene and choose **Move to folder**. Search and favorites work together with the folder filter. Removing a folder keeps its scenes. Reordering filtered results keeps hidden scenes in their previous positions.

**Layers** lists the contents of the selected scene. Drag a layer on the canvas or nudge it with the arrow keys. Right-click a layer on the canvas or in the list for **Order** and **Transform**. Ctrl+Up or Ctrl+Down moves one level, and Ctrl+Home or Ctrl+End jumps to the top or bottom. Ctrl+Shift+C and Ctrl+Shift+V copy and paste geometry while preserving the destination’s opacity, speed and content.

In **Football → Live football**, the match dashboard shows the score, clock, starting lineups, recent events and upcoming fixtures. Select a starter to open player details.

Open **Plugins → Pixel editor** or choose **Add layer → Pixel art** to draw. Right-click to erase. Use **Select** to move an area, copy it to the next frame or split it into a layer. Set **In-between frames** before dragging to animate a move. **Apply** saves the drawing in the scene. Reopen it from the Inspector.

Use **Pixel library** to name and save a drawing or selection for reuse in the same project. Saved sprites keep their layers and frame timing even if you cancel the current drawing.

Drag a saved sprite onto the drawing to place it. Aseprite imports preserve ordinary layers and frame timing. When a blend or group opacity needs a composite, Studio adds a visible **[Merged]** layer and keeps the original layers hidden. Editing a hidden layer leaves the merged pixels unchanged.

Export a sprite to keep editable frames, a PNG for the current frame or a GIF for the animation. An active selection crops the export.

If the saved loop is ahead of the preview or behind it, open **Sync preview** in the timeline and click the scene as it starts on the display. This adjusts Studio’s clock without sending a command.

For a BK-Light 64 × 16 with firmware 14.02 / 7.04, **Displays** offers **Direct return after EQ**. If the bars linger, set **Preview delay after EQ** to the measured gap. This adjustment belongs to that display and applies once on return to saved slots.

On **Canvas**, scroll to zoom, drag with the middle button to pan and click **Fit** to reset. Turn on **Bounds** to resize layers with handles. Alt-drag an edge to crop it. Lock a layer in **Layers** to keep it in place. The corner monitor shows estimated output during playback. Click it to open **Output**.

In **Displays**, add up to four panels and pick their positions. A pair can sit side by side or stack vertically. Leave addresses empty to try the combined canvas offline.

In **Quick text**, **Panel text** sends fixed 8 × 16 character masks for the panel to animate. **Styled text** renders compact lettering, opacity, edges, outlines and shadows. Set size to zero for the original pixel grid. Tiny fits 16 letters across a 64-pixel display, Medium fits 10 and Arcade fits 8.

Tiny5 uses the [SIL Open Font License](../plugins/sources/fonts/OFL-Tiny5.txt). Python imports keep Tiny5 and use Hack for other fonts.

Select a scene and open **Add to playlist**. The button shows the current playlist. Choose a destination from the menu to add the scene as a timed cue.

**North Pole** loops six Christmas cues in 48 seconds. Choose **Rehearse playlist** or right-click a cue and choose **Rehearse cue** to watch it locally while the display keeps playing. The timeline shows the running version until you choose **Play updated playlist**.

To delete a playlist, click the bin beside its name. Review the affected cues and schedule rows before confirming. Your scenes stay in the library. Deleting the last playlist creates an empty one.

Click anywhere inside a timeline card to play from that position. During output the timeline follows the playing snapshot, including expanded nested playlists. While stopped a click starts local preview. On a Bluetooth panel an active transfer finishes first, then Studio sends the remaining portion of the requested cue. **LED gaps** and **Preview light** affect only the preview.

Open **Settings** with Ctrl+, to search in English or Dutch. In **Preview**, you can enable LED gaps separately for the corner output monitor, Pixel editor and frame previews. All three start off and use the canvas lighting settings when enabled. Right-click the corner monitor to change its setting directly.

Turn on **Darker off pixels** to keep black and near-black LEDs dim as you raise the preview light. **Sync redraws to monitor** requests continuous redraws during focused playback and can increase GPU use.

Studio autosaves edits and reopens the last profile you used. Under **Profiles → New profile**, start blank or use the six-cue **North Pole** template. **Project → Save project only…** exports the project file and keeps the profile active.

To remove a profile, switch to another profile first. Open **Profiles**, click the bin beside the old profile and confirm. Studio keeps at least one profile. Removal takes the profile out of the list and leaves its project file and media on disk for recovery.

On supported desktops, closing the window keeps the app running. Open Studio again to restore it. **Project → Quit** exits. Change this in **Settings → General**. **Settings → Displays** can leave a confirmed slot loop playing after quit. Live alerts and audio require Studio to stay running.

### Reuse and animate artwork

- Select a scene to open Canvas. Disable **Open Canvas on scene selection** in Settings if you prefer to stay in the current dock.
- Type `{` in a text layer or progress value to suggest variables. Use the arrow keys to select, Enter or Tab to insert and Escape to dismiss.
- **Actions → Asset browser** finds media used by this project and drawings saved in its Pixel library. Mark favorites, preview animations and insert a copy as a layer or a new scene. Refresh after replacing a linked file.
- **Layers → Linked scene** embeds another scene. Edits to the original appear in every parent. Remove links before deleting that scene.
- **Inspector → Keyframes** animates position, rotation, opacity and color. Positions and angles are offsets from the layer transform. Opacity scales the base opacity.
- **Playlist → Transition** applies a fade, wipe, slide or pixel dissolve during the incoming cue. For slides and wipes, the arrow shows the direction of motion. It uses the previous cue’s final image and keeps the total duration unchanged. Animated transitions use rendered playback. Choose **Cut** to keep eligible cues in panel memory. Studio Mode has a separate transition control.
- **Add layer → Progress bar** accepts a number or a numeric variable. Try `{donation.total}` for the session total in the selected currency or `{football.home_score}` for a match. Set a target, choose the fill direction and optionally hide the track. Timer mode measures seconds from the start of the cue.

## New Year's Eve

1. Open **Actions > Community Library** and choose **New Year's Eve** under **Included with Studio**. Expand **Customize** to set the greeting, countdown color and fireworks duration. **Rehearse midnight** starts 15 seconds before the change of year and leaves the panel alone.
2. Choose **Review and import…** and **Add to current profile**. If that option is unavailable, import as a new profile and open it from **Profiles**. This gives you editable scenes and playlists. The calendar event arrives switched off.
3. Start your usual playlist with **Play on displays** and check that the physical panel is playing. A preview-only session keeps the show in preview. Choose **Test on display** in the Library for a short rehearsal.
4. In **Schedule > Calendar**, check the December 31 start time, **Repeat yearly** and whether to hold new alerts. Enable the event and **Enable schedule**. Keep Studio open and leave the computer awake. Studio uses the computer's local clock.

The show starts at 23:00. The countdown changes at 23:55 and 23:59, then fills the display for the last ten seconds. At midnight the new year appears over fireworks. After 15 seconds your greeting scrolls over confetti. The finale runs from 00:01 to 00:15 by default, then Studio returns to the previous playback. Starting late skips ahead to the current part of the show.

For a hardware rehearsal, start playback on your display, then choose **Test on display** in the Library. This temporarily takes over the panel for the last 15 seconds of the countdown, the midnight reveal and one sample of the finale. It skips the greeting and returns to playback without importing a pack or enabling the schedule.

**Panel loops for the finale** is on by default for 64×16 and 32×32. It turns the fireworks playlist into three short animations. With automatic panel memory enabled, Studio preloads them into spare managed slots at the start of the show. It reuses matching clips and keeps the current playlist and alert slots intact. **Test on display** waits for its sample loop to load before starting the countdown.

If you join late or run out of slots, Studio can still send a temporary loop or use live frames. The countdown, midnight reveal and greeting run live. Turn off panel loops before importing if you prefer live particles throughout.

For a different occasion, add a **Countdown** layer with a local target time or put `{countdown.until:2027-01-01 00:00:00}` in a text layer. Add **Particles** for fireworks, confetti, snow, sparks or falling stars. Schedule the scene or a playlist under **Calendar**. To share the timing with the artwork, select the event when exporting a creation.

**Check for new packs** loads the [community catalog](https://github.com/Zeffuro/fay-pixel-community) on request. **My display** filters downloads by canvas size. A mismatched layout can crop text or stretch artwork. Styles work across sizes. The included collection works offline.

Shared creations carry canvas dimensions and layout. Adding one to your profile keeps your own Bluetooth connection, brightness and panel memory permissions. A new profile starts with a virtual display. Connect it to your hardware under **Displays**. Only enable automatic memory if Studio may overwrite the selected slots. For the smoothest finale, leave room for three loops beyond any reserved slots.

### Share with the community

1. Open **Actions → Community Library → Prepare a submission**. Choose a scene, playlist or calendar event and select **Generate preview and review**.
2. Check the names, text, media and event date for private information. The preview only shows a sample. Edit the catalog name, ID and tags, then confirm you can share the content under the MIT license.
3. Choose **Export to a new folder** and select a parent folder. Studio creates a new subfolder with the pack and `entry.json`. Nothing is uploaded. Test the pack in a fresh profile before following the [contribution guide](https://github.com/Zeffuro/fay-pixel-community/blob/main/CONTRIBUTING.md).

## Schedule

Use **Schedule → Calendar** to see a month at a time. Underlined days have entries. Select a day to see the events and timed inserts, then select an entry to edit it. Orange warns about overlapping times. **Actions → Preflight** also checks for upcoming conflicts.

Choose **Add event** on the day you want. Set the local date and time, pick a playlist or scene, and set the duration for a scene. New or edited events are drafts. Check **Enable this event** and **Enable schedule**, then keep Studio open. **Schedule off** means the event is enabled but automatic playback is off.

For a daily clock, open **Schedule > Timed inserts**, add a row, choose **Scene**, then select your clock, time and duration. Save the row and check **Enable schedule**. Studio uses local time and must stay open. It can run in the tray.

Rows at the same time play once in list order. Alerts take priority. Studio then returns to the previous scene or playlist. A stored GIF may restart from the beginning.

Use **Rotation** to play several playlists and scenes in order. **Start rotation** applies changes. **Events** controls which services can interrupt playback and when to show automatic match coverage.

## Text

During playback, choose **Quick text** to preview a message, then **Show during playback** to interrupt the playlist for up to ten seconds. Playback resumes automatically. The message uses temporary memory.

For a playlist cue, choose **Add layer → Native text**. A single full-screen, untransformed layer on an upright 64×16 BK-Light lets the panel animate up to 255 glyphs. The preview estimates motion and timing. In mixed playlists Studio recalls matching saved clips and uploads other animations to temporary memory. Layers with transforms, mixed scenes, other layouts and mid-cue seeks use rendered pixels. Use **Text / ticker** for adjustable font size and spacing. **Fit duration to scene** uses the longest visible animation or ticker pass.

**Scroll right** keeps the message readable. **Scroll right (reversed)** shows the characters in reverse order. Both use the same panel effect.

### Now playing

Open **Widgets → Now playing** and choose a UTF-8 text file. Put the title, artist and album on separate lines, starting with the title. On Windows you can also choose the currently playing media session, which can include browser titles. Check the preview before sending it live. The source starts off and Studio reads the selected source about once a second.

Save the widget as a scene or use `{music.track}` for the combined artist and title in a text template. Use `{music.title}`, `{music.artist}` and `{music.album}` separately for custom layouts. Choosing **Off** clears the fields.

## Audio EQ

In **Plugins → Audio EQ**, pick a playback device or input. On Windows, choosing a specific playback channel such as Sonar Media enables **Follow EQ scenes** by default. It listens during EQ playback and stops when the scene ends. Use **Start** for manual listening, including microphones. Closing the window ends manual listening. Linux requires a playback monitor and macOS requires a loopback input for system audio.

**Auto gain** adapts to volume changes. Turn it off for manual gain up to 100×. **Built-in** offers 16 spectrum bands, mirror, waveform and peak views. **Panel rhythm** sends 11 levels to a compatible 64×16 display with a single untransformed layer.

For a single full-screen built-in EQ on a 64×16 BK-Light display, try **Smooth panel transitions** with **Auto** transfer. The panel plays three 40 ms frames per update. This trades some responsiveness for smoother motion and uses no saved slots.

Choose **Save as scene** for a standalone EQ or **Add to playlist** for a timed cue. Use **Audio input** to change the device for all EQ layers.

On Windows, Studio uses Direct3D 12 by default. Set `FAY_OPENGL=1` before launch to use OpenGL.

## BK-Light controls

Use **Plugins → Test panel effects** to preview a mode or try it during playback. Clock faces 1–8 use local time.

New installations start with 50% gaps, 180% preview light and 50% bloom. To apply these defaults to an existing installation, choose **BK-Light 64 × 16** in **Settings → Preview**. **Vivid LEDs** keeps the glow tight and saturated. **Darker off pixels** helps separate adjacent dots. Set **Bloom** to 0% for clean dots. These options only affect Studio’s preview. Adjust hardware brightness under **Displays**.

Choose **Add layer** for a panel clock, rhythm bars, rhythm frame, scoreboard or stopwatch. **Use panel firmware** applies to a single full-size layer on an upright 64×16 display. Turn it off for Studio rendering. The preview approximates firmware timing, brightness and colors. On this model, scores use fixed panel text and Studio draws the stopwatch.

Stop playback and open **Displays → Hardware controls** for power, device brightness and a temporary pixel sketch. **Stream individual frames → Stream raw RGB** enables experimental uncompressed streaming on the 64×16. Keep Studio connected while using it.

## Football

In **Players**, select a starter on either formation to see their details. Positions are approximate when the feed lacks coordinates. In **Player history**, open **Season statistics**, pin a player and search for another to compare. Switch between July–June and calendar years. Totals cover completed matches in your local archive. Missing data can leave gaps.

Use **Player rules** under Alerts to match a player by ESPN ID or full name and show a scene copy for a goal or card. The first matching rule wins. Copy the scene again after editing it. **Event simulator** lets you mix football and stream events, reorder them and rehearse locally without sending anything to a display.

Once you're following a team, open **Football → Live football**. **Match day** shows the current or upcoming fixture, the last ESPN check, available starters and the alert status. Open **Players**, **Alerts** or **Event history** from there.

Choose **Football → Players** to see who's playing. Select **Followed match** for the current fixture or **Match archive** to pick a saved game. Search by name, shirt number, team or position. Select a player to see their match stats when available. Lineups may be published shortly before kickoff.

To follow one player across games, press **Ctrl+K** and search for **Player history**, or open it under **Football → Players**. Search saved lineups by player name or ESPN ID. Select a player to see their matches, then choose **Show lineup** to see their teammates. Refresh to include newly archived games. The search reads your local archive and skips unreadable reports.

Use **Live football** to choose matches, **Live scoreboard** to style the score and countdown, and **Alerts** to configure match events. **Schedule → Events** controls which sources can interrupt playback. For a replay, open **Match archive**. Use **Manual match** to enter scores yourself.

Open **Plugins** to enable live football or open the manual editor. In the Football tab, follow Feyenoord, browse clubs or choose a fixture by competition and date. Use **Add club or match** to follow more teams. Studio checks ESPN for today's fixtures every five minutes when idle, every minute for upcoming games and every 15 seconds during play. Teams in the same competition share a request. The first score sets a baseline. Later goals, kick-off, half-time and full-time can interrupt playback. The feed can lag the match.

In **Alert visuals**, choose **Built-in**, **Panel text**, a GIF or image, or a copy of a project scene separately for the celebration, score, kickoff, halftime and full time. Scene copies keep media linked. Select the scene again to pick up layer edits.

**Scoreboard style** sets separate fonts, size limits and colors for the score and clock. A size of zero fits the row automatically. The manual editor keeps these choices with the match.

At half-time and full-time, the scoreboard keeps the final minute and added time when the feed provides them. If a final report omits the clock, Studio can use the time from the matching final score.

Open **Match events → Player names and banners** to choose how player names fit, set the banner font and adjust the text color. Live events, lineups and archive replays share these settings. You can save them in an output style. A color chosen for an individual banner takes precedence.

In **Match events**, enable extra alerts such as cards, substitutions or VAR. Choose **Cards**, **Banner** or **Cards then banner**. The archive has its own playback choice. Both use the designs in **Event labels, icons and banners**. Select a category, draw with the left mouse button and erase with the right. Leave the label blank to keep the score or original caption.

Choose **Illustrated banners** to preview a set of messages with badges, portraits and event colors. **Reset this message** restores the selected event. **Restore all messages** restores automatic captions and default text styling for every event. These changes apply to both live alerts and replays and keep your icon drawings. If a player photo is missing, Studio uses your player icon or a numbered shirt.

When several incidents arrive together, **Skip football alerts waiting longer than** sets how long each alert can wait to start. The default is 30 seconds. Set it to 0 to disable expiration. The queue still has limited space, and you can cancel pending alerts.

Under **Preview data**, choose an incident from the followed match, the open archive match or the example. Studio uses the score at the time of the incident. In the archive, select a single event to preview that play. **Test this event on display** plays the preview once at normal speed, even when the archive replay speed is different.

If lineups are unavailable, choose **Rehearse offline**. Studio looks for a saved lineup for the followed club or fixture and labels the source. If none is available, it uses example teams. Rehearsals start in local preview. Choose **Test on output** before selecting a lineup to send it to the display. **Stop football alerts** cancels the test.

Set **Motion** for each event. **Always scroll** moves the whole banner once, left or right. **Scroll if too wide** centers it when it fits the display. **Still** keeps the banner in place and clips anything beyond the right edge.

Use **Custom font and size for this event** to give a goal its own lettering. You can also set a scroll speed or a still duration for that event. Clear an override to follow the shared settings again. Replay speed scales the chosen pace. Live alerts still fit within ten seconds.

Use `{assist}` for the player who set up a goal, `{second}` for the outgoing player in a substitution or `{fouled}` for the player who drew a foul. Studio adds the second player at the end if the template leaves them out.

In live events or archive replay, choose **Banner** and enable **Scroll images on the panel** to try native scrolling with badges, portraits and icons. This experimental option is off by default. It requires a single upright 64 × 16 ACT1025, firmware 14.2.7.4 and **Auto** transfer. Use leftward motion at 12–50 px/s. Text runs are padded to whole 8-pixel cells and each image occupies 16 pixels.

Studio renders the banner when the display or layout is incompatible, the cue timing changes, or playback starts partway through a message. The sample shows whether the design qualifies. Actual speed and image quality depend on the display.

Choose **Use example** in an empty banner to start with a design for that event. Try `{home_badge}{gap:5}{score}{gap:5}{away_badge}` for a score between two badges, or `{portrait} {number} {player}` for a scorer.

Select text to replace it, or put the cursor where you want to insert a field. Use `{player:.12}` to limit a name to 12 characters and `{home_score:02d}` for a two-digit score. Double the braces to print a field literally, as in `{{player}}`. A football gap takes 0 to 80 pixels. Both `{gap}` and `{leeg}` insert 20. Native panel graphics may add up to seven pixels to align an image with the next tile.

While a field is incomplete or invalid, Studio holds the edit as a temporary draft. Preview and output keep using the last valid template. Correct the field or choose **Undo draft** before closing Studio. Football banners display up to 280 text characters and 64 parts, including graphics and gaps.

Use **Insert match details** to add fields. The `{icon}` field follows the event. Choose **Insert another event’s icon** to use a specific design such as `{icon:free_kick}` anywhere. Pause or scrub the sample to check spacing locally. Live messages fit within ten seconds, so keep them short.

**Extra text** adds up to 20 characters to the end of an automatic banner. In a custom banner, place `{extra}` where you want it to appear. Both live events and archive replays use this text.

With **Cards then banner**, Studio skips a player’s card when the banner shows their photo. A shirt placeholder keeps the card. Clear **Skip player cards when their photo appears in the banner** to show both.

For a linked goal celebration, set the duration and choose **Fit**, **Cover** or **Stretch**. An animated intro plays once and holds its last frame for any remaining time. Scored penalties use the goal design unless you give them their own.

For goal celebrations and Stream Alerts, choose **Image, GIF or video…** to import a video clip. Studio uses a local FFmpeg installation to convert the clip to a GIF. **Skip a short black lead-in** looks for a visible frame in the first 0.8 seconds without changing the source file. It starts on for new goal celebrations and off for Stream Alerts. Existing saved intros keep their original start time.

During playback, **Hold live scoreboard** follows the current match until you switch away. **Show highlights after the final score** adds a recap when the standard full-time alert has a fresh, matching report. A missing report leaves the usual final alert in place.

Choose a playlist and duration, then click **Add scoreboard**. The live scoreboard follows the feed. In **Match archive**, select **Score** to add a fixed result instead. Both remember the last duration you chose, from one second to one hour.

Choose **Add next match** to announce the earliest upcoming fixture you follow. Each time the cue starts, Studio checks the latest fixture list and allows enough time for one pass. A playlist time limit or a nested playlist's duration can cut the pass short. The banner shows **TBD** when the feed has no upcoming match.

Open **Next match and kickoff countdown** in Football to preview the announcement and change the club badges, text, colors, font or scroll speed. Use `{home_name}` and `{away_name}` for full names or `{home}` and `{away}` for short names. The date and time use your computer's time zone. To style a single layer independently, enable **Use a custom announcement for this layer** in the Inspector.

Turn on automatic match playback in **Schedule** to show the countdown, available lineups and scoreboard before kickoff. A playlist that includes **Next match** skips the extra automatic announcement at the loop boundary. The countdown and live scoreboard still take over at their scheduled times.

Use **Scroll formations and starting lineups** for a moving team sheet. Turn it off for individual cards. In the archive, short highlights keep the scorer visible for the full incident. Choose a full replay to include assists.

In **Match archive**, enable **Save followed matches at full time** to keep a record of matches you follow. Turn on **Also save during play** for an interim report that updates about once a minute and when the score or period changes. These updates use the existing live feed. At full time Studio checks that the report matches the final score. If the final report stays unavailable, refresh the match later.

In a full archive replay, **Replay events** filters the sequence without changing live alerts or the saved match. Studio remembers separate filters for full replays and highlights across matches and restarts. **Use live alert visuals and playlists** adds your match alerts to a full replay. Each alert uses the score and clock at that point in the match. Hiding a goal removes its alert and card while keeping the score correct for later events.

To find past matches, choose up to 93 days ending today or earlier and select **Get results**. Dates follow your local kickoff time. **All competitions** searches every listed competition while keeping the club filter. Fetching a single match by ID still uses the selected competition.

If ESPN has a final score but no matching report, Studio saves the score and shows how many reports were missing. Run the search again later to fill them in. Studio skips complete reports with an unchanged score.

Expand **Match details and sources** to see the stadium, city, referee, attendance and available statistics. **View saved JSON** lets you search the stored data offline. For a missing lineup or formation, choose **Lineups** and **Check ESPN for lineups**.

In the archive, choose **Lineups** to show either team or both. Play formations, starters or both. The full report always includes both teams when the data is available. For scrolling banners, **Slow**, **Normal** and **Fast** set the base speed to 23, 38 and 48 pixels per second. Adjust the percentage to change the pace of the whole replay. Studio remembers these playback settings separately from live alerts.

Report banners show formations, starting lineups, stoppage time and team statistics when available. They highlight fouls, yellow and red cards, corners and shots on target. Choose **Include all stats in report banners** for the complete list. **Match report spacing** sets the gap between entries. Stat cards always include every available figure.

Automatic full-time reports follow the live presentation settings. Studio speeds up long reports to fit ten seconds per step and five minutes overall. If a report exceeds 128 steps, the final alert still plays and Studio counts the report as missed. You can play the full version from the archive.

The default goal animation can use a spare managed slot. All other alerts use temporary playback. Studio resumes the interrupted cue using its estimated position. **Test goal** plays the intro and score on the current output.

In the manual editor, enter a match, edit events and preview the scoreboard, replay or last goal locally. **Create match playlist** adds a separate playlist to the project. Save the project to keep it.

## Stream Alerts and donations

**Expire after** defaults to 30 seconds. Set it to zero to disable expiry or choose up to 3,600 seconds. Time spent waiting during a match counts toward this limit. Studio retries when playback is busy. A full waiting list can still drop incoming alerts.

Use **Insert field**, **Insert icon** and **Insert gap** to build a message. For example, `{icon:goal}{gap:2}{name} {amount:.2f} {currency}` puts two spaces between the goal icon and the donor. Icons use the designs in Football. Only the template can insert icons or spacing commands. Viewer messages stay literal.

Stream alert gaps use spaces, from 0 to 80 with a default of 20. Try `{name:>10}` to right-align a name in ten characters or `{amount:,.2f}` to show a tip with thousands separators and two decimal places. For bits and gift counts, `{amount:04d}` pads a whole number with zeros. Use a monospaced font for aligned columns.

Clear **Repeat** to scroll once. **Fit duration to one scroll** returns to playback when the message clears. This is on for new rules. Still text keeps the duration you set. Studio speeds up long messages to stay within ten seconds. If the lettering is still too wide, Studio tries a smaller size for that alert. Check the preview before going live.

**Panel text** uses the panel’s own timing for plain messages that fit. For icons, explicit gaps and long single passes, Studio renders a compact scrolling font. The preview loops the entire alert. Actual scroll timing depends on the panel.

StreamElements community gifts default to EUR when the event omits the currency. A monetary donation without a currency stays unlabeled and does not count toward a currency leaderboard.

Connect TipeeeStream or StreamElements in **Stream Alerts**. For StreamElements, select your channel from the dashboard avatar menu. Copy the Account ID and one matching token from **Your channels**.

For Streamlabs, use the Socket API Token from the Streamlabs dashboard. For YouTube Live Chat, enable YouTube Data API v3 and enter an API key and a public live video URL or ID. Polling uses API quota. Studio skips the first page of chat history. Super Chats and Super Stickers count as donations. Choose **Remember me** to store connection details in the operating system credential store. A temporary Google bearer token works for one session.

In a text layer, search **Insert variable** for “donation”. Try `{donation.name} gave {donation.amount} {donation.currency}`. Use `{donation.top_name}` and `{donation.top_amount}` for the highest total by name and service, or `{donation.largest_name}` and `{donation.largest_amount}` for a single gift. Select the currency in the session controls. Studio counts incoming events even with panel alerts off. Totals start fresh on launch or when you reset the session from **Actions**.

## Backups and sharing

Open **Profiles → Automatic backups** to recover an earlier save. Choose a profile and date, review the scenes and playlists, then give the restored copy a new name. The copy stays inactive with scheduling off. Your current profile and playback stay in place.

Automatic backups are on by default. When a managed profile changes, Studio keeps its previous saved version at most once every five minutes, up to ten versions per profile on this computer. Linked files stay linked. For a copy that includes the files or saved accounts, use a personal backup.

Choose **Profiles → Export package…** and save a `.faypack` file.

- **Share creations** exports one scene, a playlist including its nested playlists, a calendar event or all scenes and playlists. Only a calendar event includes its timing, and it arrives disabled. Studio packs the referenced media and removes display connections, other schedule rules, linked text files and the separate sprite library. File-based text uses its literal fallback. Check titles, text, variables and the original media, including metadata, before sharing. System fonts must be installed separately.
- **Personal backup** includes the current profile, its display configuration, schedule, drawing library, media and linked text files. Finish or save any open drawing first. Workspace preferences, match archives and other profiles stay separate.
- **Encrypt this backup with a password** protects the entire file. Enter a unique passphrase of at least 12 characters twice and store it separately. Only an encrypted personal backup can include remembered accounts. That option covers Studio’s saved streaming and counter accounts on this computer, across profiles. Treat the file as private. Studio cannot recover a lost password.

Use **Profiles → Import template or backup…** with a file you trust. Review the scenes, playlists, display size and source types before confirming. Cancel to discard the preview. Give the imported profile a new name, then open it from **Profiles** when ready. Its schedule starts disabled. Review display connections before playing or restarting with autoplay enabled. **Add to current profile** copies content into the managed profile, renames conflicts and keeps the existing display and schedule. Imported media is a separate local copy.

Restoring missing saved accounts is optional. Existing sign-ins are kept. Restart Studio to use restored accounts. Expired tokens may require signing in again.

Packages support up to 512 media and text files totaling 128 MiB, with up to 64 MiB per media file and 64 KiB per UTF-8 text file. The project limit is 8 MiB.

## Project files

Studio uses versioned JSON. A project folder can contain `project.pixelproject` and its media. Both apps accept a project file or folder as their first argument. A folder falls back to `project.json`. Direct `.json` files and earlier `.fay` files also work. Save the bundled sample as a new project. Keep linked media with the project when moving it. Saved projects can include Bluetooth identifiers.

**Import Python project…** opens a copy of an earlier Studio `project.json`. Review the import summary and save to a new file. Imported schedules start disabled. Unused scenes and assets appear in an extra library playlist. Media stays linked to its original files. Some fonts, sources, alerts and provider settings require manual setup. Account secrets are excluded.

If the file contains football alert choices, open **Review football alerts** to check them. **Apply event choices** updates the listed events across all profiles, including any active match. **Close** leaves them unchanged. Studio keeps its own banner designs, teams and connection settings.

```sh
cargo run --locked --release -p fay-player -- --import-python path/to/project.json imported.pixelproject
```

## Displays

Use one controlling app per physical display. **Displays** lets you configure up to four tiles. Leave an address empty for a virtual tile. Select a named Bluetooth device or enter its identifier, check dimensions, rotation and brightness, then choose **Play on displays**. For one 64×16 panel, select **Remember this display** and **Play on startup** to play the active profile when Studio opens normally or at Windows sign-in. Saved virtual profiles stay virtual. Pass `--preview` or an explicit project to skip automatic connection.

Studio can play a single BK-Light without writing saved slots. Keep **Stream individual frames** off for automatic playback. Turning it on forces streaming. Stop requests a black frame. An interrupted or failed transfer may require reconnecting.

Expand a connected display to see its firmware, Bluetooth packet size and write settings. Leave **Bluetooth writes** on **Automatic** for normal use. If transfers stall, stop playback and try **Confirmed writes**, then **Compatibility (20 B)**. Studio still waits for the panel to acknowledge each upload in all three modes.

### Match the preview to a display

In **Displays → Match preview to display**, compare the color bands, dark shades and individual dots. Adjust the preview and choose **Apply** to enable the LED effect with those settings. This leaves hardware brightness unchanged.

During connected playback, **Show pattern for 10 seconds** temporarily interrupts the current output, then playback resumes. This can be visible on stream. Wait for any alerts and scheduled playback to finish first. The pattern uses no saved slot.

### How panel memory works

Start with **Play on displays**. The first time you connect, saved slots stay untouched. Studio can upload a short clip to temporary memory, send a supported native program or stream changing pixels over Bluetooth. Temporary transfers can cause a pause between cues.

For a repeating playlist on one panel, open **Displays → Panel memory → Manage slots…**. Choose how many slots Studio may **overwrite** on this panel, then enable automatic use. A limit of 8 protects slots 9 and 10. The permission also applies at startup. Stop playback before changing an active allocation.

| What you see | How Studio plays it |
| --- | --- |
| A slot number | The panel plays a saved clip. Studio can pre-render a still, GIF or layered animation that fits the panel, lasts 10 ms to 10 seconds in 10 ms steps and needs no live data. |
| Temporary | Studio supplies this cue when it comes up. It may send a temporary clip, run a native program or stream frames. Keep Studio running. |
| Live frames | Studio keeps sending pixels for changing data such as a software clock, a layered audio meter or a clip that cannot be uploaded. Multiple panels always stream. |

Studio reserves space for eligible event clips first, then fits playlist clips into the remaining slots. A slot identifies the encoded clip, so repeating one clip can reuse its slot. Extra cues can still play from Studio. Without automatic slots, or with Repeat off, a live source that needs Studio can make the whole playlist stream. A supported standalone panel clock can use the panel's own clock instead.

For example, **1, 2, 3, 4, 5, 6, Temporary** with **Goal slot 10** means six stored clips and one cue supplied by Studio. **0 uploaded, 7 reused** counts the six distinct clips and the goal animation. The temporary cue takes no saved slot.

Studio reuses matching clips across projects, including repeats and reordered scenes. Changes to pixels or timing can require new uploads. Studio checks the clips before writing and records each acknowledged upload locally. A failed transfer can leave a partial update. If another app changes the panel, stop playback and choose **Manage slots… → Forget cached clips** before playing again. This clears the local record without erasing the panel.

When the entire loop runs from panel memory, the panel controls scene changes and the timeline is an estimate. Seeking into a cue temporarily uploads its remainder before returning to the stored sequence.

The second command above validates and encodes the show offline. Set `FAY_PANEL` to the chosen Bluetooth identifier and append `--once` or `--loop` for temporary uploads. Set `FAY_COMPATIBLE` to use smaller acknowledged writes. The standalone player waits for each upload acknowledgement before timing the cue. Transfer time adds to the cycle. The last animation can keep looping on the display after the player exits.

Native playback targets one 64×16 or 32×32 BK-Light panel with short clips up to ten seconds. Animated uploads must fit the 48 KiB limit and one 256-color palette. The 64×16 model has been tested on hardware. The 32×32 model still needs a device test.

## Workspace

- `apps/studio` owns the egui docking layout, editor, Fluent catalogs and device selection. `apps/player` runs without a window.
- `crates/core` defines scene composition and source registration. `crates/timeline` handles playlist expansion, scheduling and transport. `crates/show` loads projects and renders playback snapshots. `crates/outputs` maps the wall to independent output workers.
- `plugins/sources` provides image, animation, text, clock and effect sources. `plugins/football` provides the match feed, event detection, scoreboard and replay. `plugins/bk-light` owns the Bluetooth transport, packet format and native encoding.
- `projects/north-pole` contains the 64×16 example and its media.

Plugins are bundled Rust crates. Register a source descriptor, defaults and a preparation function in the host, then supply Fluent messages for its controls. An output implements `pixel_outputs::Output` and consumes rotated, brightness-adjusted RGB frames. For timed device playback, implement `ClipOutput` and acknowledge completed transfers. Keep device discovery and encoding inside the driver.

The hardware sketch is temporary. Pixel art layers stay in your project.

```sh
cargo test --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
```
