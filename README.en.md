# LaunchPanel

English | [日本語](README.md)

LaunchPanel is a Windows launcher for quickly opening frequently used applications, files, folders, and websites.

It is built with Rust + Win32 + Direct2D / DirectWrite and ships as a single executable under 1 MB that needs no runtime or installation.

![LaunchPanel main window with a blurred wallpaper background in two columns](Screenshot1.png)

![Settings window that works entirely with the mouse](Screenshot2.png)

The screenshots show the Japanese UI.

## Features

### Light and fast

- Single executable under 1 MB. No .NET or other runtime, no installer, fast startup
- Runs in the system tray and prevents multiple instances
- Settings are saved automatically

### Showing the window

- Global hotkey (default: `Ctrl + Alt + Shift + M`)
- Double-click empty desktop space to show the window there (experimental)
- Hides automatically when it loses focus; pin it to keep it shown

### Registering and organizing

- Register files and folders by drag and drop, with icons taken from the targets
- Edit window for renaming items and changing the path by dropping a file, folder, or browser link
- Reorder buttons by dragging (other buttons move smoothly out of the way)
- Group buttons visually by giving each one the standard color or one of colors 1–5 (from the right-click menu or the edit window)

### Window and appearance

- Borderless window with multiple columns, resizing from every edge and corner, and snapping to whole columns
- Background: image, blurred wallpaper, or acrylic (windows behind show through), with adjustable blur strength and darkness
- Window shadow with adjustable strength
- Customizable button color, transparency, text color, and bold text
- **Skins** (v2.3.0 and later): switch the colors, font, and drawing style of every window at once (see below)
- Settings window that works entirely with the mouse (sliders, switches, a color picker, drag and drop)

## Skins

Choose a skin under "Skin" at the top of the settings window to change the look of the main, settings, and edit windows at once. The change appears immediately, and Cancel restores the previous skin.

| Skin | Look |
| --- | --- |
| Standard | Rounded buttons and a calm dark color scheme. Button colors, transparency, and text color follow your settings |
| Fallout-style (green terminal) | An old terminal screen: green monospace text on a dark green background, square frames, inverted highlight on hover, green monochrome icons, and scanlines |

The Fallout-style skin uses its own colors instead of the button background color (standard), transparency, and text color settings. Group colors are shown as a bar on the left edge of each button, and bold text still applies. The background (image, blurred wallpaper, or acrylic) is covered with a dark green layer, so it shows through only faintly.

## Requirements

- Windows 10 / 11
- The acrylic background needs Windows 11 with Windows "Transparency effects" turned on (otherwise the blurred wallpaper is used instead).

## Download

Get `LaunchPanel-v2.3.0.zip` from [Releases](https://github.com/tamarx78-sys/LaunchPanel/releases), put `LaunchPanel.exe` in a writable folder, and run it.

To update, quit LaunchPanel with Exit in the tray menu, then replace `LaunchPanel.exe` with the new one. Your settings (`LaunchPanel.json`) are kept.

## Usage

1. Drag and drop files or folders onto the window to register them.
2. Click a registered button to open its target. Drag a button to reorder it.
3. Right-click a button to edit, delete, change its color, or move it up or down.
4. Use the gear button to change the skin, window, background, buttons, hotkey, and more.
5. Drag the empty part of the top bar to move the window. Drag an edge or corner to resize it.
6. Closing the window hides it. Show it again from the system tray or with the hotkey. To quit completely, choose Exit from the tray menu.

Settings are saved as `LaunchPanel.json` in the same folder as the executable, so the same settings are used however LaunchPanel is started.

## Notes

- Background images must be smaller than 2000 pixels in both width and height.
- Hotkey changes take effect the next time LaunchPanel starts.
- Put the executable in a writable folder (settings cannot be saved in folders such as `C:\Program Files`).
- Desktop double-click detection uses a low-level mouse hook only while the feature is enabled (input is always passed on, never consumed). Desktop icon positions are read with UI Automation.
- Because the executable is new and unsigned, some antivirus products may report a false positive based on machine-learning detection.
- LaunchPanel records when and why the window is shown or hidden (and whether it could come to the front) in `LaunchPanel.log` next to the executable, to help track down cases where it fails to appear or hide.
- LaunchPanel currently supports Windows only.

## Build

Install [Rust](https://www.rust-lang.org/tools/install) (stable) and the Visual Studio C++ build tools, then run the following in the repository root.

```powershell
cargo build --release
```

The executable is written to `target/release/LaunchPanel.exe`.

## Development

```powershell
cargo fmt --check
cargo test
cargo clippy --all-targets --all-features -- -D warnings
```

Checks that use the real desktop and wallpaper are run manually.

```powershell
cargo test --release -- --ignored --nocapture
```

- On every push, CI checks formatting, Clippy, and tests, and uploads the release build of `LaunchPanel.exe` as an artifact.
- Skins are defined in `src/skin.rs`. Write one color definition and add a line to the `SKINS` list, and the skin appears in the settings window.
- To release, bump the version in `Cargo.toml` and add release notes as `docs/releases/vX.Y.Z.md` on master, then push a `vX.Y.Z` tag or run the "Release" workflow manually on master in Actions. A release with the zip and the notes is created automatically.

The product specification is in [docs/SPECIFICATION.md](docs/SPECIFICATION.md) (Japanese).

## License

[MIT License](LICENSE)
