//! The Blitz window: an integrated ribbon of tabs above the terminal panes, on a single
//! background, or with `ui.vertical_tabs`, a column of tabs beside them.
//!
//! This module owns presentation and pointer geometry only. Every state change goes through
//! `Blitz::dispatch`; keys, focus policy and sessions belong to the application.

#[path = "ui/ai.rs"]
mod ai;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) mod app_icon;
#[path = "ui/download.rs"]
mod download;
mod glass;
#[path = "ui/icons.rs"]
pub(super) mod icons;
#[path = "ui/links.rs"]
mod links;
#[path = "ui/menu.rs"]
mod menu;
mod onboarding;
#[path = "ui/panes.rs"]
mod panes;
mod pixels;
#[path = "ui/plugin_tab.rs"]
mod plugin_tab;
#[path = "ui/scroll.rs"]
mod scroll;
#[path = "ui/settings.rs"]
mod settings;
mod sound;
#[path = "ui/switch.rs"]
mod switch;
#[cfg(windows)]
#[path = "ui/tab_popup.rs"]
mod tab_popup;
#[path = "ui/tabs.rs"]
mod tabs;
#[path = "ui/terminal.rs"]
mod terminal;
mod text_swap;
#[path = "ui/theme.rs"]
mod theme;

use blitz_core::{
    TabId,
    panes::{Rect, Side},
};
use gpui::{
    App, Bounds, Context, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Styled, TitlebarOptions, Window,
    WindowBackgroundAppearance, WindowBounds, WindowDecorations, WindowOptions, canvas, div, point,
    prelude::FluentBuilder, px, size,
};

use super::Blitz;

/// Visual state: animations, scroll offsets, hover and pointer gestures.
#[derive(Default)]
pub(super) struct UiState {
    sound: sound::Player,
    onboarding: onboarding::State,
    backdrop: glass::State,
    near_tabs: bool,
    reveal: Option<theme::Tween>,
    #[cfg(windows)]
    topmost: Option<bool>,
    reduced: Option<bool>,
    /// `BLITZ_REDUCED_MOTION`, read once.
    forced_reduced: Option<bool>,
    tabs: tabs::RibbonState,
    /// Since when something has been downloading, to keep quick cache checks out of sight.
    downloads: Option<std::time::Instant>,
    restored_panes: std::collections::HashMap<TabId, theme::Arrival>,
    settings_search: Option<theme::Tween>,
    category_indicator: Option<(theme::Tween, theme::Tween)>,
    menu: menu::MenuState,
    ask: ai::AskState,
    /// Each toggle row's thumb position, from off to on.
    switches: std::collections::HashMap<crate::settings::Field, Option<theme::Tween>>,
    /// Switch motion on the Plugins page, by plugin or permission.
    pub plugin_switches: std::collections::HashMap<crate::settings::Target, Option<theme::Tween>>,
    pub(super) typing: terminal::Typing,
    caret: terminal::Caret,
    /// Each visible pane's grid geometry from the last paint.
    cells: terminal::Geometry,
    coverage: terminal::SharedCoverage,
    /// The background each full-screen program fills its pane with.
    canvases: std::collections::HashMap<TabId, blitz_core::Background>,
    /// Smooth scrolling in each visible pane.
    glides: std::collections::HashMap<TabId, scroll::Glide>,
    selecting: bool,
    /// A selection dragged past its pane, which scrolls it.
    drag: Option<terminal::Drag>,
    /// Whether the timer that scrolls for `drag` runs.
    dragging: bool,
    /// The link under the pointer, marked as clickable.
    link: Option<links::Hover>,
    /// The link under a press, opened on release unless the pointer selected text.
    pressed_link: Option<links::Target>,
    /// Active mouse button forwarded to a TUI program with mouse tracking enabled.
    mouse_tracked: Option<(TabId, blitz_core::MouseButton, blitz_core::Cell)>,
    images: Images,
    /// The cell size in device pixels last reported to each tab's session.
    pub(super) cell_sizes:
        std::collections::HashMap<TabId, (Option<blitz_core::SessionId>, (u16, u16))>,
    /// A repaint is scheduled for blinking text.
    blinking: bool,
    /// Whether the current press also dismissed a menu.
    menu_was_open: bool,
    wheel: f32,
    panes: panes::PaneState,
}

pub(super) use panes::{GAP, MIN_PANE};

/// Terminal images ready to paint, by the address of their pixels.
type Images = std::collections::HashMap<
    usize,
    (
        std::sync::Arc<blitz_core::ImageData>,
        std::sync::Arc<gpui::RenderImage>,
    ),
>;

