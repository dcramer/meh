---
name: draw-icon
description: Draw an icon in meh's engraved style from a few plain shapes, for meh's own set or an extension's icon.svg. Use when asked to make, draw, redraw or fix an icon, when a new extension, connector, panel or page needs one, or when an icon looks out of place beside the others. Not for the illustrations or the app's own logo (scripts/icons.ts), and never for another company's logo.
---

# Draw an icon

You decide what it shows and draw it with plain shapes. `engrave.mjs` does the style, so every icon gets the same light and line:

```sh
node .agents/skills/draw-icon/engrave.mjs plain.svg icon.svg          # up to 24 px, for extensions and the app
node .agents/skills/draw-icon/engrave.mjs plain.svg big.svg --large   # 32 px and up
```

## Whose logo is it?

- **An idea, such as a file or a lighthouse:** draw it.
- **Your own product's logo:** give its shapes `class="mark"`. The outline stays exactly as it is, and light is cut into it.
- **Someone else's logo,** such as a device's system, an agent or a service: leave it as its maker made it, in one colour. Many
  brand rules forbid changes, and people have to recognise it.

First look for the idea in `brand/icons/drawn`. To add one to the set, put its plain shapes there and run
`node scripts/draw-icons.mjs`, which engraves it for every app. Extensions name an icon in `plugin.json` and never need a drawing of their own for a panel, a
page or a button. Only `icon.svg` is theirs.

## Draw the plain shapes

A 24 by 24 SVG with `path`, `circle`, `ellipse`, `rect`, `line`, `polyline` and `polygon`. No groups, transforms, styles or text.

```svg
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">
  <path class="flat" d="M9 9h6l2 12H7z"/>
  <rect class="line" x="9.4" y="4.4" width="5.2" height="4.4" rx="1"/>
  <path d="M12 4.2V2.4M6.2 6.6 2.6 5M17.8 6.6 21.4 5"/>
</svg>
```

| `class` | For | What it gets |
| --- | --- | --- |
| `flat` | A closed shape with a flat front: a page, a box | An outline, and shading from the lower right |
| `ball` | A closed shape that's round: a bell, a bubble | An outline, and shading that follows the curve |
| `line`, or none | Everything else, open or closed | An outline. An open line gets thin ends |
| `solid` | Something small and full: a dot, a star | Filled as it is |
| `mark` | Your own logo | Its own shape, with light cut in |

- **Draw one thing people know,** from the front, and not a scene. Six shapes are plenty.
- **Keep 2 units free around it,** and as much between two lines. Closer lines run together at 18 px.
- **Shade one shape, two at most.** Shapes drawn later stay clear of the shading, so put the detail last.
- **Don't draw the shading or a line's thickness yourself.** If all icons should change, change the numbers at the top of
  `engrave.mjs`. If one icon needs it, a shape can say `data-weight="1.2"` for a heavier line, `data-ends="start end"` for how thick each end
  is, and `data-shade-after="x y"` for where its shading begins.

## Look at it

Put it in a page at 18 px, on `#141517` and on `#f6f4f0`, between three icons from the set, and look at a screenshot at normal and
double scale. It's done when you can tell what it is at 18 px without its name, and it's neither darker nor larger than the others.
If it isn't, take shapes away before you move them.
