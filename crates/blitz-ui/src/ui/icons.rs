//! Bundled Radix Icons (MIT, see `assets/icons/LICENSE.md`), drawn as tinted masks.
//!
//! Radix Icons are drawn on a 15 px grid. Render them at 15 px where possible so their
//! strokes stay on whole pixels.

use std::borrow::Cow;

use gpui::{Hsla, InteractiveElement, Styled, Svg, px, svg};

pub const ADD: &[u8] = include_bytes!("../../assets/icons/plus.svg");
pub const CLOSE: &[u8] = include_bytes!("../../assets/icons/cross-2.svg");
pub const PIN: &[u8] = include_bytes!("../../assets/icons/drawing-pin.svg");
pub const MINIMIZE: &[u8] = include_bytes!("../../assets/icons/minus.svg");
pub const MAXIMIZE: &[u8] = include_bytes!("../../assets/icons/square.svg");
pub const COPY: &[u8] = include_bytes!("../../assets/icons/copy.svg");
pub const DUPLICATE: &[u8] = include_bytes!("../../assets/icons/card-stack-plus.svg");
pub const PASTE: &[u8] = include_bytes!("../../assets/icons/clipboard.svg");
pub const RENAME: &[u8] = include_bytes!("../../assets/icons/pencil-1.svg");
pub const PIN_FILLED: &[u8] = include_bytes!("../../assets/icons/drawing-pin-filled.svg");
pub const SPLIT_RIGHT: &[u8] = include_bytes!("../../assets/icons/panel-right.svg");
pub const SPLIT_DOWN: &[u8] = include_bytes!("../../assets/icons/panel-bottom.svg");
pub const UNSPLIT: &[u8] = include_bytes!("../../assets/icons/open-in-new-window.svg");
pub const ZOOM: &[u8] = include_bytes!("../../assets/icons/enter-full-screen.svg");
pub const ALERT: &[u8] = include_bytes!("../../assets/icons/exclamation-triangle.svg");
pub const CHEVRON_DOWN: &[u8] = include_bytes!("../../assets/icons/find-next.svg");
pub const CHEVRON_UP: &[u8] = include_bytes!("../../assets/icons/chevron-up.svg");
pub const DOUBLE_LEFT: &[u8] = include_bytes!("../../assets/icons/double-arrow-left.svg");
pub const DOUBLE_RIGHT: &[u8] = include_bytes!("../../assets/icons/double-arrow-right.svg");
pub const DOUBLE_UP: &[u8] = include_bytes!("../../assets/icons/double-arrow-up.svg");
pub const DOUBLE_DOWN: &[u8] = include_bytes!("../../assets/icons/double-arrow-down.svg");
pub const CHEVRON: &[u8] = include_bytes!("../../assets/icons/chevron-down.svg");
pub const CHECK: &[u8] = include_bytes!("../../assets/icons/check.svg");
pub const GEAR: &[u8] = include_bytes!("../../assets/icons/gear.svg");
pub const SEARCH: &[u8] = include_bytes!("../../assets/icons/magnifying-glass.svg");
// Blitz's scoped searches share a lens, with a tab strip or terminal lines behind it.
pub const SEARCH_TABS: &[u8] = include_bytes!("../../assets/icons/search-tabs.svg");
pub const SEARCH_OUTPUT: &[u8] = include_bytes!("../../assets/icons/search-output.svg");
pub const CODE: &[u8] = include_bytes!("../../assets/icons/code.svg");
pub const RESET: &[u8] = include_bytes!("../../assets/icons/reset.svg");
pub const UPDATE: &[u8] = include_bytes!("../../assets/icons/update.svg");
pub const UNZOOM: &[u8] = include_bytes!("../../assets/icons/exit-full-screen.svg");
/// Drawn for Blitz in the Radix style: Radix has no terminal glyph.
pub const TERMINAL: &[u8] = include_bytes!("../../assets/icons/terminal.svg");
/// Six rounded segments for unseen terminal updates, drawn for Blitz.
pub const ACTIVITY: &[u8] = include_bytes!("../../assets/icons/segmented-ring.svg");
/// An open arc with the same radius and stroke as the activity ring.
pub const SPINNER: &[u8] = include_bytes!("../../assets/icons/spinner.svg");
/// A shield for administrator shells, drawn for Blitz in the Radix style.
pub const SHIELD: &[u8] = include_bytes!("../../assets/icons/shield.svg");
/// A cube glyph for plugins, drawn for Blitz in the Radix style.
pub const PLUGINS: &[u8] = include_bytes!("../../assets/icons/plugins.svg");
pub const GITHUB: &[u8] = include_bytes!("../../assets/icons/github-logo.svg");
/// A Return key drawn for Blitz. Radix Enter depicts a doorway.
pub const RETURN: &[u8] = include_bytes!("../../assets/icons/return.svg");
/// Ask AI: a star in a hexagon of pinpoints, drawn for Blitz.
pub const FROST: &[u8] = include_bytes!("../../assets/icons/frost.svg");
/// Frost in layers, which shimmer separately: two triangles of pinpoints and the star.
pub const FROST_A: &[u8] = include_bytes!("../../assets/icons/frost-a.svg");
pub const FROST_B: &[u8] = include_bytes!("../../assets/icons/frost-b.svg");
pub const FROST_STAR: &[u8] = include_bytes!("../../assets/icons/frost-star.svg");
/// The Blitz application mark, shown faintly while a new pane is still starting.
pub const LOGO: &[u8] = include_bytes!("../../assets/blitz.svg");

/// Point along the tab strip in the direction the group will move.
pub fn group_arrow(vertical: bool, collapsed: bool) -> &'static [u8] {
    match (vertical, collapsed) {
        (false, false) => DOUBLE_LEFT,
        (false, true) => DOUBLE_RIGHT,
        (true, false) => DOUBLE_UP,
        (true, true) => DOUBLE_DOWN,
    }
}

/// The size Radix Icons are drawn at.
pub const SIZE: f32 = 15.;

/// The size a glyph is drawn at among others in a menu column. The update arrows reach the
/// edges of their box, so they shrink to show about as much ink as the glyphs beside them.
pub fn menu_size(data: &[u8]) -> f32 {
    if data == UPDATE { 13. } else { SIZE }
}

/// An icon tinted with `color`. GPUI svgs do not inherit text color.
pub fn icon(data: &'static [u8], size: f32, color: Hsla) -> Svg {
    svg()
        .data(data)
        .size(px(size))
        .flex_none()
        .text_color(color)
}

/// An icon from static or dynamically loaded SVG bytes, tinted with `color`.
pub fn icon_cow(data: Cow<'static, [u8]>, size: f32, color: Hsla) -> Svg {
    svg()
        .data(&data)
        .size(px(size))
        .flex_none()
        .text_color(color)
}

/// An icon that changes color while its `group` is hovered.
pub fn hoverable(
    data: &'static [u8],
    size: f32,
    group: &'static str,
    color: Hsla,
    hover: Hsla,
) -> Svg {
    icon(data, size, color).group_hover(group, move |s| s.text_color(hover))
}