/// The paintable form of an image, made on first use.
fn render_image(
    images: &mut Images,
    data: &std::sync::Arc<blitz_core::ImageData>,
) -> Option<std::sync::Arc<gpui::RenderImage>> {
    let key = std::sync::Arc::as_ptr(data) as usize;
    if let Some((_, rendered)) = images.get(&key) {
        return Some(rendered.clone());
    }
    let mut bgra = data.rgba.clone();
    for pixel in bgra.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let buffer = image::RgbaImage::from_raw(data.width, data.height, bgra)?;
    let rendered = std::sync::Arc::new(gpui::RenderImage::new(vec![image::Frame::new(buffer)]));
    images.insert(key, (data.clone(), rendered.clone()));
    Some(rendered)
}

/// Frees the textures of images that no tab shows any more.
fn sweep_images(app: &mut Blitz, window: &mut Window) {
    if app.ui.images.is_empty() {
        return;
    }
    let shown: std::collections::HashSet<usize> = app
        .live
        .values()
        .flat_map(|tab| &tab.frame.images)
        .filter_map(|placement| placement.data.as_ref())
        .map(|data| std::sync::Arc::as_ptr(data) as usize)
        .collect();
    app.ui.images.retain(|key, (_, rendered)| {
        let keep = shown.contains(key);
        if !keep {
            let _ = window.drop_image(rendered.clone());
        }
        keep
    });
}
/// Only panes visible on reopen animate. Switching to a background tab stays instant.
pub(super) fn begin_restore(app: &mut Blitz) {
    if !app.config.settings.ui.compact {
        app.ui.tabs.begin_restore();
    }
    app.ui.restored_panes = app
        .visible()
        .into_iter()
        .map(|id| (id, theme::Arrival::Pending))
        .collect();
}

/// Shows a dragged tab's landing place over the shown panes, if it is over them.
pub(super) fn drag_over(
    app: &mut Blitz,
    dragged: TabId,
    previous: Option<TabId>,
    position: Point<Pixels>,
) -> bool {
    panes::drag_over(app, dragged, previous, position)
}

/// Keeps a selection that scrolls its pane under the pointer as a new frame arrives.
pub(super) fn follow_drag(app: &mut Blitz, id: TabId) {
    terminal::follow_drag(app, id);
}

/// Ends a drag over the panes, taking where it lands.
pub(super) fn take_dock(app: &mut Blitz) -> Option<crate::Dock> {
    panes::take_dock(app)
}

/// Clears any pane drag preview.
pub(super) fn clear_drop(app: &mut Blitz) -> bool {
    panes::clear_drop(app)
}

/// Shows where a tab from another window would sit in this window's strip.
pub(super) fn preview_incoming(app: &mut Blitz, id: TabId, pinned: bool, position: Point<Pixels>) {
    tabs::preview_incoming(app, id, pinned, position);
}

/// Clears the incoming tab gap.
pub(super) fn clear_incoming(app: &mut Blitz) -> bool {
    tabs::clear_incoming(app)
}

/// Finish a drop on the strip and return its index in the full tab order.
pub(super) fn take_incoming(app: &mut Blitz) -> Option<usize> {
    tabs::take_incoming(app)
}

/// The line on screen an Ask AI panel belongs to.
pub(super) fn ask_anchor(app: &Blitz, id: TabId) -> Option<Bounds<Pixels>> {
    ai::anchor(app, id)
}

/// Cancels a drag interrupted before its mouse-up arrived.
pub(super) fn cancel_drag(app: &mut Blitz, cx: &mut Context<Blitz>) {
    tabs::cancel_drag(app, cx);
}

/// Whether a tab press is active in this window.
pub(super) fn pressing_tab(app: &Blitz) -> bool {
    tabs::pressing(app)
}

/// The split a tab dragged over the terminal is looking at, which the terminal shows.
pub(super) fn peek(app: &Blitz) -> Option<TabId> {
    app.ui.panes.peek
}

/// Where the panes were laid out last, in window coordinates.
pub(super) fn area(app: &Blitz) -> Rect {
    panes::area(app)
}

/// A pane's painted width and height.
pub(super) fn pane_size(app: &Blitz, id: TabId) -> Option<(f32, f32)> {
    let painted = app.ui.cells.borrow().get(&id).copied()?;
    Some(painted.size())
}

/// How far a key press moves a divider: four columns across, or two rows down.
pub(super) fn nudge_step(app: &Blitz, side: Side) -> f32 {
    let painted = app
        .strip
        .active()
        .and_then(|id| app.ui.cells.borrow().get(&id).copied());
    match (side.dir(), painted) {
        (blitz_core::panes::Dir::Row, Some(p)) => 4. * p.cell(),
        (blitz_core::panes::Dir::Column, Some(p)) => 2. * p.line(),
        (blitz_core::panes::Dir::Row, None) => 32.,
        (blitz_core::panes::Dir::Column, None) => 34.,
    }
}

