# Steam Desktop

The interface of the Steam desktop client: its colors, type sizes and controls. The theme sets `widget_style = "steam"`, which switches Aurora's shared controls to their Steam form and turns on the views in `apps/desktop/src/steam/`. A view that is not written yet shows Aurora's own page in these colors.

It has no `layout.toml`. The [Aurora Desktop](../steam-replica/README.md) theme goes the other way: it rebuilds the window bars and the library from a layout file and keeps Aurora's controls.

## Fonts

Steam uses Motiva Sans, a commercial font. This theme brings Noto Sans in four weights instead (300, 400, 500, 700); a line of text comes out up to 3 % wider or narrower than in Steam.

The four files are cut from Noto Sans 2.015 to Latin, Greek, Cyrillic and common symbols, and use the font's own plain capital I as the default one. Other scripts come from the fonts of the system. License: SIL Open Font License 1.1, see `assets/fonts/OFL.txt`.
