# Skins

A skin changes how Tickpane looks. It can change the colours, the glass
tint and density, the corner radius, the font, the text sizes and the spacing.

A skin is one small JSON file. Its name ends in `.tickpane-skin.json`. It holds
data only. A skin cannot run code, load fonts or images, or reach the internet.

## Quick start

1. Copy `docs/skins/example.tickpane-skin.json` to a new file, such as
   `forest.tickpane-skin.json`.
2. Change `name`, `author` and `version`, and change some colours.
3. Install it in Tickpane: Settings, Skin, Install a skin…. You can also drop
   the file on the settings window.
4. Choose it in the Skin list.

## The file

These fields are required:

| Field     | Rule                                                        |
|-----------|-------------------------------------------------------------|
| `format`  | The number `1`.                                             |
| `name`    | 1 to 40 characters.                                         |
| `author`  | 1 to 60 characters.                                         |
| `version` | 1 to 20 characters from `0-9 A-Z a-z . + -`.                |

These fields are optional:

| Field         | Rule                                                                 |
|---------------|----------------------------------------------------------------------|
| `description` | Up to 200 characters.                                                |
| `$schema`     | A link to the schema file for editors. Tickpane ignores it.          |
| `scheme`      | `"dark"` or `"light"`. Default: `"dark"`.                            |
| `colors`, `glass`, `font`, `shape`, `spacing` | Sections of values. See below. |

Text fields (`name`, `author`, `description`, `version`) may not contain `<`,
`>`, `://`, `url(` or control characters.

Tickpane refuses a file with a key it does not know, a duplicate key, a value
of the wrong type, `null`, or a file over 64 KiB.

A key you leave out keeps the Default value. A skin only changes what it names.

### Colours

Colours are hex only: `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa`. Names such as
`red`, and `rgb(...)`, `var(...)` and similar forms, are refused.

Each Default value below is written as it is in `src/app.css`. To write it in a
skin, use hex. For example, `rgba(255, 255, 255, 0.92)` is `#ffffffeb`, because
0.92 × 255 is about 235, and 235 is `eb` in hex.

