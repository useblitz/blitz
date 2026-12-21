# Design system

Close confirmation uses GPUI's platform warning prompt with Cancel first and an explicit
close action. One decision covers a group of tabs. Settings reuse the existing Element-style
select, numeric input and switch patterns described below. Compact mode reveals the ribbon
during tab search, renaming and Settings so keyboard users can see the target. Moving within
12 px of the top edge or the vertical tab column's left edge slides the controls over the
terminal in 160 ms. A 12 px margin beyond the open controls prevents flicker. Inactive tabs
use a pointer cursor.

Blitz follows Element's design language almost one to one. In a single flat panel, the
tabs, window controls and terminal share a background and the chrome stays quiet. Where Element
has nothing to say, or Affect UI does something better, Blitz folds in the
[Affect UI](https://www.affectui.com/design-system) pattern. Before adding a control, check
both references and record what was taken from each below.

The code lives in `crates/blitz-ui/src/ui.rs` and `src/ui/`. Tokens and motion are in
`ui/theme.rs`.

## Tab colors

Chrome's continuous group line distinguishes membership from selection. The stripe sits
flush with the top or left window edge. Tabs start 5 px from that edge. Individual tab borders
keep their own color. Reuse the Element-style shell disclosure for separate Group color and
Tab color rows. Each shows its current swatch and six chromatic ANSI roles plus Default.
Enter opens one section at a time, arrows skip hidden choices and Escape collapses first.
Adapt the existing Affect UI motion with a symmetric 200 ms reveal and reduced-motion bypass.

## Tokens

The [Blitz application icon](../crates/blitz-ui/assets/blitz.svg) is a white hexagon with a
transparent lightning cutout. The UI build renders it for Windows, the macOS Dock and X11.
For Wayland, install the matching [desktop entry](../crates/blitz-ui/assets/blitz.desktop)
in `~/.local/share/applications/` and the SVG in
`~/.local/share/icons/hicolor/scalable/apps/` with `blitz` on the desktop session's PATH.

Blitz Dark uses values from Element's `tokens.css` and its bundled Element Dark theme.
Blitz Light keeps the same geometry. Sublime Monokai, Sublime Mariana, Sublime Breakers,
Sublime Sixteen and Sublime Celeste follow the editor roles in the
[Sublime Text build 4107 mirror](https://github.com/twolfson/sublime-files).
Sixteen is a light scheme. Monokai uses yellow strings and green function names.
The [Xcode presets](https://github.com/lijiaxin2333/zed-xcode-themes/tree/main/vendor/xcode)
use the editor's syntax roles, with translucent colors composited over the editor background.
Blitz adjusts low-contrast syntax colors toward the foreground. Where Xcode uses the same
color for several identifiers, the corresponding ANSI slots also share that color.
Xcode's Presentation Large variants share Presentation's colors and
differ only in font size, which themes do not cover. Printing stays monochrome.
TextMate, Atom, JetBrains, Neovim and VS Code themes reinterpret their editor palettes for Blitz.
The syntax colors follow ANSI slots, with darker accents on light backgrounds and lighter
comments on dark backgrounds for terminal readability.
No editor assets or scheme files are bundled.

The [Vim schemes](https://github.com/vim/vim/tree/master/runtime/colors) supply Normal, Cursor
and terminal ANSI colors. Hans Fugal created Desert, Ron Aaron created Elflord and Murphy,
and David Nečas created Peachpuff.

The [Zed themes](https://github.com/zed-industries/zed/tree/main/assets/themes) supply terminal
colors, text accents and player cursors. They build on GitHub's One, Ike Ku's Ayu and
morhetz's Gruvbox. Blitz blends foreground into background for control states and adjusts
low-contrast ANSI text toward the foreground.

The coding agent themes adapt application colors to Blitz's fixed ANSI slots. The
[Mistral Vibe registry](https://github.com/mistralai/mistral-vibe/blob/main/vibe/cli-rust/src/ui/theme/registry.rs)
supplies the backgrounds, text, orange accents and status colors. Vibe's
[syntax tints](https://github.com/mistralai/mistral-vibe/blob/main/vibe/cli-rust/src/ui/theme/syntax.rs)
guide the syntax palette. The
[DeepSeek Harness interface](https://github.com/deepseek-ai/deepseek-harness/blob/master/packages/client/ui-theme/src/styles/design-platform.css)
supplies neutral, blue and status colors. DeepSeek's
[Shiki styles](https://github.com/deepseek-ai/deepseek-harness/blob/master/packages/client/ui-theme/src/styles/shiki.css)
guide syntax highlighting. Blitz fills missing ANSI slots from each application's own colors.

[Claude Code](https://code.claude.com/docs/en/commands) supplies accent, text and status colors
from version 2.1.50. Its highlighter relies on terminal colors, so Blitz maps status colors
to ANSI slots. Blitz uses neutral backgrounds and darkens some light-theme colors for
contrast. The Daltonized variants use blue for success. Claude Code's ANSI modes inherit the
terminal palette, so they have no separate Blitz presets.

Each theme follows the [Blitz Dark manifest](../plugins/blitz.dark/plugin.toml). All four
groups are required and colors use `#RRGGBB`. The UI background also fills the terminal.
Terminal defaults supply the foreground, cursor, black and white. Syntax roles supply red
(keyword), green (string), yellow (function), blue (variable), magenta (constant), cyan
(type) and bright black (comment). The bright group completes the 16 ANSI slots.
Applications decide which slots to emit. Blitz does not parse shell output as source code.

### Blitz Dark

| Role | Value | Use |
| --- | --- | --- |
| Background | `#000000` | Window, ribbon, terminal and menus |
| Text | `#e6e6e6` | Chrome text, menu rows, terminal foreground and cursor |
| Active text | `#f2f2f2` | Selected tab, rename field |
| Muted | `#7d7d7d` | Inactive tabs, icons, shortcut hints |
| Border | `#1c1c1c` | Menu border and rules |
| Hover | `#131313` | Inactive tab and menu row hover, close button hover |
| Active fill | `#1c1c1c` | Selected tab, icon button hover |
| Accent | `#7aa2f7` | Activity mark, rename ring, selection at 34% |
| Danger | `#e81123` | Mixed 60% into the text color for danger rows, 16% for their highlight |
| Warning | `#e3b341` | Settings warning text and icon, 14% for its hover fill |

Type: Geist at 12/16 px for all chrome, Geist Mono at 12 px with a 1.35 line height (16 px) for
the terminal by default. Controls use `ui.border_radius` (0 to 13 px, default 7).
Menus and other floating panels are 2 px rounder. Zero squares both.

Icons are [Radix Icons](https://www.radix-ui.com/icons): filled 1 px outlines on a 15 px grid,
drawn at 15 px so edges land on whole pixels and tinted explicitly because GPUI svgs do not
inherit text color. Element uses Heroicons; Radix replaced them by choice. Where Radix has no
icon, draw one in its style: one filled `currentColor` path with 1 px strokes and round ends.
Pinned tabs show Radix's drawing pin. The terminal glyph for "System default" was drawn this
way. Shells are the exception: each shows its real logo in full color, as Element's plugin
icons do. The bundled ones are Windows Terminal's profile icons. The maximize and
restore glyphs fill Radix's whole 13 px box, so they draw at 12 px to carry about the same ink
as the minus and the close cross, as Element sizes its window controls per glyph.

## Motion

Element's durations and curves, with Affect's gliding selection added.

| Token | Value | Use |
| --- | ---: | --- |
| Base | 160 ms, ease out (0.05, 0.7, 0.1, 1) | Menu entrance: fade in while moving 4 px |
| Slow | 240 ms, move (0.2, 0, 0, 1) | Tab slides, reordering, settling, opening, strip scroll |
| Glide | 160/220 ms, (0.25, 0.78, 0.3, 1) horizontally, (0.25, 0.9, 0.3, 1) vertically | Selected tab fill, leading edge first (Affect) |
| Glow | 180 ms, (0.22, 1, 0.36, 1) | Menu highlight between rows (Affect) |

Animations retarget from the current visual value. The first frame never animates. A new
tab grows from zero width while its neighbors slide; its label waits for 40% of the growth and
then fades in. Terminal output and selection changes render immediately. Reduced motion
(`BLITZ_REDUCED_MOTION=1` until the platform layer reports the system setting) jumps every
tween to its end state and keeps all state cues.

## Components

### Window and ribbon

Element's `TitleBar`, `TabStrip` and `WindowControls`. A 36 px ribbon on the shared background:
an 8 px gutter, the 26 px Blitz logo menu trigger, the search button, the tabs, the new-tab split
button directly after them, then draggable space (at least 24 px) and the window controls. Windows
uses an integrated title bar with native hit testing for drag, minimize, maximize and close, so
snap layouts work. Double-clicking the draggable space opens a tab instead of maximizing. macOS
keeps the traffic lights and starts the ribbon 78 px in. Linux keeps server decorations until
client-side resizing exists.

The top-left Blitz logo button follows Element's 26 px icon trigger without its hover fill: the
mark itself takes the selected tab's label color while hovered or open. It opens Blitz's menu panel
directly below it with Settings, Plugins (jumping to the Plugins category in Settings), Check for
updates (or Restart to update while one is ready), Restart
Blitz, and Quit and keep shells running. In vertical tabs mode it sits beside the search button at
the top of the column.

### Plugins settings tab and WebAssembly tabs

The Plugins category follows Element's `PluginsPage.tsx`: flat rows instead of cards, each with
an icon, name, description and switch, and a nested 1 px rail below. Affect has no accordion. Its
[Tree View](https://www.affectui.com/components/tree-view) and
[Setup Guide](https://www.affectui.com/components/setup-guide) are the closest patterns for the
disclosure: any number of rows may be open, and Enter or Space toggles them.

- **Details on demand.** Element always shows an enabled plugin's settings. Blitz folds
  permissions, version, repository and Remove behind a chevron, and opens them after an install so
  the new plugin's permissions can be allowed right away.
- **Install.** One text field with GitHub's mark in front takes `owner/repo` or a URL. Enter
  installs, and an Install button appears inside the field once it has text. The line below
  explains permissions, then shows the result.
- **Installed plugins heading.** An accent heading like the search results' group headings
  separates the field from the list, with a bordered Plugins folder button at its end that opens
  the install folder in the file manager. Element puts a section's action at the end of its
  heading, as `SettingsSubsection` does with Sessions' sign-out action, and Affect UI's
  [Card](https://www.affectui.com/components/card) header pairs a title with an end action the
  same way. The button has the Updates page's settings-control style, at input height.
- **Only what can be managed.** The list holds plugins that run code and plugins the user
  installed. Themes, fonts, shells, sounds and languages that ship with Blitz are chosen in their
  own settings and are not repeated here. Nothing is labeled by origin.
- **Keyboard.** Tab or the arrows visit the field, the Plugins folder button, each row, its
  switch, and, when open, every permission and Remove.
- **Plugin settings.** A plugin may declare settings, shown after the permissions in the
  same nested rail: a toggle uses the settings switch, a choice the checked menu anchored
  under its control, and text the inline edit that commits on Enter or blur and cancels on
  Escape. Reset sits beside a value away from its default, and a muted line says changes
  apply to new tabs. No new component: Element's `SettingRow` and switch/select/text-field
  patterns cover all three kinds, and Affect UI has no closer pattern for manifest-driven
  settings than its Switch, Select and Text Field, which the rows above already adapt.

Enabled WebAssembly plugins that declare custom tabs add a row to the new-tab popover and open
non-terminal tabs with their own 15 px Radix-style icon. SQLite Browser uses a custom database
cylinder with a 1 px outline and evenly spaced curved dividers. Like the other plugin icons,
it inherits the row's tint and adds no keyboard stop. A tab's surface reaches every edge of
the window. Its width is an even number of columns, since two columns by one row are roughly
square, and cells stretch slightly to leave no margin. Cell edges snap to device pixels and block
characters are painted as rectangles, so fallback fonts cannot shift the layout. Snake is plain
ASCII on the terminal background, with its walls along the window's edges. SQLite Browser uses
the same grid for a flat sidebar, a table header and a bottom SQL bar, with bold and underline
style bits, selection and border roles, and no nested cards. Pointer clicks choose tables, rows
and cells; the wheel scrolls rows; the keyboard keeps every action reachable.

### Updates settings tab and changelog

Element has no updates page and Affect UI has no changelog pattern; the closest precedents are
Element's category strip with flat settings rows and its `PluginsPage.tsx` list, which the
Plugins category already follows, and the conventional application-menu **Check for updates**
row. The Updates category therefore reuses the strip, the switch row for **Automatic updates**
(moved here from General) and one settings row with the same spacing as the rows above it:
**Blitz** and the running version as its title, the last check's outcome as its muted line,
and a bordered button at input height in the control column. It reads **Check now**, stays
muted and disabled while a check or download runs (the muted line says which), and becomes
**Restart to update** with an accent border, text and Radix Update icon once an update is
ready. Below it the changelog shipped with the build sits under an accent group heading like
those of search results; each version is a row with its date muted at the end over a hairline,
followed by its sections and their entries as flat lines, so it reads offline and at release
speed. The notes use a 20 px line height with 6 px between entries and 28 px between
versions, since entries wrap far more than setting descriptions. In menus the Update glyph is
drawn at 13 px, since its arrows reach the edges of the box and would otherwise look heavier
than the glyphs beside it. Copies that cannot update themselves keep the current version and
changelog and say why there is no check button. Keyboard Tab reaches the check
row after the toggle, and Enter or Space runs it, restarting into a ready update instead.

Adaptation: Element's window controls have no red close because it reads as OS chrome, and
Blitz keeps that. Affect's Icon Button was checked; Element's 26 px square, muted until
hovered, replaced it for consistency with the tabs.

### Tabs

Element's `Tab`: 26 px tall, 7 px corners, 10 px leading padding, 4 px apart, 140 to 180 px wide
by default. The strip scrolls at the minimum width with search open or closed. Pinned tabs
stay at 120 px. A smaller configured maximum caps both widths. The selected tab is filled `#1c1c1c` with `#f2f2f2`
text. Others are muted and fill `#131313` on hover. Labels truncate. Automatic titles use the
shared text transition below. Manual edits appear immediately. The close button and the
activity mark share one 26 px slot, so hovering never reflows the tab. A segmented blue ring
marks a tab that received a terminal update in the background. It gives way to the close button
on hover and clears on selection. The close button's hover fill matches the search cross: a
20 px rounded square. Shift the close button and its hit area 2 px right within the tab,
aligning the 26 px hit area with the tab's inner edge.
The active tab carries a barely visible 1 px
border. Blitz keeps Element's tab layout and borrows the rounded arcs of Affect's
[Spinner](https://www.affectui.com/components/spinner). The custom Radix-style ring stays
still because it marks an unseen update, which may outlast the command. The close button is
visible at 70% on the selected tab. Administrator tabs show the new-tab popover's shield
before their title. Pinned tabs, a Blitz addition, keep their title and close button behind a
leading drawing pin and hold a fixed 120 px width, never
wider than the other tabs. Middle-click closes, right-click opens the tab menu, double-click
renames, the wheel scrolls overflow without switching tabs, and selection scrolls the tab
into view.

While a managed shell starts, the same slot shows a 15 px spinner in the tab label color.
The open arc follows Element's `Spinner.tsx` and uses the activity ring's radius and stroke.
It turns once every 800 ms like Affect's clean spinner. Reduced motion holds it still.
Blitz keeps the spinner visible on hover until the first output or a launch error.
Middle-click, the keyboard shortcut and the tab menu can still close a loading tab.

With `ui.vertical_tabs = true`, the strip becomes a 220 px column running the full height
of the window, without a divider. Neither reference has vertical tabs. Blitz narrows Element's
300 px sidebar and uses its QuickPick row spacing. The search button above the tabs aligns with the ribbon
buttons, except on macOS where the native traffic lights occupy the top of the column.
The ribbon and terminal share the remaining width. The split button follows the list and
stays visible during overflow. Dragging, the selection indicator and edge fades run vertically.

From Affect's [Segmented Control](https://www.affectui.com/components/segmented-control): the
selected fill is one indicator that glides between tabs with the leading edge first, and the
strip fades 16 px at an edge with tabs beyond it. Element switches the fill in place.

### Terminal links

Element and Affect UI have no terminal links. The closest pattern is VS Code's terminal: a 1 px
underline and a pointing hand mark the link under the pointer. Blitz opens it with a plain click
on release, so a drag still selects, and marks a path only once it is known to exist. Programs
and scripts are revealed instead of opened.

### Ribbon search

Reuse Element's QuickPick focus behavior and checked menu with the existing Affect UI
Text Field adaptation. The magnifier opens terminal search in a pane. The scope menu
also opens with Alt+Down. Keep separate queries and reserve tab filtering for Tabs.
Use the same expanded width in both scopes and let vertical search extend into the ribbon.
Keep the focus ring while choosing a scope. Tint the scope and navigation controls on hover
without a background. Highlight the current result with a stronger accent. Hide the scope label first and
then the navigation buttons when space is tight. Enter and Shift+Enter remain available.

Element's TabStrip has no search field. Its QuickPick focuses the input on open, filters a
list live, accepts the highlighted result with Enter and dismisses with Escape. Affect's
[Text Field](https://www.affectui.com/components/text-field) preserves text on blur and
clears it on Escape. Blitz expands the magnifier in place and filters displayed tab titles
by case-insensitive substring. Enter selects the first match. Tab and clicks outside keep
the filter active, and keyboard cycling follows the visible tabs. Escape in the field or
the cross restores the full strip. The cross has a 20 px hover fill inside a 26 px target.

### Drag reordering

Element's `useTabDrag`: a press selects the tab, 5 px of travel starts a drag, the tab tracks
the pointer exactly and stays above its neighbors, a neighbor whose midpoint is crossed slides
out of the way on the move curve, and on release the tab settles into its slot at the same
pace. Pressing against an overflowing edge scrolls the strip. The dragged tab holds the
pointer: nothing it passes over, neither neighbors and their close buttons nor the chrome
buttons or the terminal, shows hover until release. The app receives one `Move` with the final
index. The trigger lifts out of the strip at 80% opacity, keeping its size and the exact grab
point. Its title and icons travel with it. The terminal stays in place. On Windows a
non-activating transparent popup carries the trigger across the desktop. On macOS and Linux
the overlay is confined to Blitz windows.

Tear-out and cross-window reattachment follow Windows Terminal and Chrome; neither Element
nor Affect UI has a cross-window tab drag. Dragging past the window edge previews the drop in
another Blitz window. The strip sizes itself for the extra tab before its neighbors slide
aside, so the last tab stays visible when space allows. The incoming tab settles into the
gap without playing the new-tab animation. Over a terminal, the pane preview shows the
target split. Releasing there attaches the tab with its
running session and selects it. Releasing outside every Blitz window opens a new window at
the pointer, sized like the source window and kept inside its display. A window's only tab
stays in its window instead of tearing out a duplicate of it. The tab keeps holding the
pointer in the destination, and a drag interrupted by focus loss clears every preview.
Administrator tabs, the Settings page and shells still preparing without a session stay in
their window.

### Inline rename

Element's `RenameField`: the label keeps its place in the layout and turns invisible, and the
field is drawn over it, so no tab shifts when renaming starts or ends. Blitz draws the text,
a 1 px caret and an accent selection at 34% itself, and scrolls long names to keep the caret in
view. Clicks place the caret, shift-click and drag extend the selection, and a click outside
commits. While editing, the tab's existing 1 px border takes the accent color to match the
focus edge of Element's fields. Affect's
[Text Field](https://www.affectui.com/components/text-field) was checked. Its boxed field
would change the tab's shape.

### Context menu

Element's `Menu`: a black panel with a 1 px `#1c1c1c` border, 4 px vertical padding and a light
shadow. Its corners are 2 px rounder than `ui.border_radius`, where Element adds 4 px. Its
rows and buttons keep the control radius. Rows are 26 px,
inset 4 px, with 12 px text and 10 px shortcut hints at the end. Rules span the panel with 4 px above and below.
Disabled rows drop to 40% opacity. The menu hangs 4 px below the requested point, goes above
it when there is no room, otherwise sits as low as possible, and stays 8 px inside the window.

From Affect's
[Context Menu](https://github.com/flohoeller/affectui/blob/main/components/context-menu-clean.tsx):
one highlight glides between rows (danger rows tint it red), the panel grows past 196 px up to
320 px for long labels instead of truncating, the entrance moves upward when the menu opens
above the point, and a press anywhere else dismisses it. Keyboard navigation and type-ahead
belong to the app.

Element's `Menu.tsx` rows can carry an icon: an icon row keeps a 16 px slot with 8 px leading
padding, while a row without one starts at the usual 10 px inset. Drawn glyphs are muted. Shell
logos keep their colors and fill the slot, because a logo made for an app icon loses its shape
below 16 px. From Affect's
[Dropdown Menu](https://github.com/flohoeller/affectui/blob/main/components/dropdown-menu-clean.tsx):
radio rows show a check where the shortcut would be, toggle rows show a compact switch there,
and choosing one keeps the menu open.

### New-tab split button

Windows Terminal's split button in Element's chrome: the 26 px plus opens a tab with the chosen
shell, and a 26 px chevron button beside it opens the new-tab popover. The chevron keeps the
active fill and full-strength glyph while the popover is open, and pressing it again closes it.
Ctrl+Shift+Space, Windows Terminal's binding, opens the popover from the keyboard with focus on
the shell trigger.

The popover keeps the order of Element's `newTabMenu.ts` and adapts Affect's
[Select](https://www.affectui.com/components/select) to open inline. Below "New tab" and a
rule, one row shows the current shell's logo and name with a Radix chevron on the right.
Click, Enter or Space turns the chevron and expands the list downward over 160 ms with the
base curve. "System default" comes first, then each plugin shell with its logo. Focus stays
on the trigger until pointer movement or keyboard navigation. The check marks the chosen
shell. Choosing a shell updates the row and collapses the list. Escape
collapses without changing the choice. Both return focus to the row and keep the popover open.

Popovers center below their triggers, including the chevron, settings choices and warning
badge. Window edges constrain the panel. Context menus stay at the pointer. Below "New tab" sits "New
administrator shell" under a shield drawn for Blitz in the Radix style, where the platform can
elevate at all: always on Windows, and where `sudo` or `doas` resolves elsewhere. It opens one
administrator tab, closes the popover, and leaves the chosen shell untouched. Its disabled
state covers the open UAC prompt, so a second click cannot ask twice. Splits wait for that
feature. On Windows the tab shows the setup spinner while the consent prompt is open; a
dismissed prompt leaves the alert panel with "Elevation was cancelled. Open a new admin shell
to try again." Elsewhere the shell's password prompt appears in the tab. System shells appear
when their program is installed. Managed shells appear on supported platforms before
installation. On first use, setup status stays in the tab. The terminal stays empty until
output or an error arrives. The shell section is hidden when no plugin shell is available.
Element's plus opens this menu itself and a second click closes it (`TabStrip.tsx`); Blitz
moves that trigger and its toggle to the chevron so the plus stays one click to a new tab.

Above the Settings rule, a row with a compact switch toggles whether new tabs start in the
focused tab's working directory. Its label starts at the menu's leading inset without an icon
slot, and the switch uses the settings switch's thumb travel and state colors at 24 by 14 px,
with a 10 px thumb. The thumb glides horizontally over the base curve and the track blends
between muted and accent; reduced motion jumps to the final position. It stays open when
toggled and is saved in `prefs.json`. When the focused tab has not reported a directory, new
tabs fall back to the shell's own launch directory.

The popover ends with a rule and a Settings row under Radix's gear. It opens or focuses
the Settings tab. Its shortcut is Ctrl+, or Cmd+, on macOS.

### Changing labels

Keep Element's fixed tab label slot and overlay editor. Adapt the rolling labels from Affect's
`thinking-loader.tsx`. In isolation the two labels briefly shared a slot without adding a tab
stop. Blitz crossfades both labels on a fixed baseline over 200 ms in a 16 px slot.
The fade starts on the left and reaches the last letters 60 ms later. Faint samples one pixel
to either side soften the fade. Keep shared prompt words such as “Search” stationary
along with icons, carets and key hints. Preserve each translation's word order.
Replace early incoming titles in place during bursts. Reduced motion skips the
transition, including one in progress. Use it for automatic tab titles, the Command Bar mode
switch and the empty search field's prompt.

### Command Bar

Element's closest pattern is the plugin Quick Pick in `QuickPickPanel.tsx`. In an isolated
run, opening focused its field, typing reset the active row and Enter chose the filtered
result. Keep that focus model and subsequence matching. Center one opaque menu up to 480 px
wide near the top of the window so filtering never moves the input or resizes the terminal.
Use the menu entrance, reduced-motion bypass, gliding highlight and existing 26 px rows.
Separate action groups with rules while browsing. When filtering, rank exact matches and
prefixes first, then substrings and shorter subsequences. Hide unavailable actions.
Keep shortcuts visible and close actions last in the unfiltered list.

Use the same 15 px lens over a tab strip for Search tabs and text lines for Search output.
Follow Element's clipboard for Paste and the leading icon slot in Affect's Command Menu.
Use Radix's clipboard, pencil and card stack with a plus for Paste, Rename and Duplicate.
Keep Split right and Split down in one section with Radix's right and bottom panel outlines.
Maximize and Restore use opposite full-screen arrows. Group arrows follow the tab strip.

The live [Affect UI Command Menu](https://www.affectui.com/components/command-menu)
kept focus in the field on ArrowDown and cleared a query on Escape. Adapt that behavior,
its trailing key hints and cmdk's single searchable list. A second Escape closes the bar.
Tab and the footer cycle views without losing the search when the unified History setting
(`terminal.history`) is enabled: commands, command history, then directory history, and back to
commands, animating the bar's height between views unless motion is reduced. When History is
off, hide the switcher and keep the bar on commands only. Keep shell and directory history
behind an explicit choice so opening the bar never reveals them. Use newest-first order there,
with the terminal typeface for command history and the UI sans-serif typeface for directory
history. Change the Enter hint from run to insert. Never append a newline.
Ctrl+Shift+P (Cmd+Shift+P on macOS) leaves Ctrl+P, Ctrl+K and Ctrl+R with the shell.

### Settings tab

Element's `SettingsView.tsx`, `SettingRow.tsx` and `fields.tsx` supply the search field,
remembered category, left-aligned descriptions, whole-row switches and immediate updates.
In an isolated run of the view, Escape cleared search and restored the category, and Space
toggled the focused switch. Blitz keeps both behaviors and adds Ctrl+F or Cmd+F to find the
search field. Settings opens with no input focused. A bordered 26 px square
expands with the tab search animation and uses the same focus ring and clear button.
Settings categories use the configured terminal tab height, including the collapsed category
selector. The selected category shares the terminal tab hairline. Typing starts a search unless a value
is being edited. Search covers all three categories, including the dotted keys used in TOML.

Settings centers a 720 px form in the space beside any vertical tabs. The heading, search
and code icon for the system editor stay above the scrolling rows. Horizontal categories
keep a second sidebar out of the window. Search results span categories with group headings.

Element's inline `Choice` in `fields.tsx` uses individual buttons and a dropdown when space
is tight. In the live component, Tab moved between buttons and Space selected one. Blitz
uses the single Tab stop and immediate arrow selection of Affect's
[Segmented Control](https://www.affectui.com/components/segmented-control). Left and Right
wrap. The neutral selection fill uses the ribbon's glide and respects reduced motion.
Each category is as wide as its translated label plus 10 px a side, so every language gets
even padding. When the strip no longer fits the form, a checked menu replaces it. Below
440 px controls stack
under their labels. The vertical tab column can shrink while Settings is active.

Row padding accounts for the title's 24 px Reset target and the font's leading so the
visible inset is about 8 px. Reset stays visible beside changed or invalid values.
Only open dropdowns and active value editors use an accent border.

Adapted from Affect's [Text Field](https://www.affectui.com/components/text-field),
[Number Input](https://www.affectui.com/components/number-input),
[Switch](https://www.affectui.com/components/switch) and
[Select](https://www.affectui.com/components/select). Number inputs have one keyboard stop,
arrow steps and separate pointer buttons. Font size and border radius use 42 px fields.
Line height keeps 62 px for decimal values. Switch tracks and thumbs are rounded rectangles
with 5 and 3 px radii in Settings, 4 and 2 px in menus, capped by the control radius.
Two centered 1 px grooves travel with the thumb. Round the ends and use a two-stop
gradient across each groove, keeping the highlight on the right in both themes.
Selects use Blitz's checked menus and switches show state by thumb position and color,
with the thumb gliding horizontally. The Text page
previews the resolved font and spacing.

### Nested settings

When a switch enables related controls, place them directly below it in reading order.
Inset the group 12 px from the row edge, draw a 1 px vertical line in the theme border
color and leave 7 px between the line and the child rows. Keep the controls aligned with
the right edge of the parent. Stack labels above controls below 460 px of available width.

Use the switch's pending value so the group appears or disappears immediately. Keep saved
child values when the switch is off. Hidden rows and their reset buttons take no space
and receive no keyboard focus. A search matching a hidden child should show its parent
switch. Use the same visible rows for rendering, Tab order and scrolling.

### Quick setup

Element has no onboarding. The closest patterns are its Settings form and the shell picker
described here: reuse their rows, checked choices, shell logos and keyboard focus styles.
Adapt Affect UI's [Stepper Form](https://www.affectui.com/components/stepper-form) with
persistent choices. Onboarding runs only on first launch and shows no tabs: the ribbon keeps
only its drag area and window controls. Settings has no entry back into it.

Five pages: welcome, shell, look, privacy and Ask AI. Every title, the welcome page's included,
is set like the Settings heading: 15 px on a 20 px line, spaced the same.

- **Welcome**: the pixel art fills the room above, 56 px clear of the title, one muted line saying how long
  setup takes and where to change things later, **Get started** and **Use the defaults**, and
  the language select. Use the defaults finishes at once with the current choices.
- **Later pages**: the title with one muted line under it and no art. Below the rows'
  own scrolling, **Back** on the left, the page dots in the middle and **Next** or **Finish**
  on the right, in line with the rows and without a divider.
- **Shell**: each card shows the shell's logo, name and, below it in the muted color, the
  manifest's one-sentence description; System default has its own. A new profile starts with
  Nushell chosen.
- **Look**: a few terminal lines in the chosen theme, font and size (shown at 20 px at most),
  then the Theme, Terminal font and Font size rows. Choosing a font downloads it at once so
  the preview shows it, with Geist Mono standing in meanwhile.

Buttons are the settings' own: 28 px high, bordered, with the hover fill for hover and
keyboard focus. The one that moves forward has the accent border and text, like **Restart to
update**. The page dots are 6 px, rounded up to the control radius, with the current one
stretched to 16 px; they only show the position. Neither reference library has such dots, and
Affect UI's Stepper Form gives no measures for its own. Focus starts on the forward button on
every page, so Enter walks through onboarding with every default. Tab follows the choices and
then the actions; Enter activates the focused control. Steps change without animation. First
launch offers no skip or new tab until preparation finishes. Below 500 px of window height
the muted lines and the shortcut list are left out.

#### Pixel art

Only the welcome page has it, as neither reference library has pixel art. It follows the
dithered pixel skyline of [infer.cheap](https://infer.cheap): square cells 7 px wide on an
8 px pitch, blocks two to seven columns wide, each shaded from foot to roof through orange,
pink, light blue, blue and cream with ordered (4 by 4 Bayer) dithering, a short grow-in and a
slow twinkle. The colors are the reference's, not the theme's; on a light background the top
one turns from cream to ink. The skyline is low in the middle, under the Blitz mark in the
top color. The art redraws about 30 times a second while it is on screen. Reduced motion
shows the finished picture, still.
### Searchable selects

Keep Element's checked menu for up to five options. With six or more, adapt Affect UI's
[Combobox](https://www.affectui.com/components/combobox) for single selection. Keep the
32 px search field above the scrolling list. Typing filters labels, Up and Down move between
matches, Enter applies the highlighted option and Escape dismisses the popover.

Group themes by editor or Blitz name prefix. Use muted titles and full-width
rules between sections. Hide empty sections and skip headings during keyboard navigation.
Omit editor prefixes in the rows, keeping full names in search and the closed
control. Show a pointer over buttons and enabled menu rows, including checked options.

Search matches words in any order and forgives missing separators and letters, with the closest
name selected. A chosen model shows without its organization, while the list keeps full IDs.

### Type Tester

Settings shows no font preview card. The terminal font menu ends in a Type Tester row instead,
after the new-tab menu's shell disclosure: a rule, the row and a chevron that turns as it
opens. It unfolds with the same symmetric 200 ms ease, and reduced motion skips the ease.
Choosing a font keeps the menu open and moves the check, so each choice can be tried. "Custom
font…" still closes it to type a name. The specimen is a 104 px box with the nested radius
and a 1 px border, set like the terminal: its font, weight, line height and color, with the
size capped at 20 px. A pangram comes first, then the shapes that tell monospace fonts apart.
Opening the row or clicking the box gives it the keys. The border turns to the accent and a
caret in the accent marks the cursor, or the selection takes the accent at 34%. Enter breaks
the line. Escape or Tab hands the keys back to the search. While a font waits for its
download, the box shows Geist Mono and a muted line says so. Element has no font tester; the
closest pattern is its disclosure rows.

### Glass and tab sounds

Glass is a single switch. It uses native compositor blur and an 85% theme background.
Only the root background becomes translucent. Menus and explicit terminal backgrounds
retain their fills. Windows uses acrylic to avoid legacy blur flashing during window moves.
Blitz caches the opacity floor by palette. It tests black or white behind the theme fill,
whichever reduces text contrast, targeting 4.5:1 for primary text and 3:1 for muted labels,
limited by each theme's original contrast.

[Bencho's Clack](https://bencho.dev/sounds) inspired two impacts 106 ms apart. Each mixes
filtered noise with a falling bass tone. Set `clack = true` for this profile or omit it
for a single tonal tap. Only opening and closing terminal tabs plays audio. Bulk closes
play once. Switching, search, restore and automatic exits are silent. A bundled plugin declares
`[contributes.sounds]` with integer `pitch` (50 to 2000 Hz), `decay_ms` (15 to 150)
and `brightness` (0 to 100). Register its manifest in `blitz_plugins::BUNDLED` to make
its display name available in the sound plugin menu.

### Terminal motion

On reopen, restored tabs and their controls appear together at their final widths. The
strip fades from transparent to full opacity over 260 ms with smoothstep easing. Each
frame advances at most 24 ms so a slow startup frame cannot skip the transition.
Each visible pane uses the same easing when its first
nonempty frame arrives. The grid stays fixed and input remains available. Background tabs
skip the reveal, as do compact mode's hidden strip and all surfaces under reduced motion.

With `ui.smooth_typing` at its default, `"subtle"`, the focused cursor eases horizontally over
72 ms for moves up to six cells. Recently typed cells start at 64% intensity and reach
full contrast over 110 ms. Row changes and larger jumps snap immediately. `"strong"` eases
any move over 180 ms, across rows too, and typed cells start at 28% and take 240 ms, each on
its own clock. Glyphs stay at full size on a fixed baseline throughout the fade. Pane changes
and scrolling through the history always snap the cursor.
Reduce motion disables both effects. Input method placement follows the logical cell.

`ui.smooth_scrolling` eases the grid to its new rows with Affect's movement curve, over 140 ms
at `"subtle"` (the default) and 320 ms at `"strong"`. Further steps continue from where the
grid is. It moves by whole device pixels and is cut off at the first and last row. Jumps
longer than a page, new output at the bottom, resizing and full-screen programs snap. Element
and Affect's Scroll Area rely on the platform's smooth scrolling, which a grid that moves by
lines does not get.

Dragging a text selection past the first or last row scrolls the history, at 10 rows a second
beside the edge and faster farther out, also while the pointer is outside the window. The
selection stays on its text while the view scrolls.

### Localization

Interface strings are typed messages with built-in English text and named `{placeholder}`
values. Localization plugins follow the theme plugin pattern: a `plugin.toml` declares
`[contributes.localization]` with a language tag and a TOML string table, whose sections
flatten to dotted keys such as `menu.new_tab`. The Settings tab adds a Language select in
Appearance, listing English and every plugin language under `ui.language`; changes apply
immediately and persist in `settings.toml`. An unknown tag warns and uses English. Missing
keys and translations whose placeholders do not match English fall back to English rather
than showing a broken format. German ships in `plugins/blitz.de`. Menu and select styling
covers the language choice; no new visual component was introduced.

### Settings warning

Element's `SettingsWarning`: when a setting fell back to its default or was ignored, a button
sits between the draggable space and the window controls, 26 px tall with 10 px padding,
showing Radix's exclamation triangle and "N invalid settings" at 11 px in Element's warning
`#e3b341`, with a 14% warning fill on hover. A file that does not parse reads "Settings not
applied". Element's button opens its settings tab. Blitz instead opens a menu listing each
problem, with its line where the hint would be. Problem rows open the file and the final row
opens the Settings tab.
That menu may grow to 480 px because its rows are sentences.

### Terminal

Element's pane: no card, the shared background, and text starting exactly where the tab labels
start (gutter plus tab padding, 18 px), with 11 px above and below from Element's pane gap,
border and tighter vertical padding. Cells use the selected terminal font's `m` advance. Font size
and line height come from the settings, with line pitch rounded to whole pixels. The focused
cursor is a `#e6e6e6` block with the covered glyph redrawn in black, or, by setting, a 2 px bar
or underline that leaves the glyph alone; unfocused, every style shows as an outlined block, as
in Windows Terminal. Session errors show centered as a muted line under a danger glyph; a shell
that exits cleanly closes its tab instead, as in Windows Terminal.

While a new pane is still starting and has no output yet after 300 ms, a 64 px Blitz mark sits
centered on the shared background at 16% of the muted color. The delay keeps fast shells from
flashing it. It is static so it needs no motion token and disappears on the first output or
error. Element leaves a new pane blank; Affect UI's
[Spinner](https://www.affectui.com/components/spinner) would imply blocking progress, so the
application mark is a quieter, inert placeholder.

`terminal.anti_aliasing` affects the grid and the glyph under the block cursor. GPUI draws
`subpixel` (default) or `grayscale` text. Unsupported backends and translucent windows use
grayscale. Both modes share the same font metrics, cell coordinates and selection geometry.

Selection follows Windows Terminal and desktop text views: drag selects cells in reading
order, double-click a word (whitespace and brackets, quotes, commas, semicolons and pipes end
it), triple-click a line, and shift-click extends. It is painted under the text in the rename
field's selection color, so both selections look the same. Typing and resizing
clear it. Affect's
[Code Block](https://www.affectui.com/components/code-block) was the closest library pattern;
nothing from it applies once the terminal has no card.

After a restart, a tab shows its earlier output, then a "── Restored session ──" line in the
palette's bright black (SGR 90), then the new shell. Element has no session restore, and no
Affect UI component fits, so this keeps old output in place above the new prompt, as terminals
that restore buffers do. The line is part of the terminal text rather than an overlay, so it
scrolls, selects and copies like output, and never covers the prompt.

### Ask AI

Neither Element nor Affect UI has a counterpart. The panel takes Element's menu radius and
shadow, plus Tailwind's `shadow-lg` at half strength so it lifts off busy output, and its light
follows Apple Intelligence's popover on macOS. It is 440 px wide, sits
4 px below the line it belongs to, and opens above when there is no room.

- **Frost**, the mark, is drawn for Blitz on Radix's 15 px grid: a filled star in a hexagon of
  pinpoints. While a model works, two triangles of pinpoints and the star fade and scale in turn
  over 1620 ms. The star settles in the text color when the answer arrives.
- **The light** is blue and violet in every theme, as the sign of a model at work. A 1 px gradient
  edge and two soft clouds wander on paths that do not repeat, from a new place each time, and
  highlights cross the background on random routes. While idle it runs at 36% strength and 22%
  speed, and it pauses in a background window.
- **Motion** is continuous. The panel starts as a bubble around Frost and springs open sideways
  with a slight overshoot. The footer drops out of it 70 ms later, the text follows, and the light
  blooms and settles. It folds back in 220 ms, even midway. Its height follows the content over
  360 ms, with the footer on the moving edge. Only the footer has a rule.
- **The thinking label** has a highlight crossing its letters every 1.9 s.
- **The footer** names the model without its organization, and where it runs. Enter's action shows
  a return key drawn in the Radix style at 12 px, because Radix's own enter icon is a door.
- **Beside a selection**, Frost waits in a square as tall as a tab (`ui.tab_height`) and opens into
  "Ask AI" under the pointer. It is dressed like the selected tab, with its fill and barely visible
  edge, and a 1 px soft shadow because it floats over the output.
- **While the built-in model downloads**, the panel keeps saying "Thinking"; progress shows in the
  ribbon's download indicator, and "Starting" names the model while it loads.

With reduced motion, the light stands still and Frost's layers keep three fixed strengths.

### Downloads

Element has no download status. After 400 ms, show one track in the ribbon where Element
places its SettingsWarning, 12 px clear of the window controls or buttons after it. It is
dressed as a tab from the shared tab metrics (`TabMetrics` in `tabs.rs`): the maximum tab
width and tab height from settings, the control radius (`ui.border_radius`) and the chrome
text size (`ui.font_size`) at the tab line height, with the active tab's text color.
The width is the configured maximum, so the track never shifts as its label changes, even
while real tabs shrink in a crowd.
Onboarding ends with the Blitz mark at 32 px, then a tab-width track 6 px high
with one centered status line under it, naming the downloads or the starting model. The
gate shares the tab font size and line height, and caps the same tab radius at half its
height, so pill ends become square when the radius is zero. Long lists wrap rather than
end in an ellipsis. No heading or percentage. The track shows from the start, fills by
the average share once every size is known, and stays striped across while a size is
unknown. The group sits 40 px above center. 32 px under it, a few shortcuts in bordered key
caps.

In the ribbon, stack concurrent transfers
in horizontal bands inside the same track, clipped to the outer tab corners. Keep
partial fills square at the advancing edge. Use Bootstrap-style slanted stripes in the
accent at 22% over a 10% tint, moving 16 px/s. With no known size, fill the band.
Reduced motion stops the stripes while progress continues.

### Split panes

Element's model is the starting point (`paneTree.ts`, `layout.ts`, `paneMenu.ts`). Every pane is
a tab, tabs shown together form a group laid out as a binary tree, a group's tabs stay together
in the strip, and closing a pane keeps focus in its split. Blitz departs from Element where
Element's interaction is unfinished:

- **Vertical tabs.** Extend vertical split lines through the ribbon when they touch its
  bottom edge. Keep resize targets below the ribbon so window dragging still works.
- **Placement by side.** Element splits by direction and always appends. Blitz splits toward a
  side, so a dropped tab can go left, right, above or below a pane, or along a whole edge of
  the split within 28 px of the terminal's border. Alt+Shift+D picks the side from the pane's
  shape as Element does: right when at least 1.2 times wider than tall, else below.
- **Gaps and minimums in pixels.** Element's 0.6% gap and 10–90% ratio clamp vary with window
  size and let nested panes collapse. Blitz uses a 9 px gap, so every divider can be grabbed
  without spilling into a pane. Each pane keeps at least 160 by 72 px. That is counted across
  every pane in line, so nested splits cannot be crushed.
- **Dividers.** A hairline halfway between the border token and the background, quieter than
  Element's border. It turns the accent while hovered or held. Affect's
  [Resizable](https://www.affectui.com/components/resizable) handle is the closest library
  pattern. It also lays a grab strip over a hairline, at 12 px. Blitz's 9 px gap leaves more
  room for text. Affect's page gives no handle colors. Double-click shares the split equally
  among the panes in line (three panes get a third each), after VS Code's sash. Shells reflow
  once on release instead of at every pixel, like Element's debounced refit. Affect's focusable
  handles and arrow-key steps become Alt+Shift+Arrow on the focused pane, four columns or two
  rows at a time, so Tab stays with the shell.
- **Focus.** Element borders the focused pane. Blitz instead dims the others to 60%, as WezTerm
  and Windows Terminal's unfocused appearance do. A box would crowd the 18 px text inset. The
  hollow cursor already marks unfocused panes. Alt+Arrow follows Element's geometric neighbor,
  but ties go to the pane used most recently, as in tmux, then to the one most in line.
- **Maximize.** Not in Element. Ctrl+Shift+Enter, or the pane menu, lets a pane fill its split
  while the others keep running. A chip at the top right, Radix's exit-full-screen glyph with
  "N hidden panes", restores it, so hidden panes are never mistaken for closed ones. Focusing
  another pane or splitting also restores.
- **Collapse.** Element's grouped TabStrip selection is the closest pattern. Adapt the
  [Affect Icon Button](https://www.affectui.com/components/icon-button) hover and the
  existing shell menu disclosure to the stripe. The 5 px inset accepts the pointer.
  Hovering anywhere in the group, including gaps between tabs, expands the stripe from
  3 to 20 px in the vertical
  column or 4 to 21 px in the horizontal ribbon. Keep the collapsed tab's animation identity
  stable as focus moves between panes. Center a Radix double arrow in the
  visible segment. Default to the theme warning role. Keep all four corners
  square and use the higher-contrast black or white glyph directly on the stripe.
  A collapsed group shows the Radix copy icon and localized Group label. Preserve pin
  and administrator indicators. Left or up collapses, right or down expands. Reduced motion skips the
  tween. The tab menu and Ctrl+Shift+G (Cmd+Shift+G on macOS) offer keyboard access.
  Keep pane layout independent of this window-local choice. Show all matching titles
  during search, and leave the stripe passive until the filter clears.
- **Strip.** Element marks every tab of the shown group active. Blitz spans one selection fill
  across them. The focused pane's label is bright and the others stay muted. Splits out of view
  keep a hairline outline around their tabs.
- **Dragging.** A tab dragged over the terminal keeps showing the split that was in view before
  the press, so it can join that split. A blue (#548fff) fill at 22% with an 85% border marks
  the landing area with square corners. It fades in and expands from an 8 px inset over
  160 ms on the arrival
  curve when the target changes. Reduced motion shows the final state immediately.
  A pane's tab dropped back on the strip becomes its own tab. Reordering
  within a split would change nothing on screen. Ctrl+Shift+Arrow moves a whole split, so the
  keyboard never breaks one apart.
- **Menus.** The pane menu follows `paneMenu.ts` with Copy, Paste, Split right and Split down,
  then adds Maximize or Restore, Move out of split and Close pane within a split. The tab menu
  adds "Split with current tab" for tabs out of view and "Move out of split" for panes.

## Checklist for new controls

Find the Element counterpart and the Affect counterpart, and study the live behavior. Keep
Element's tokens, sizes and motion unless Affect handles a state Element does not. Record the
references and adaptations here. Exercise default, hover, pressed, selected, disabled, focused,
overflow, long labels, reduced motion and mixed-DPI displays.
