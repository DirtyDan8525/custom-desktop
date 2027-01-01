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
| `tests/smoke.ps1` | Starts the real app, crashes it on purpose and checks that it recovers |

## Build

Needs Windows and [Rust](https://rustup.rs).

```
cargo test --workspace
cargo build --workspace --release
./tests/smoke.ps1
```

Settings and logs are in `%LOCALAPPDATA%\CustomDesktop-data`.

## License

GPL-3.0