/// Window options for an integrated title bar on Windows and macOS. Linux keeps server-side
/// decorations until client-side resizing is implemented.
pub(super) fn options(cx: &mut App) -> WindowOptions {
    WindowOptions {
        #[cfg(target_os = "linux")]
        icon: app_icon::window_icon(),
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1040.), px(680.)),
            cx,
        ))),
        titlebar: Some(TitlebarOptions {
            title: Some("Blitz".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(14.), px(11.))),
        }),
        window_min_size: Some(size(px(360.), px(200.))),
        window_background: WindowBackgroundAppearance::Opaque,
        app_owns_titlebar_drag: cfg!(target_os = "macos"),
        window_decorations: Some(WindowDecorations::Server),
        app_id: Some("blitz".into()),
        ..Default::default()
    }
}

pub(super) fn render(
    app: &mut Blitz,
    window: &mut Window,
    cx: &mut Context<Blitz>,
) -> impl IntoElement {
    let palette = app.palette();
    #[cfg(windows)]
    let prefs = &app.config.settings.ui;
    #[cfg(windows)]
    if app.ui.topmost.replace(prefs.always_on_top) != Some(prefs.always_on_top) {
        set_topmost(window, prefs.always_on_top);
    }
    sweep_images(app, window);
    let background = glass::apply(app, window, palette);
    let forced = *app
        .ui
        .forced_reduced
        .get_or_insert_with(theme::reduced_motion);
    app.ui.reduced = Some(forced || app.config.settings.ui.reduced_motion);
    app.ui.caret.set(None);
    let view = cx.entity();
    let caret = app.ui.caret.clone();
    let tab_move = cx.listener(tabs::pointer_move);
    let tab_up = cx.listener(tabs::pointer_up);
    let text_move = cx.listener(terminal::pointer_move);
    let text_up = cx.listener(|app, _: &MouseUpEvent, window, cx| {
        terminal::pointer_up(app, window, cx);
    });
    let other_up = cx.listener(|app, event: &MouseUpEvent, _, _| {
        terminal::release_button(app, event.button);
    });

    let overlay = app.config.settings.ui.compact && app.strip.active() != Some(crate::SETTINGS);
    let height = app.config.settings.ui.tab_height + 10.;
    let width = tabs::column_width(app, window);
    let reveal = if overlay {
        let open = app.ui.near_tabs
            || app.tab_search.query().is_some()
            || app.rename.is_some()
            || app.menu.is_some()
            || tabs::pressing(app)
            || tabs::dragging(&app.ui.tabs);
        let now = std::time::Instant::now();
        let target = if open { 1. } else { 0. };
        let motion = app.ui.reveal.get_or_insert_with(|| theme::Tween::at(0.));
        if app.ui.reduced == Some(true) {
            *motion = theme::Tween::at(target);
        }
        motion.retarget(target, theme::BASE, theme::EASE_MOVE, now, false);
        if motion.running(now) {
            window.request_animation_frame();
        }
        motion.value(now)
    } else {
        app.ui.reveal = None;
        app.ui.near_tabs = false;
        1.
    };
    let mut column = if reveal > 0. {
        tabs::column(app, window, cx)
    } else {
        None
    };
    // Lay out the vertical search before assigning the ribbon's draggable area.
    let mut ribbon = (reveal > 0.).then(|| tabs::ribbon(app, window, cx));
    // Slide over the grid so hovering never resizes the PTY or reflows shell output.
    let floating = if overlay {
        let bg = palette.background();
        let bar = ribbon.take().map(|bar| {
            div()
                .absolute()
                .occlude()
                .bg(bg)
                .left(px(width))
                .right_0()
                .top(px((reveal - 1.) * height))
                .h(px(height))
                .child(bar)
        });
        let side = column.take().map(|side| {
            div()
                .absolute()
                .occlude()
                .bg(bg)
                .left(px((reveal - 1.) * width))
                .top_0()
                .w(px(width))
                .h_full()
                .child(side)
        });
        [bar, side]
    } else {
        [None, None]
    };
    let terminal = if app.strip.active() == Some(crate::SETTINGS) {
        app.ui.restored_panes.clear();
        app.ui.typing = Default::default();
        settings::view(app, window, cx)
    } else if let Some(id) = app
        .strip
        .active()
        .filter(|id| app.plugin_tabs.contains_key(id))
    {
        app.ui.restored_panes.clear();
        app.ui.typing = Default::default();
        app.ui.category_indicator = None;
        plugin_tab::view(app, id, cx)
    } else {
        app.ui.category_indicator = None;
        panes::view(app, window, cx)
    };
    // The tab column spans the window. Only the terminal sits below the ribbon.
    let content = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .children(ribbon)
        .child(terminal);
    let ask = ai::view(app, window, cx);
    let menu = menu::menu(app, window, cx);
    // A dragged tab holds the pointer, as in Element: a clear shield over the window keeps the
    // tabs, buttons and terminal beneath from showing hover while it passes over them.
    // A divider being dragged keeps its resize cursor the same way.
    let resizing = panes::resize_cursor(&app.ui.panes);
    let shield = (tabs::dragging(&app.ui.tabs) || resizing.is_some()).then(|| {
        div()
            .id("drag-shield")
            .absolute()
            .inset_0()
            .occlude()
            .when_some(resizing, |d, cursor| d.cursor(cursor))
            .on_mouse_move(cx.listener(pointer_move))
            .on_mouse_up(MouseButton::Left, cx.listener(pointer_up))
    });

    div()
        .id("blitz")
        .track_focus(&app.focus)
        .on_key_down(cx.listener(Blitz::key_down))
        .size_full()
        .relative()
        .flex()
        .bg(background)
        .font_family(theme::UI_FONT)
        .text_color(palette.fg())
        .on_mouse_down(MouseButton::Left, cx.listener(keep_focus))
        .on_mouse_down(MouseButton::Right, cx.listener(keep_focus))
        .on_mouse_move(cx.listener(pointer_move))
        .on_mouse_up(MouseButton::Left, cx.listener(pointer_up))
        .children(column)
        .child(content)
        .children(floating.into_iter().flatten())
        .children(ask)
        .children(menu)
        .children(tabs::floating(&app.ui.tabs))
        .children(shield)
        .child(
            canvas(
                |_, _, _| (),
                move |bounds: Bounds<Pixels>, (), window, cx| {
                    // Element listeners require a hovered hitbox. Follow the captured
                    // pointer outside the window, including release over the desktop.
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase == gpui::DispatchPhase::Capture {
                            tab_move(event, window, cx);
                            text_move(event, window, cx);
                        }
                    });
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                        if phase != gpui::DispatchPhase::Capture {
                            return;
                        }
                        if event.button == MouseButton::Left {
                            tab_up(event, window, cx);
                            text_up(event, window, cx);
                        } else {
                            // A program tracking the mouse needs every button's release.
                            other_up(event, window, cx);
                        }
                    });
                    let caret = caret.get().unwrap_or(bounds);
                    super::install_input(caret, window, cx, view.clone());
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_0(),
        )
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn set_topmost(window: &Window, enabled: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
    };
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(raw) = handle.as_raw() else {
        return;
    };
    // SAFETY: the window owns the borrowed HWND for this UI-thread call.
    unsafe {
        SetWindowPos(
            raw.hwnd.get() as _,
            if enabled {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            },
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

fn keep_focus(app: &mut Blitz, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Blitz>) {
    window.focus(&app.focus, cx);
}

/// Pointer motion anywhere in the window, so drags keep working outside their element.
fn pointer_move(
    app: &mut Blitz,
    event: &MouseMoveEvent,
    window: &mut Window,
    cx: &mut Context<Blitz>,
) {
    if app.config.settings.ui.compact && app.strip.active() != Some(crate::SETTINGS) {
        let near = near_strip(
            f32::from(event.position.x),
            f32::from(event.position.y),
            tabs::column_width(app, window),
            app.config.settings.ui.tab_height + 10.,
            app.ui.near_tabs,
        );
        if near != app.ui.near_tabs {
            app.ui.near_tabs = near;
            cx.notify();
        }
    }
    panes::pointer_move(app, event, window, cx);
}

fn near_strip(x: f32, y: f32, width: f32, height: f32, shown: bool) -> bool {
    let reach = |size| if shown { size + 12. } else { 12. };
    y <= reach(height) || (width > 0. && x <= reach(width))
}

#[test]
fn compact_tabs_stay_open_across_the_revealed_controls() {
    assert!(near_strip(300., 8., 0., 36., false));
    assert!(!near_strip(8., 90., 0., 36., false));
    assert!(near_strip(8., 90., 220., 36., false));
    assert!(near_strip(215., 90., 220., 36., true));
    assert!(!near_strip(240., 90., 220., 36., true));
}

fn pointer_up(app: &mut Blitz, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Blitz>) {
    panes::pointer_up(app, cx);
}

/// Where the keyboard menu for a tab opens: under the tab, or the strip's start.
pub(super) fn tab_anchor(app: &Blitz, id: TabId) -> Point<Pixels> {
    tabs::anchor(&app.ui.tabs, id).unwrap_or(point(px(tabs::GUTTER), px(tabs::RIBBON_HEIGHT)))
}

/// Where the new-tab popover opens: under the chevron's center.
pub(super) fn new_tab_anchor(app: &Blitz) -> Point<Pixels> {
    tabs::split_anchor(&app.ui.tabs)
}

/// Where the top-left Blitz logo menu opens: under the logo button's bottom-left corner.
pub(super) fn app_menu_anchor(app: &Blitz) -> Point<Pixels> {
    tabs::app_menu_anchor(&app.ui.tabs)
}
