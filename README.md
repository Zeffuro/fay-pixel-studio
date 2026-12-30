# Fay Pixel Studio

Build scenes, draw pixel animations and play timed playlists on a Bluetooth LED matrix or in OBS. Fay Pixel Studio is a Rust desktop editor with a standalone player. It supports Action BK-Light panels and works in preview mode without a display.

[What's new in v0.5.0](docs/releases/v0.5.0.md) · [Getting started](docs/getting-started.md) · [Community packs](https://github.com/Zeffuro/fay-pixel-community) · [OBS setup](docs/getting-started.md#show-playback-in-obs)

![Studio editing a 64 × 16 sunset while Winter Village plays in the output monitor](docs/screenshots/canvas.png)

## Try it

Download the [portable release](https://github.com/Zeffuro/fay-pixel-studio/releases) for your system and extract the whole folder somewhere writable. See [Updating Studio](docs/getting-started.md#updating-studio) for in-app updates and prereleases.

To build from source, install [Rust and the native build tools](docs/getting-started.md#run) and run the editor from the repository root.

```sh
cargo run --locked --release
```

On first launch, choose **Explore without a display** and **Start with the North Pole example**. Add a few standalone scenes, pick the plugin tabs you want and finish setup. Click **Preview playlist** to watch [North Pole](projects/north-pole/north-pole.json) while you edit another scene. Right-click the corner preview to move it to the top bar.

![Setup with Audio EQ, Clock and the North Pole example selected](docs/screenshots/setup.png)

On a real panel, start with the defaults. Studio uses temporary memory until you give it permission to replace saved clips. For faster transitions on a repeating playlist, see [How panel memory works](docs/getting-started.md#how-panel-memory-works).

Use **Profiles → Export package** to [share a scene or playlist or make a private backup](docs/getting-started.md#backups-and-sharing). Including remembered accounts requires password encryption.

[Getting started](docs/getting-started.md) covers panel setup, schedules, widgets, audio EQ and stream alerts. The [Stream Deck plugin](integrations/stream-deck/README.md) adds scene keys, playback controls and toggles. See [Building release packages](docs/releasing.md) for CI and portable builds.

## Inside Studio

[Build a show](docs/getting-started.md#schedule) with reusable scene templates, linked or independent playlists and a calendar of events. You can [prepare a community pack](docs/getting-started.md#share-with-the-community) with a preview and submit it for review.

[Rehearse New Year's Eve](docs/getting-started.md#new-years-eve) in **Actions > Community Library**. The built-in show includes an editable countdown, a midnight greeting and fireworks.

Turn on **Studio Mode** to edit the next scene while the current one plays. Click **Send to output** when you're ready. Organize scenes in folders, reuse them as linked layers and animate them with keyframes.

Open **Actions → OBS Studio** to drag a Browser Source into OBS or link an OBS scene to a playlist. For a camera overlay, choose **LED preview** with a transparent background.

Draw on transparent layers, compare frames and adjust the timing of each one in **Plugins → Pixel editor**.

![Pixel editor with a six-frame sunset animation and frame thumbnails](docs/screenshots/pixels.png)

Follow live matches, replay saved highlights or use **Football → Manual match** to run your own scoreboard.

![Manual match controls with a 1–1 scoreboard and a late equalizer](docs/screenshots/football.png)

## Acknowledgements

**Faynominaal** created the original, unreleased Python version of Fay Pixel Studio. He gave his blessing for this independent Rust rewrite and its release.

The BK-Light driver builds on the work of [Puparia (Pupariaa)](https://github.com/Pupariaa/Bk-Light-AppBypass) on the Bluetooth protocol and Python transport ([MIT notice](plugins/bk-light/LICENSE-BK-LIGHT.txt)). Thanks to [ben4096](https://github.com/ben4096/actionled#the-protocol) for documenting ACT1025 playback and [sphings79](https://github.com/sphings79/ha-ble-led-pixel-display/blob/main/docs/protocol.md) for the slot commands and block transfers.

The [pypixelcolor](https://github.com/lucagoc/pypixelcolor) contributors documented differences between panel firmware versions and how they handle animation transfers.

Studio uses [egui](https://github.com/emilk/egui) and its bundled fonts, along with [Tiny5](plugins/sources/fonts/OFL-Tiny5.txt) for small displays.

## License

Fay Pixel Studio is released under the [MIT License](LICENSE). See [Third-party notices](THIRD_PARTY.md) for the driver, fonts, dependencies and artwork.
