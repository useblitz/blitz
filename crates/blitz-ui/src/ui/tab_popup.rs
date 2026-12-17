//! A non-activating Windows surface for the tab while the pointer is over the desktop.

use gpui::{
    App, AppContext, Context, IntoElement, Pixels, Point, Render, Window,
    WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{
    Foundation::POINT,
    UI::WindowsAndMessaging::{
        GWL_STYLE, GetCursorPos, GetWindowLongW, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOZORDER,
        SetWindowLongW, SetWindowPos, WS_CAPTION, WS_POPUP,
    },
};

use super::tabs::DragTab;

impl Render for DragTab {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.element()
    }
}

/// Coalesce moves and close the surface when the press releases its sender.
pub(super) fn open(
    tab: DragTab,
    pointer: Point<Pixels>,
    cx: &mut App,
) -> async_channel::Sender<()> {
    let (tx, rx) = async_channel::bounded(1);
    let bounds = tab.bounds(pointer);
    let options = WindowOptions {
        kind: WindowKind::PopUp,
        titlebar: None,
        focus: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Transparent,
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        ..Default::default()
    };
    let task = cx.open_window(options, move |_, cx| cx.new(|_| tab));
    cx.spawn(async move |cx| {
        let Ok(handle) = task.await else { return };
        while rx.recv().await.is_ok() && !rx.is_closed() {
            if handle
                .update(cx, |tab, w, _| follow_pointer(w, tab))
                .is_err()
            {
                return;
            }
        }
        let _ = handle.update(cx, |_, w, _| w.remove_window());
    })
    .detach();
    tx
}

#[allow(unsafe_code)]
fn follow_pointer(window: &Window, tab: &DragTab) {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(raw) = handle.as_raw() else {
        return;
    };
    let scale = window.scale_factor();
    let offset = tab.offset;
    let hwnd = raw.hwnd.get() as _;
    let mut cursor = POINT::default();
    // SAFETY: cursor is writable and the borrowed window keeps its HWND valid throughout
    // this UI-thread call. SWP_NOZORDER ignores the null insert-after handle.
    unsafe {
        let mut flags = SWP_NOACTIVATE | SWP_NOZORDER;
        // GPUI creates an overlapped window for PopUp. Windows adds a caption frame
        // whose bottom edge is visible underneath the transparent tab.
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        if style & WS_POPUP == 0 {
            SetWindowLongW(hwnd, GWL_STYLE, ((style & !WS_CAPTION) | WS_POPUP) as i32);
            flags |= SWP_FRAMECHANGED;
        }
        if GetCursorPos(&mut cursor) != 0 {
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                cursor.x - (f32::from(offset.x) * scale).round() as i32,
                cursor.y - (f32::from(offset.y) * scale).round() as i32,
                (f32::from(tab.width) * scale).round() as i32,
                (tab.height * scale).round() as i32,
                flags,
            );
        }
    }
}