| Key              | What it colours                                            | Default                                              |
|------------------|------------------------------------------------------------|------------------------------------------------------|
| `text`           | Main text.                                                 | `rgba(255, 255, 255, 0.92)`                          |
| `textMuted`      | Secondary text, such as dates and counts.                  | `rgba(255, 255, 255, 0.64)`                          |
| `textFaint`      | The faintest text, such as hints and placeholders.         | `rgba(255, 255, 255, 0.42)`                          |
| `accent`         | The accent: focus rings, selected controls, buttons.       | `#7db7ff`                                            |
| `onAccent`       | Text and marks on an accent control.                       | `#0b1220`                                            |
| `link`           | Links.                                                     | `#9cc8ff`                                            |
| `linkHover`      | Links under the pointer.                                   | `#c4ddff`                                            |
| `ok`             | Success marks.                                             | `#6fd6a0`                                            |
| `warn`           | Warnings.                                                  | `#f2c063`                                            |
| `overdue`        | Overdue dates.                                             | `#ff8a80`                                            |
| `priority1`      | Priority 1 (highest) marks.                                | `#ff7066`                                            |
| `priority2`      | Priority 2 marks.                                          | `#ffa033`                                            |
| `priority3`      | Priority 3 marks.                                          | `#5c9dff`                                            |
| `hover`          | Fill behind a row or control under the pointer.            | `rgba(255, 255, 255, 0.08)`                          |
| `selected`       | Fill behind a selected or pressed control.                 | `rgba(255, 255, 255, 0.13)`                          |
| `focus`          | Outline of the keyboard focus.                             | `color-mix(in srgb, var(--accent) 75%, transparent)`, that is the accent at 75 % |
| `border`         | Thin dividing lines.                                       | `rgba(255, 255, 255, 0.08)`                          |
| `borderStrong`   | The edge of a window that lies over other windows.         | `rgba(255, 255, 255, 0.14)`                          |
| `controlBorder`  | The border of inputs and buttons.                          | `rgba(255, 255, 255, 0.28)`                          |
| `field`          | Inside of a text field, a track or a switch.               | `rgba(0, 0, 0, 0.28)`                                |
| `panel`          | A panel on the glass, such as a notice or a question.      | `rgba(40, 40, 46, 0.9)`                              |
| `panelSunken`    | A recessed area inside a panel or a row.                   | `rgba(0, 0, 0, 0.22)`                                |
| `menu`           | The view switcher menu and the row's action menu.          | `rgba(38, 38, 43, 0.97)` for the switcher, `rgba(46, 46, 52, 0.97)` for the row menu |
| `inset`          | The details area and the done-today list.                  | `rgba(0, 0, 0, 0.16)`                                |
| `insetBorder`    | The edge of the details area and the done-today list.      | `rgba(255, 255, 255, 0.07)`                          |
| `done`           | The mark on a completed task.                              | `var(--ok)`, that is `ok`                            |
| `eventText`      | The title of a Google Calendar or Outlook event in Today and Upcoming. | `var(--text)`, that is `text`                       |
| `eventTime`      | The time of an event, and its details' secondary text.     | `var(--text-2)`, that is `textMuted`                 |
| `eventAccent`    | The dot of an event whose calendar has no colour of its own. | `#b8a4ff`                                          |
| `eventBackground` | The fill behind an event row.                             | `rgba(184, 164, 255, 0.1)`                           |
| `eventHover`     | The fill behind an event row under the pointer, and behind its opened details. | `rgba(184, 164, 255, 0.18)`     |
| `searchMark` | The fill behind matched text in search results. | `rgba(255, 207, 92, 0.3)` |
| `searchMarkText` | Matched text in search results, on top of that fill. | `var(--text)`, that is `text` |
| `dropTarget` | The fill of a drop target (Today, Tomorrow, a day) while a task is dragged. | `rgba(125, 183, 255, 0.08)` |
| `dropTargetHover` | The fill of the drop target under the pointer. | `rgba(125, 183, 255, 0.22)` |
| `dropTargetBorder` | The dashed edge of drop targets. | `rgba(125, 183, 255, 0.5)` |
| `dragGhost` | The label that follows the pointer while a task is dragged. | `rgba(46, 46, 52, 0.97)` |
| `focusTaskBackground` | The fill of the focus card. | `rgba(125, 183, 255, 0.1)` |
| `focusTaskAccent` | The edge and the mark of the focus card. | `var(--accent)`, that is `accent` |
| `timerProgress` | The run-down line of the focus timer. | `var(--accent)`, that is `accent` |
| `timerTrack` | The line behind the timer's run-down line. | `rgba(255, 255, 255, 0.12)` |
| `sourceTodoist` | Small square that marks a task from Todoist when several sources are shown. | `#ff6b5b` |
| `sourceNotion` | Small square that marks a task from Notion when several sources are shown. | `#a8a8b3` |
| `sourceGoogleTasks` | Small square that marks a task from Google Tasks when several sources are shown. | `#5aa9ff` |
| `sourceMarkdown` | Small square that marks a task from a Markdown notes folder when several sources are shown. | `#b694ff` |
| `sourceMicrosoftTodo` | Small square that marks a task from Microsoft To Do when several sources are shown. | `#3dd6c8` |
| `track`          | The track of a switch or a slider.                         | `rgba(255, 255, 255, 0.18)`                          |
| `thumb`          | The knob of a switch or a slider.                          | `#f2f4f8`                                            |
| `thumbBorder`    | The edge of the knob.                                      | `rgba(0, 0, 0, 0.35)`                                |
| `tickMark`       | The tick inside a checkbox.                                | `#101014`                                            |
| `sheen`          | A soft light at the top of the glass.                      | `rgba(255, 255, 255, 0.05)`                          |
| `shadow`         | Shadows under menus and rows.                              | `rgba(0, 0, 0, 0.3)` for small shadows, `rgba(0, 0, 0, 0.45)` for large ones |
| `scrollbar`      | The scrollbar thumb.                                       | `rgba(255, 255, 255, 0.18)`                          |
| `scrollbarHover` | The scrollbar thumb under the pointer.                     | `rgba(255, 255, 255, 0.32)`                          |

`shadow` sets both shadow sizes to one colour. The two Default values differ,
so a skin that sets `shadow` makes the large shadows and the small ones the
same colour.

