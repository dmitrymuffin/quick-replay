<p align="center">
  <img src="docs/img/banner.png" width="840" alt="Quick Replay for OBS. Replays and clips for any game. Like Steam recording, but without Steam.">
</p>

<p align="center">
  <a href="https://github.com/dmitrymuffin/quick-replay/releases/latest"><img src="docs/img/download.png" alt="Download for Windows" height="52"></a>
</p>

<p align="center">
  <b>English</b> · <a href="README.ru.md">Русский</a>
</p>

<p align="center">
  <img src="docs/img/row1.png" width="840" alt="Scroll back: open the window and see what happened a minute or an hour ago. Records by itself: the game starts, recording starts. Ctrl+Shift+S: a 30-second clip with one key.">
  <img src="docs/img/row2.png" width="840" alt="Any game: not tied to Steam. OBS installs itself. Cut what you need: hold Shift and drag on the timeline.">
  <img src="docs/img/row3.png" width="840" alt="Stays on your disk: recordings are not sent anywhere. Also: marks, several monitors, microphone, screen recording, frame to clipboard.">
</p>

<p align="center">
  <a href="https://github.com/dmitrymuffin/quick-replay/releases"><img src="https://img.shields.io/github/v/release/dmitrymuffin/quick-replay?style=flat-square&label=release&color=c8323a" alt="release"></a>
  <a href="https://github.com/dmitrymuffin/quick-replay/releases"><img src="https://img.shields.io/github/downloads/dmitrymuffin/quick-replay/total?style=flat-square&color=c8323a" alt="downloads"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-c8323a?style=flat-square" alt="MIT"></a>
</p>

## Install

Needs Windows 10 or 11. The app installs [OBS Studio](https://obsproject.com/) and ffmpeg itself if they are missing.

The installer is not signed yet: "More info" → "Run anyway".

## How to use

1. Settings → Games → pick the game from the list of running programs.
2. Play. Recording starts by itself.
3. Open the app from the tray and scroll back.
4. Shift + drag on the timeline → "Save clip".

If something does not work: Settings → Check. It shows what exactly is broken and has a "Report" button.

## Build

```powershell
npm install
```

```powershell
npm run tauri build -- --no-bundle
```

## Code signing policy

Free code signing provided by [SignPath.io](https://signpath.io), certificate by [SignPath Foundation](https://signpath.org).

- Committers and reviewers: [dmitrymuffin](https://github.com/dmitrymuffin)
- Approvers: [dmitrymuffin](https://github.com/dmitrymuffin)

Releases are built from this repository by [GitHub Actions](.github/workflows/release.yml).

## Privacy

This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it. It checks GitHub for updates and downloads OBS Studio and ffmpeg when asked.
