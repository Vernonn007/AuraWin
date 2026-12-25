<div align="center">

<img src="docs/logo.png" width="96" alt="">

# AuraWin

**A light round your screen that moves with your music.**

Play something in Spotify, Apple Music, a browser or almost any other player. AuraWin takes the colours from the album cover and runs them round the edge of your screen, in time with the sound.

[**Download AuraWinSetup.exe**](../../releases/latest)

Windows 10 and 11, 64-bit

<img src="docs/hero.gif" width="720" alt="Light flowing round the edge of a desktop, changing colour with each song">

</div>

## What it does

- **Colours from the cover** of whatever is playing, or a rainbow, or one colour of your own.
- **Follows the sound.** Bass, beats and voices each move the light in their own way.
- **Stays out of the way.** You click straight through it, and it slips back into the edge when the music stops.
- **Every display has its own look.**
- **Goes round a notch or pill** at the top of the screen, such as Fenn's.
- Written in Rust on Direct3D 11. One small file, nothing else to install.

## A few of the looks

<table>
<tr><td align="center"><img src="docs/ring.gif" width="280" alt="Full ring"><br><sub>Full ring</sub></td><td align="center"><img src="docs/stretch.gif" width="280" alt="One stretch"><br><sub>One stretch</sub></td><td align="center"><img src="docs/sparkles.gif" width="280" alt="Sparkles"><br><sub>Sparkles</sub></td></tr>
<tr><td align="center"><img src="docs/pill.gif" width="280" alt="Round a pill at the top"><br><sub>Round a pill</sub></td><td align="center"><img src="docs/rainbow.gif" width="280" alt="Rainbow"><br><sub>Rainbow</sub></td><td align="center"><img src="docs/corners.gif" width="280" alt="Rounded corners"><br><sub>Rounded corners</sub></td></tr>
</table>

### One song, two displays

<img src="docs/two-displays.gif" width="860" alt="Two displays playing the same song, a full ring on the left and a blue stretch with sparkles on the right">

<sub>These pictures are drawn by AuraWin's own renderer over an illustrated desktop, moving to a test beat.</sub>

## Install

1. Download **AuraWinSetup.exe** from the [latest release](../../releases/latest).
2. Run it and click **Install AuraWin**. It installs for your user only and needs no administrator.
3. Play some music.

<img src="docs/installer.png" width="560" alt="The AuraWin installer">

Windows may show "Windows protected your PC", because the file isn't signed with a paid certificate. If you trust it, click **More info**, then **Run anyway**.

**Updating:** run the newer AuraWinSetup.exe. If you have AuraWin 2, it can uninstall that first or install over it. Your settings are kept either way.

**Removing:** go to Windows **Settings > Apps > AuraWin > Uninstall**. Your settings stay unless you tick the box to delete them.

## Using it

AuraWin lives next to the clock. Click its icon for the settings, or right-click to turn the light off or quit.

<img src="docs/settings.gif" width="720" alt="AuraWin's settings: changing the light and watching it change in the small picture of the screen">

- The small screens at the top show your real light and change as you do. Click one to edit that display.
- Double-click a slider to put it back.
- **Copy to all** gives every display the same look.

<table>
<tr><td align="center"><img src="docs/settings-light.png" width="280" alt="Light settings"><br><sub>Light</sub></td><td align="center"><img src="docs/settings-colour.png" width="280" alt="Colour settings"><br><sub>Colour</sub></td><td align="center"><img src="docs/settings-notch.png" width="280" alt="Shape and notch settings"><br><sub>Shape & notch</sub></td></tr>
</table>

## If something isn't right

- **No light:** check that the song shows in Windows' own media pop-up, or choose **General > Whenever there is sound**.
- **It goes round the wrong thing at the top:** use **Shape & notch > Fixed shape** and set the size yourself.
- **It isn't in your recordings:** turn on **General > Show in recordings and screen sharing**.
- **Slow:** lower the frame rate, or choose **Saver**, in **General**.
- **Anything else:** open an issue and attach `%AppData%\AuraWin\aurawin-rs.log`.

AuraWin listens to what your PC plays, never to the microphone, and sends nothing anywhere.

## Building it yourself

Install [Rust](https://rustup.rs), then run `build.bat`. It makes `dist\AuraWinSetup.exe`, and `target\release\aurawin.exe`, which runs without installing.

| | |
| --- | --- |
| `src/render.rs`, `src/overlay.rs` | the light on each display |
| `src/visual.rs` | how it follows the music |
| `src/audio.rs`, `src/media.rs` | the sound and the album cover |
| `src/notch.rs` | finding a pill at the top |
| `src/gpu.rs`, `renderer/`, `assets/aurawin_d3d11_v50.dll` | the Direct3D renderer, its source and the built file |
| `src/settings_ui.rs`, `src/theme.rs`, `src/light.rs` | settings and its live picture |
| `setup/` | the installer and its music |

Settings are in `%AppData%\AuraWin\settings.json`, the same file AuraWin 2 used.

## Credits

- Inspired by [Lumn](https://www.trylumn.xyz/) for macOS
- Fonts: [Poppins](https://github.com/itfoundry/Poppins) and [Inter](https://github.com/rsms/inter), under the SIL Open Font License
