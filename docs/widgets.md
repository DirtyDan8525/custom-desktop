# Making a widget

A widget is a folder with a few text files. The app finds it by itself. Widgets cannot run programs, open files outside their folder or go online: they only say what to show.

The folders in `widgets/` are working examples. Copying one is the easiest way to start.

## widget.toml

```toml
format = 1
id = "hello"            # the same as the folder name
name = "Hello"
needs = ["time"]        # which data it uses
size = { minimum = [64, 40], default = [200, 100], maximum = [800, 400] }

looks = [
  { id = "plain", name = "Plain", file = "plain.toml" },
  { id = "tall", name = "Tall", file = "tall.toml", size = [120, 240] },
]

settings = [
  { id = "show_date", name = "Show the date", type = "toggle", default = true },
  { id = "amount", name = "Amount", type = "number", minimum = 1, maximum = 9, step = 1, default = 3 },
  { id = "side", name = "Side", type = "choice", options = ["Left", "Right"], default = "Left" },
  { id = "greeting", name = "Greeting", type = "text", default = "Hello" },
  { id = "color", name = "Colour", type = "color", default = "accent" },
]
```

The app makes a settings page from `settings`. Sizes are in pixels at 100% scale.

## A look

Each look is a tree of parts:

```toml
type = "column"
padding = "6%"
gap = 4
fill = "glass"
radius = "theme"
children = [
  { type = "text", text = "{settings.greeting}", size = "20%", color = "accent" },
  { type = "text", text = "{time:clock}", font = "display", size = "100%", grow = 1 },
  { type = "text", text = "{time:dddd}", size = 13, when = { taller_than = 90, value = "{settings.show_date}" } },
]
```

| Part | What it does | Its own fields |
|---|---|---|
| `row`, `column` | Parts next to or below each other | `children`, `gap`, `align`, `justify` |
| `stack` | Parts on top of each other | `children`, `align`, `justify` |
| `text` | Gets smaller to fit, then ends in dots | `text`, `size`, `min_size`, `weight`, `font` (`display`, `body`, `mono`), `color`, `align`, `valign`, `lines` |
| `shape` | `box`, `circle` or `bar` | `shape`, and for a bar `from`, `to` (0 to 1), `color`, `vertical` |
| `image` | A picture from the data, or a file in the folder | `image`, `fit` (`cover`, `contain`) |
| `icon` | One of the app's icons | `icon`, `size`, `color` |
| `meter` | Bars that move with the sound | `levels`, `bar`, `gap`, `color`, `middle` |
| `repeat` | One part for each item in a list | `each`, `item`, `layout` (`row`, `column`, `stack`, `grid`), `columns`, `gap`, `item_min`, `item_max`, `most` |

Every part can also have `when`, `grow`, `width`, `height`, `aspect`, `padding`, `fill`, `radius`, `border`, `border_width`, `shadow`, `opacity`, `rotation`, `tilt`, `offset`, `vary_tilt`, `vary_offset`, `action` and `target`.

**Lengths** are numbers, or percentages of the widget's shorter side. For `width` and `height` a percentage is of the surrounding part, and for `radius` of the part itself.

**`grow`** shares out the room that is left. 2 gets twice as much as 1.

**`when`** shows a part only if everything in it is true: `wider_than`, `narrower_than`, `taller_than`, `shorter_than` (the size of the widget), `value` (there is one, and it is not 0, empty or false), `value` with `is`, and `not`. Use it to show more when the widget is larger.

**`repeat`** shows as many items as fit, each at least `item_min` long. Inside it, `{item.name}` is a value of the item and `{index}` counts from 1. In a `stack`, `vary_tilt` and `vary_offset` give each item its own turn and place, which is how the pile of photos works.

**Colours** are names from the theme, so a widget follows the tint that somebody picked: `text`, `soft`, `faint`, `line`, `accent`, `on_accent`, `glass`, `panel`, `paper`, `ink`, `shadow`, `warm`, `cool`. Fixed colours are refused. A colour can also come from a setting or from the data.

