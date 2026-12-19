//! Presentation of custom non-terminal tabs backed by sandboxed WebAssembly plugins.
//!
//! The surface fills the tab edge to edge. Every cell boundary comes from one grid, snapped to
//! whole device pixels, and block characters are painted as rectangles. Glyph widths, including
//! those of fallback fonts, can therefore never move anything sideways.

use blitz_core::TabId;
use blitz_plugins::wasm::{self, ColorRole, PluginCell, PluginSurface};
use gpui::{
    AnyElement, App, Bounds, Context, FontStyle, FontWeight, Hsla, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, ParentElement, Pixels, ScrollEvent, SharedString, Styled,
    TextAlign, TextRenderingMode, TextRun, UnderlineStyle, Window, canvas, div, fill, font, point,
    px,
};

use super::{
    icons::{self, icon},
    theme::Palette,
};
use crate::{Blitz, i18n::Text};

fn color_for(palette: Palette, role: ColorRole) -> Hsla {
    match role {
        ColorRole::Background => palette.background(),
        ColorRole::Foreground => palette.term_fg(),
        ColorRole::Muted => palette.muted(),
        ColorRole::Accent => palette.accent(),
        ColorRole::Green => palette.tint(2),
        ColorRole::Red => palette.tint(1),
        ColorRole::Yellow => palette.tint(3),
        ColorRole::Cyan => palette.tint(6),
        ColorRole::Magenta => palette.tint(5),
        ColorRole::Surface => palette.active_bg(),
        ColorRole::Selection => palette.hover(),
        ColorRole::Border => palette.border(),
        ColorRole::Hover => palette.active_bg(),
    }
}

/// A grid that fills its area exactly: cells stretch by a few percent instead of leaving a margin.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Grid {
    cols: usize,
    rows: usize,
    cell: f32,
    line: f32,
}

impl Grid {
    fn fit(width: f32, height: f32, advance: f32, line: f32) -> Self {
        let blocks = |length: f32, cell: f32, block: usize, max: usize| {
            ((length / cell).floor() as usize / block * block).clamp(block, max)
        };
        let cols = blocks(width, advance, wasm::BLOCK_COLS, wasm::MAX_COLS);
        let rows = blocks(height, line, 1, wasm::MAX_ROWS);
        Self {
            cols,
            rows,
            cell: width / cols as f32,
            line: height / rows as f32,
        }
    }

    /// Bounds of `(x, y, width, height)` in cells, on whole device pixels so neighbors neither
    /// overlap nor leave a seam.
    fn rect(&self, area: Bounds<Pixels>, scale: f32, at: (f32, f32, f32, f32)) -> Bounds<Pixels> {
        let snap = |origin: Pixels, offset: f32| {
            px(((f32::from(origin) + offset) * scale).round() / scale)
        };
        let (x, y, width, height) = at;
        Bounds::from_corners(
            point(
                snap(area.origin.x, x * self.cell),
                snap(area.origin.y, y * self.line),
            ),
            point(
                snap(area.origin.x, (x + width) * self.cell),
                snap(area.origin.y, (y + height) * self.line),
            ),
        )
    }
}

/// The part of its cell a block character covers as `(x, y, width, height)`, and its opacity.
fn block(ch: char) -> Option<((f32, f32, f32, f32), f32)> {
    Some(match ch {
        '█' => ((0., 0., 1., 1.), 1.),
        '▓' => ((0., 0., 1., 1.), 0.75),
        '▒' => ((0., 0., 1., 1.), 0.5),
        '░' => ((0., 0., 1., 1.), 0.25),
        '▀' => ((0., 0., 1., 0.5), 1.),
        '▄' => ((0., 0.5, 1., 0.5), 1.),
        '▌' => ((0., 0., 0.5, 1.), 1.),
        '▐' => ((0.5, 0., 0.5, 1.), 1.),
        _ => return None,
    })
}

struct Face {
    family: SharedString,
    size: f32,
    weight: f32,
}

