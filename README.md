# Custom Desktop

A light, native Windows desktop: a dock, a notch and desktop widgets, all your own style. Early work in progress.

Nothing that stays running uses a browser engine.

## Parts

| Folder | What it is |
|---|---|
| `crates/desktop` | The app itself |
| `crates/guard` | Starts the app, and brings the Windows taskbar back if the app crashes |
| `crates/win` | Shared Windows code |
| `crates/core` | Settings, logs and rules. Works and is tested on any system |
| `widgets` | The widgets. Each one is a folder with text files: see [making a widget](docs/widgets.md) |
| `tests/layer.ps1` | Checks that [widgets stay on the desktop](docs/desktop-layer.md). Only for test machines: it restarts Explorer |
| `tests/smoke.ps1` | Starts the real app, crashes it on purpose and checks that it recovers |

## Build

Needs Windows and [Rust](https://rustup.rs).

```
cargo test --workspace
cargo build --workspace --release
./tests/smoke.ps1
```

Settings and logs are in `%LOCALAPPDATA%\CustomDesktop-data`.

The notch, the Start menu and the glass can be changed in `settings.toml`, and changes show right away:

```toml
[look]
glass = "auto"        # or "blur", or "simple" for plain see-through glass
font = "auto"         # the font of Windows, or the name of any installed font

[start]
button = true         # opens our Start menu, at the left end of the dock
windows_key = false   # the Windows key opens it too
show_pinned = true

[notch]
enabled = true
scale = 100           # how big everything in the notch is, in percent
width = 200
height = 32
corner_radius = 14
popup_seconds = 5
player_on_hover = true
resting = ["weather", "clock", "music", "battery"]
expanded = ["date", "clock", "wifi", "bluetooth", "now-playing", "volume"]
```

## License

GPL-3.0