**`action`** makes a part clickable: `tick` (with `target = "{item.id}"`), `edit`, `play_pause`, `next`, `previous`, `add` (a new task), `next_picture`, `choose` (the place for the weather, the pictures or the calendars). The app does the work.

## Values

`{name}`, `{name:format}` or `{name:format|text when there is none}`. Write `{{` for a brace.

| Format | Result |
|---|---|
| `clock` | 9:05 PM or 21:05, as the person prefers |
| `short` | The same without AM and PM |
| `h` `hh` `H` `HH` `m` `mm` `s` `ss` `tt` | Hour, minute, second, AM or PM |
| `d` `dd` `ddd` `dddd` `M` `MM` `MMM` `MMMM` `yy` `yyyy` | Day, weekday, month, year |
| `0` `0.0` `0.00` | A number with that many decimals |
| `0%` | 0.25 becomes 25% |
| `upper`, `lower` | Capital or small letters |

Anything that is unavailable is simply missing, so add a `|fallback` or a `when`. The app redraws a widget only when a value that it shows changes. Leave seconds out if you do not need them: the widget then wakes once a minute.

| Data | Values |
|---|---|
| `time` | A time, with `hour`, `minute`, `second`, `day`, `month`, `year`, `hour_angle`, `minute_angle`, `second_angle`, `day_progress` |
| `weather` | `temp`, `high`, `low` (numbers, in the person's unit), `condition`, `icon`, `place`, `status` (why there is no weather yet), and `days`: a list with `name`, `icon`, `high`, `low`, and `low_at`, `high_at` (0 to 1, the place between the coldest and warmest of all days) |
| `calendar` | `events`: a list with `title`, `location`, `day`, `start`, `end` (times), `note` ("All day" or "Ongoing" when there is no `start`), `calendar`, `color`. `month`: `name`, `year`, `weekdays` (7), `days` (42) with `number`, `today`, `other` (not this month), `busy`, `color` |
| `media` | `title`, `artist`, `album`, `cover` (a picture), `progress` (0 to 1), `playing`, `idle` (there is no player) |
| `pictures` | `items`: a list with `image` and `caption` |
| `system` | `cpu`, `gpu`, `memory`, each with `name`, `icon`, `use` (0 to 1) and `temp`. `parts`: a list of the same |
| `batteries` | `devices`: a list with `name`, `kind` (an icon), `level` (0 to 1), `charging` |
| `tasks` | `items`: a list with `id`, `title`, `done`, and `left`, how many are not done |
| `notes` | `text`, one for each widget on the desktop |
| `sound` | `levels`: a list of numbers from 0 to 1, for a `meter` |

Icons: `clear-day`, `clear-night`, `partly-cloudy-day`, `partly-cloudy-night`, `cloudy`, `fog`, `drizzle`, `rain`, `sleet`, `snow`, `thunder`, `wind`, `sunrise`, `sunset`, `drop`, `calendar`, `clock`, `music`, `picture`, `note`, `check`, `play`, `pause`, `next`, `previous`, `processor`, `graphics`, `memory`, `temperature`, `battery`, `charging`, `headphones`, `mouse`, `keyboard`, `controller`, `phone`, `laptop`.

## Checking it

Run `cargo test -p cd-core`. It loads every folder in `widgets/` and tries each look from its smallest to its largest size. A mistake names the file and the field:

```
Widget hello, plain.toml, children[1].colour: is not known here. Possible names: type, when, ...
```

## Calendars

Calendar widgets read iCalendar (.ics) addresses. In Google Calendar on a computer: Settings, pick the calendar, Integrate calendar, *Secret address in iCal format*. A work or school account may not offer it. Anyone with this address can read the calendar, so the app treats it like a password. If it leaks, press *Reset* there to get a new one.

Google does not say how quickly a change reaches this address. How often the app asks for it is the other half of the delay.

Left out rather than shown at a wrong time: repeats by week number, day of the year or hour, changes to "this and all later" repeats written as one rule (`RANGE=THISANDFUTURE`), and times in a zone that the feed does not describe. Invitations that were declined cannot be recognised, and changes cannot be sent back: the address is read-only.