fn paint(
    surface: &PluginSurface,
    grid: Grid,
    area: Bounds<Pixels>,
    palette: Palette,
    face: &Face,
    window: &mut Window,
    cx: &mut App,
) {
    let scale = window.scale_factor();
    let drawn = |cell: &PluginCell| cell.ch != ' ' && block(cell.ch).is_none();
    for y in 0..surface.rows {
        let row = surface.row(y);
        let mut x = 0;
        while x < row.len() {
            let start = x;
            let bg = row[start].bg;
            x += 1;
            while x < row.len() && row[x].bg == bg {
                x += 1;
            }
            if bg != ColorRole::Background {
                let at = (start as f32, y as f32, (x - start) as f32, 1.);
                window.paint_quad(fill(grid.rect(area, scale, at), color_for(palette, bg)));
            }
        }
        // Blocks and text never share a cell, so one pass paints both after the backgrounds.
        let mut x = 0;
        while x < row.len() {
            let start = x;
            if let Some(((dx, dy, width, height), alpha)) = block(row[start].ch) {
                let ch = row[start].ch;
                let fg = row[start].fg;
                x += 1;
                while x < row.len() && row[x].ch == ch && row[x].fg == fg {
                    x += 1;
                }
                let color = color_for(palette, fg).opacity(alpha);
                // Full-width blocks join up. Half-width ones repeat in every cell.
                let (step, width) = if width == 1. {
                    (x - start, (x - start) as f32)
                } else {
                    (1, width)
                };
                for at_x in (start..x).step_by(step) {
                    let at = (at_x as f32 + dx, y as f32 + dy, width, height);
                    window.paint_quad(fill(grid.rect(area, scale, at), color));
                }
                continue;
            }
            if !drawn(&row[start]) {
                x += 1;
                continue;
            }
            let flags = row[start].flags;
            let fg = row[start].fg;
            x += 1;
            while x < row.len() && drawn(&row[x]) && row[x].fg == fg && row[x].flags == flags {
                x += 1;
            }
            let color = color_for(palette, fg);
            let text: String = row[start..x].iter().map(|cell| cell.ch).collect();
            let mut mono = font(face.family.clone());
            mono.weight = FontWeight(if flags & wasm::STYLE_BOLD != 0 {
                700.
            } else {
                face.weight
            });
            if flags & wasm::STYLE_ITALIC != 0 {
                mono.style = FontStyle::Italic;
            }
            let style = TextRun {
                len: text.len(),
                font: mono,
                color,
                background_color: None,
                underline: (flags & wasm::STYLE_UNDERLINE != 0).then_some(UnderlineStyle {
                    thickness: px(1.),
                    color: Some(color),
                    wavy: false,
                }),
                strikethrough: None,
            };
            let bounds = grid.rect(area, scale, (start as f32, y as f32, 1., 1.));
            let shaped = window.text_system().shape_line(
                text.into(),
                px(face.size),
                &[style],
                Some(px(grid.cell)),
            );
            shaped
                .paint(
                    bounds.origin,
                    bounds.size.height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                )
                .ok();
        }
    }
}

fn notice(glyph: &'static [u8], tint: Hsla, palette: Palette, message: SharedString) -> AnyElement {
    div()
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .px(px(24.))
        .child(icon(glyph, 20., tint))
        .child(
            div()
                .text_color(palette.muted())
                .text_size(px(palette.font_size))
                .child(message),
        )
        .into_any_element()
}

