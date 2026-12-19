# Product scope

Blitz targets Windows, macOS, and Linux. This document describes intended behavior.
See the [README](../README.md) for what runs today.

## Window and tabs

- Use a single background across custom window controls, the ribbon, and the terminal.
  Support horizontal tabs by default and optional vertical tabs. Keep the ribbon visible
  with one tab unless the user enables auto-hide.
- Support pinning, search, overflow scrolling, drag reordering, tear-out, cross-window
  reattachment, and keyboard equivalents. The wheel may scroll overflow without switching tabs.
  Double-click a title to rename it or empty ribbon space to open a tab.
- Show shell plugin icons by default, configurable automatic titles, and background activity.
  Preserve manual titles. Confirm closing running processes by default, with an opt-out.
- Provide browser-style actions for new, duplicate, rename, pin, move, split, close, close
  others, close left or right, and reopen. Closing the last tab opens a fresh terminal by
  default. Allow closing the window instead. Allow theme-relative colors for tabs and splits.
- The plus button launches the default profile. Its dropdown lists profiles, including one
  explicit administrator shell where supported, and a current-directory toggle. The
  administrator shell applies only to that tab and never changes the chosen profile. Resolve
  the directory from the focused pane and fall back to the profile when unknown.
- Support nested splits, drag resizing, keyboard navigation, temporary pane maximization,
  and moving panes between tabs. Keep session IDs stable throughout.

## Customization

Start with live-reloaded TOML. Reject invalid edits with a helpful location and retain the
last valid state. Later add a searchable settings tab with reset, plugin settings, profile and
workspace overrides, comment-preserving edits, import and export. Sync can follow.

Bundle Geist Sans for UI and Geist Mono for terminals as enabled font plugins. Offer JetBrains
Mono, Cascadia Mono, Zed Mono, Iosevka, IBM Plex Mono, Fira Code, and Nerd Font symbol fallback.
Support separate sizes, weight, line height, letter spacing, ligatures, and fallback chains.

Tab sounds default to Blitz Sounds and can be disabled or switched to another sound
plugin. Glass is optional and keeps the selected theme with automatic contrast adjustment.

Use one active theme for the UI, terminal and syntax colors. Ship Blitz Dark (default),
Blitz Light, five original palettes inspired by historical Sublime Text schemes
(Sublime Monokai, Sublime Mariana, Sublime Breakers, Sublime Sixteen and Sublime Celeste),
and the Xcode presets, including Xcode Dark, Xcode Light, Xcode Midnight, Xcode Classic,
Xcode Dusk and Xcode Sunset. Also include TextMate Twilight and Mac Classic, Atom One Dark
and One Light, JetBrains Darcula and IntelliJ Light, and Neovim Tokyo Night, Tokyo Night Storm
and Tokyo Night Day. Include VS Code Dark+, Light+ and Dark Modern, and an OS section with Campbell, Ubuntu and
macOS Basic.
Include Vim Desert, Elflord, Peachpuff and Murphy, plus Zed's One, Ayu and Gruvbox variants.
Include dark and light themes from Claude Code, DeepSeek Harness and Mistral Vibe, plus
Claude Code's two Daltonized variants.
Localize interface strings through language plugins, with German included.

Show full-screen programs on the theme's background by default, with an opt-out.

Keep at least one usable theme, UI font, and monospace font enabled. When removing an active
choice, switch to a valid replacement first.

Expose padding, tab dimensions, corner radii, animations, optional Glass,
compact mode, and always-on-top. Compact mode doubles as distraction-free mode.
A permanent status bar and inactive-window dimming are undecided.

## Sessions, plugins, and updates

Managed installation is the standard for new shell plugins. Keep system integrations explicit.
Each package declares supported operating systems and architectures and can provide profiles, an icon,
integration, and launch defaults. Use a common verified download mechanism for new shells and
updates. Make preloading profile-aware. Keep elevated and remote launches explicit.

Plan for a command palette, search, command boundaries, exit status, duration,
and output navigation. Keep regular terminal operation available without shell integration.
Consider session catch-up, a combined tab and session overview, and searchable command history
after the core workflow works. Named saved workspaces and Quake mode are deferred.

Direct installs should download updates in the background and restart on request. Respect
package-manager ownership, including Scoop and Chocolatey. Keep sessions alive across UI
restarts. Define server upgrade compatibility before promising seamless binary updates.

After ordinary window close, restore the layout on launch,
and each tab's output and folder by default. Storing output is an approved exception to never
storing terminal output: it stays encrypted under a key in the OS credential store, is deleted
once restored, and `terminal.restore_history` turns it off.

## Ask AI

Offer optional command help from a language model, off by default and invisible while off. One
source is active at a time: a built-in model that Blitz downloads and runs on this computer, a
local server with an OpenAI-compatible API, or OpenRouter. Download the built-in model only after
the user chooses it, and prepare it while Blitz is idle. Open it
from a selection, the context menu, the Command Bar or a shortcut. Keep it to one question and one
answer at the cursor, without a chat history. Never run a command, and never send anything before
the user submits a question. Reading the typed line must not depend on shell integration.

## Implementation order

1. Exercise the tab model in a GPUI gallery, including cross-window dragging and motion.
2. Connect one Ghostty session through a local server to the renderer. Test real shell input,
   Unicode, IME, resize, selection, clipboard, and scrollback on all three platforms.
3. Add splits, profiles, theme and font plugins, TOML settings, and session recovery.
4. Validate executable plugin permissions, shell delivery, updates, and packaging.
