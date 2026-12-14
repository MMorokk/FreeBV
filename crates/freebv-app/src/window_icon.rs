//! The FreeBV icon for the window title bar and taskbar.
//!
//! Packaged installs also carry the icon in their own formats (the Windows
//! exe resource, the `.desktop` icon, the macOS `.icns`); this one covers
//! running the plain binary, and X11 window managers that ignore the
//! `.desktop` file. Source: `packaging/freebv.svg`.

use std::sync::Arc;

const PNG: &[u8] = include_bytes!("../../../packaging/freebv.png");

/// The decoded icon, or `None` if the bundled PNG cannot be read (the
/// window then simply gets the system default).
pub fn icon() -> Option<Arc<egui::IconData>> {
    let img = image::load_from_memory_with_format(PNG, image::ImageFormat::Png)
        .ok()?
        .into_rgba8();
    let (width, height) = img.dimensions();
    Some(Arc::new(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    }))
}

#[cfg(test)]
mod tests {
    #[test]
    fn bundled_icon_decodes() {
        let icon = super::icon().expect("packaging/freebv.png decodes");
        assert_eq!((icon.width, icon.height), (256, 256));
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);
    }
}