/// Renders the active WebAssembly plugin tab's character grid across the whole tab, using the
/// terminal font and theme palette.
pub fn view(app: &mut Blitz, id: TabId, cx: &mut Context<Blitz>) -> AnyElement {
    let palette = app.palette();
    let Some(tab) = app.plugin_tabs.get(&id) else {
        return div().flex_1().into_any_element();
    };
    if let Some(error) = &tab.error {
        let message = error.clone().into();
        return notice(icons::ALERT, palette.danger_text(), palette, message);
    }
    if tab.host.is_none() {
        let message = app.tr(Text::PluginPermissionRequired);
        return notice(icons::PLUGINS, palette.muted(), palette, message);
    }

    let settings = &app.config.settings;
    let face = Face {
        family: app.fonts.terminal(settings)[0].clone(),
        size: settings.terminal.font_size,
        weight: settings.terminal.font_weight,
    };
    let line = (face.size * settings.terminal.line_height).round().max(1.);
    let letter_spacing = settings.terminal.letter_spacing;
    let (family, font_size, weight) = (face.family.clone(), face.size, face.weight);
    let view = cx.entity();
    let line_px = line;
    let surface = canvas(
        move |area, window, cx| {
            let mut mono = font(family.clone());
            mono.weight = FontWeight(weight);
            let text = window.text_system();
            let font_id = text.resolve_font(&mono);
            let advance = (text
                .advance(font_id, px(font_size), 'm')
                .map_or(font_size * 0.6, |advance| f32::from(advance.width))
                + letter_spacing)
                .max(1.);
            let Bounds {
                size: gpui::Size { width, height },
                ..
            } = area;
            let grid = Grid::fit(f32::from(width), f32::from(height), advance, line);
            // Lay out in the same frame, so a resize never shows a stretched surface.
            let surface = view.update(cx, |app, cx| {
                let tab = app.plugin_tabs.get_mut(&id)?;
                let grid_changed = tab.grid != (grid.cols, grid.rows);
                tab.area = Some(area);
                tab.grid = (grid.cols, grid.rows);
                if grid_changed {
                    tab.resize(grid.cols, grid.rows);
                    if tab.error.is_some() {
                        cx.notify();
                    }
                }
                Some(tab.host.as_ref()?.surface_shared())
            });
            (grid, surface)
        },
        move |area, (grid, surface), window, cx| {
            if let Some(surface) = surface {
                // Subpixel rendering tints thin vertical strokes by their position, so two walls
                // would not match. GPUI shares this setting across windows: restore it.
                let previous = cx.text_rendering_mode();
                cx.set_text_rendering_mode(TextRenderingMode::Grayscale);
                paint(&surface, grid, area, palette, &face, window, cx);
                cx.set_text_rendering_mode(previous);
            }
        },
    )
    .size_full();
    div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |app, event: &MouseDownEvent, _window, cx| {
                app.plugin_pointer(id, wasm::MOUSE_CLICK, event.position, 0, cx);
            }),
        )
        .on_scroll(cx.listener(move |app, event: &ScrollEvent, _window, cx| {
            let delta = f32::from(event.delta.pixel_delta(px(line_px)).y);
            if delta == 0. {
                return;
            }
            let button = if delta > 0. { 1 } else { 2 };
            app.plugin_pointer(id, wasm::MOUSE_WHEEL, event.position, button, cx);
        }))
        .child(surface)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use gpui::size;

    use super::*;

    #[test]
    fn the_grid_fills_the_tab_in_whole_blocks() {
        for (width, height) in [(1040., 644.), (361., 164.), (1920.5, 1040.), (5120., 2880.)] {
            let grid = Grid::fit(width, height, 8.4, 18.);
            assert_eq!(grid.cols % wasm::BLOCK_COLS, 0);
            assert!(grid.cols <= wasm::MAX_COLS && grid.rows <= wasm::MAX_ROWS);
            assert!((grid.cols as f32 * grid.cell - width).abs() < 0.01);
            assert!((grid.rows as f32 * grid.line - height).abs() < 0.01);
            assert!(grid.cell >= 8.4 && grid.line >= 18.);
        }
    }

    #[test]
    fn font_size_changes_grid_density_on_wide_windows() {
        let small = Grid::fit(2560., 1440., 6.0, 14.);
        let medium = Grid::fit(2560., 1440., 7.2, 16.);
        let large = Grid::fit(2560., 1440., 10.8, 24.);
        assert!(small.cols > medium.cols && medium.cols > large.cols);
        assert!(small.rows > medium.rows && medium.rows > large.rows);
    }

    #[test]
    fn cells_share_edges_on_whole_device_pixels() {
        let grid = Grid::fit(1037., 643., 8.4, 18.);
        let area = Bounds::new(point(px(0.), px(36.)), size(px(1037.), px(643.)));
        for scale in [1., 1.25, 1.5] {
            for x in 0..grid.cols - 1 {
                let cell = grid.rect(area, scale, (x as f32, 0., 1., 1.));
                let next = grid.rect(area, scale, (x as f32 + 1., 0., 1., 1.));
                assert!((f32::from(cell.right() - next.left())).abs() < 0.001);
                let edge = f32::from(next.left()) * scale;
                assert!((edge - edge.round()).abs() < 0.01);
            }
        }
    }
}
