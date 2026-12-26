# Custom themes

Choose "Custom" under Settings, Display, Theme. "New theme" starts with every colour set to the dark values. Edit the text and choose "Save theme".

## Format

A theme is a JSON object.

| Key | Needed | Value |
|---|---|---|
| `base` | Yes | `"dark"` or `"light"`. Colours you leave out come from this theme. |
| `colors` | No | An object with any of the colours below, each written as `#rrggbb`. |
| `name` | No | Allowed but ignored. The name is set in the app. |

Any other key is an error. So is a colour name that isn't in this list.

| Colour | Used for |
|---|---|
| `background` | The window |
| `surface` | Cards and panels |
| `raised` | Menus and dialogs |
| `selected` | The chosen row or button |
| `text` | Main text |
| `muted` | Secondary text |
| `border` | Lines and outlines |
| `accent` | Buttons and switches |
| `on-accent` | Text and icons on the accent |
| `accent-text` | Links and highlighted text |
| `highlight` | Other highlights |
| `danger` | Errors |

## Example

```json
{
  "base": "dark",
  "colors": {
    "accent": "#c678dd",
    "accent-text": "#c678dd",
    "on-accent": "#1d0826"
  }
}
```

Keep text readable. Aim for a contrast of at least 4.5 to 1 between text and its background.
