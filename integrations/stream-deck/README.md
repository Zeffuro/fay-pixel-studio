# Fay Pixel Studio for Stream Deck

The action list and both property inspectors follow Stream Deck’s language in English, German, French, Spanish, Japanese, Korean, Simplified Chinese and Traditional Chinese. Other host languages use English. Scene and playlist names come from Studio.

On Windows or macOS, install Stream Deck 7.1 or later. In Studio, open **Settings > Stream Deck** and choose **Install plugin…** if available. Confirm in Stream Deck before closing Studio. If your build omits the plugin, open the separate `.streamDeckPlugin` file instead.

Enable **Settings > Stream Deck > Enable local Stream Deck controls** in Studio. Drag an action from **Fay Pixel Studio** onto a key.

**Show Scene**, **Play Playlist**, **Play One Cue** and **Test Stream Alert** have a searchable target list. Use **Refresh** after editing a project. Cues follow playlist positions. Renamed scenes need to be selected again. A check mark means Studio accepted the request. The panel may still be catching up.

**Previous Scene** and **Next Scene** follow the order in Scenes and wrap at either end. **Return to Playlist** resumes timed playback. Show Scene keys display a thumbnail by default. Switch off **Scene preview** on any key to keep the icon.

Football and alert keys show Studio’s current setting. Formations and lineups use the selected match once ESPN publishes its squads. Connect public chat once in **Stream Alerts** to save the channel for the chat key.

Set up weather and social counters in **Widgets**. Refresh Weather updates the reading without switching scenes. Lamp controls only change the lamp color and intensity.

**Start Rotation** plays the rows under **Schedule > Rotation**. **Stop Schedule** stops the rotation and disables timed inserts, automatic match coverage and startup rotation. **Stop Playback** leaves future schedules enabled.

Studio can run in the tray. Both apps must run under the same user on the same computer. Studio creates a temporary local session for the plugin. Turning off Stream Deck controls stops both plugin and Website requests.

Without the plugin, copy a URL from Studio into **System > Website** and enable background GET. Keep these URLs private, including when sharing profiles.

## Build

From this directory with Node.js 24 and npm installed, run

```sh
npm ci --ignore-scripts
npm run package
```

The installer lands in `dist/`. The GitHub workflow builds the same file on relevant changes or manual runs. Download and extract the artifact before installing.

To bundle the plugin in Studio, set `FAY_STREAM_DECK_PLUGIN` to the absolute path of the trusted `dist/com.zeffuro.fay-pixel-studio.streamDeckPlugin` file before running `cargo build --release -p fay-pixel-studio`. Leave it unset for a standalone Studio build. Bundling adds the installer to the executable. Installation starts only when you choose **Install plugin…**.

For releases, bump the four-part version in `manifest.json` and the npm package version together. Keep the published UUIDs stable. Test a new installation and an upgrade before uploading the installer in [Elgato Maker Console](https://docs.elgato.com/streamdeck/sdk/introduction/distribution/).
