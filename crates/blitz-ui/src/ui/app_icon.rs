//! Platform icons for unbundled builds. Windows reads the executable resource.

const PNG: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/blitz.png"));

#[cfg(target_os = "linux")]
pub(super) fn window_icon() -> Option<std::sync::Arc<image::RgbaImage>> {
    use std::sync::{Arc, OnceLock};

    static ICON: OnceLock<Option<Arc<image::RgbaImage>>> = OnceLock::new();
    ICON.get_or_init(|| match image::load_from_memory(PNG) {
        Ok(image) => Some(Arc::new(image.into_rgba8())),
        Err(error) => {
            eprintln!("blitz: could not decode window icon: {error}");
            None
        }
    })
    .clone()
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
pub(crate) fn set_dock_icon() {
    use objc2::{AnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;

    let Some(main) = MainThreadMarker::new() else {
        return;
    };
    let Some(icon) = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(PNG)) else {
        eprintln!("blitz: could not decode Dock icon");
        return;
    };
    // SAFETY: GPUI has started AppKit on the main thread and we pass a non-null NSImage.
    unsafe { NSApplication::sharedApplication(main).setApplicationIconImage(Some(&icon)) };
}
