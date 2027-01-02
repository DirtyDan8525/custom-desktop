# The desktop layer

How widgets sit above Wallpaper Engine's picture and the desktop icons, and below every normal window. The code is `crates/win/src/desktop_layer.rs`.

## The choice

Each widget is an ordinary top-level window, kept directly in front of the window that holds the desktop icons. Windows tells us when that window moves, comes back or is replaced, and the widgets are then put back. Nothing polls. Any other attempt to change a widget's place in the order is refused.

`tests/layer.ps1` ran three ways against a stand-in for Wallpaper Engine, on GitHub's machines on 2 January 2027 (UTC):

| | Windows Server 2025, build 26100.34034 (24H2 desktop) | Windows Server 2022, build 20348.6019 (older desktop) |
|---|---|---|
| **Top-level, follows the icons (`layer`, used)** | 26 of 26 | 26 of 26 |
| Top-level, owned by the icons' window (`owned`) | 24 of 26 | 23 of 26 |
| Child of the icons' window (`child`) | 16 of 26 | 20 of 26 |

Why not the others:

- **Child.** On 24H2 the see-through parts show the normal Windows wallpaper instead of the moving one. On both, a click on a half covered widget took the focus, clicks did not arrive while Explorer hung, and the widgets were gone after Explorer restarted.
- **Owned.** On both, the widgets stayed in front of a window that Win+D had brought back. After Explorer restarted, Win+D hid them.

MacDock and lumra (both MIT) also use top-level windows for their widgets. We only compared; no code was copied.

## What the test covers

- Above the wallpaper, also when the wallpaper program starts later; half see-through colours mix with it
- Below normal windows, also after clicks on the widget or the desktop
- Left clicks arrive and never activate the widget
- The desktop beside a widget still belongs to the icons
- Win+D, Win+D again, and a window opened on the shown desktop
- Explorer hanging, and Explorer killed and started again
- A position left of and above the main screen is kept
- No measurable processor time in 10 idle seconds

## Weak spots

- Widgets are above the icons. Icons under a widget are covered and cannot be clicked there.
- When something changes the order, a widget can be in the wrong place for a moment until the event arrives.
- Microsoft does not document how the desktop is built. A Windows update can change `Progman`, `WorkerW` or `SHELLDLL_DefView`. If the icons' window is not found, widgets stay where they are in the order.
- Another program that keeps itself in front of the icons, such as Rainmeter, may end up above or below our widgets.

## Not tested yet

- The real Wallpaper Engine. The stand-in attaches the way Lively Wallpaper documents and only draws one colour.
- Windows 11 itself. Both test machines run Windows Server.
- A real second screen. The test machines have one, so the widget at negative coordinates was placed there but never seen. Different scaling per screen is not tested either.
- Hovering, dragging and the mouse wheel; clicks on the empty part of a widget
- Full-screen games, virtual desktops, peeking at the desktop, sleep, and plugging screens in or out

## Trying it by hand

```
cargo build -p cd-win --examples
target/debug/examples/layer_widget.exe layer 400 300
```

This shows a blue and a half see-through green bar, and a second pair left of and above the main screen. Ctrl+C ends it. `tests/layer.ps1` is for test machines: it minimizes every window and kills Explorer.