### Glass

| Key            | What it changes                                                              | Allowed values             | Default              |
|----------------|------------------------------------------------------------------------------|----------------------------|----------------------|
| `glass.tint`   | The colour of the glass behind the widget.                                   | `#rgb` or `#rrggbb`, no alpha | `#141418` (the no-blur fallback uses `#16161a`) |
| `glass.opacity` | How dense the glass is, at the user's normal slider position (60 %).        | Whole number, 20 to 100    | `60`                 |

`glass.opacity` works with the user's opacity slider. The slider stays the
user's to set. Tickpane works out the density like this:

    density = user × skin ÷ 60

The result is kept between 10 and 100. At the slider's normal 60 %, you get the
skin's value. At 80 % with a skin value of 68, the density is 91.

### Font

| Key            | What it changes                                  | Allowed values                             | Default                                       |
|----------------|--------------------------------------------------|--------------------------------------------|-----------------------------------------------|
| `font.family`  | The font for all text.                           | The name of a font installed in Windows, 1 to 48 characters, letters, digits, spaces, `.`, `_` and `-`. It starts with a letter or digit. No double spaces. | Segoe UI Variable Text, then Segoe UI Variable, Segoe UI, Inter, system-ui |
| `font.size`    | Main text size.                                  | 10 to 18 px, at most one decimal           | `13px`                                        |
| `font.small`   | Small text size.                                 | 9 to 18 px                                 | `12px`                                        |
| `font.smaller` | Smaller text size, such as task details.         | 9 to 18 px                                 | `11.5px`                                      |
| `font.caption` | Captions and labels.                             | 8 to 16 px                                 | `11px`                                        |
| `font.heading` | Headings.                                        | 11 to 24 px                                | `15px`                                        |
| `font.title`   | Titles.                                          | 12 to 28 px                                | `17px`                                        |

Only fonts installed on the PC work. A skin cannot load a font from a file or
from the internet. The user's own text size setting still applies on top of
these sizes.

### Shape

| Key                  | What it changes                       | Allowed values | Default |
|----------------------|---------------------------------------|----------------|---------|
| `shape.windowRadius` | Corner radius of the widget window.   | 0 to 16 px     | `8px`   |
| `shape.controlRadius`| Corner radius of buttons and fields.  | 0 to 12 px     | `6px`   |

### Spacing

| Key                 | What it changes                                          | Allowed values | Default |
|---------------------|----------------------------------------------------------|----------------|---------|
| `spacing.rowPadding`| Space above and below each task row.                     | 0 to 16 px     | `6px`   |
| `spacing.rowHeight` | Smallest height of a task row. `0` means the height fits the text. | 0 to 64 px | `0px` |
| `spacing.rowGap`    | Space between two task rows.                             | 0 to 12 px     | `0px`   |
| `spacing.padding`   | Space between the window edge and its content.           | 4 to 24 px     | `18px`  |

## The editor check

Your editor can check the file as you type. Put this line in the skin file:

    "$schema": "./tickpane-skin.schema.json"

Keep `tickpane-skin.schema.json` in the same folder as the skin. The schema is
in `docs/skins/`. In VS Code the file then gets completion and error marks.
Tickpane never fetches the schema. The line is only for your editor.

## Testing a skin

- Install it: Settings, Skin, Install a skin…, or drop the file on the settings
  window.
- Install the same name again to update the skin. The result says "updated".
- If the file has an error, Tickpane says what is wrong and where. The current
  look stays as it was.
- Use Open skins folder in Settings to open the folder of installed skins. It is
  `%APPDATA%\com.bostan7.tickpane\skins`.
- A skin that breaks later, for example after you edit or delete its file,
  falls back to Default. Tickpane shows a notice that says why.
- Your opacity and text size settings still apply on top of the skin.

## Sharing a skin

Send the one `.tickpane-skin.json` file. The people you send it to install it
from Settings, as above.

A light skin should set `"scheme": "light"` and give every colour. Otherwise
some colours from the Default dark look stay in place.

## Not supported yet

- Free-form CSS.
- Images, such as background pictures.
- Web fonts. Loading a font from a file may come later, as an option the user
  turns on.
