//! Shared native-window identity and X11 icon for all Note windows.
use gpui::WindowOptions;

pub use release_channel::APP_ID;

pub fn app_window_options() -> WindowOptions {
    WindowOptions {
        app_id: Some(APP_ID.to_owned()),
        #[cfg(target_os = "linux")]
        icon: Some(linux_icon()),
        ..Default::default()
    }
}

#[cfg(target_os = "linux")]
fn linux_icon() -> std::sync::Arc<image::RgbaImage> {
    static ICON: std::sync::LazyLock<std::sync::Arc<image::RgbaImage>> =
        std::sync::LazyLock::new(|| {
            std::sync::Arc::new(
                image::load_from_memory_with_format(
                    include_bytes!("../assets/app/note.png"),
                    image::ImageFormat::Png,
                )
                .expect("bundled Note icon must be a valid PNG")
                .into_rgba8(),
            )
        });
    ICON.clone()
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    #[test]
    fn bundled_icon_is_valid_and_shared() {
        let first = super::linux_icon();
        assert_eq!(first.dimensions(), (512, 512));
        assert_eq!(first.get_pixel(0, 0).0[3], 0);
        assert!(std::sync::Arc::ptr_eq(&first, &super::linux_icon()));
        assert_eq!(
            super::app_window_options().app_id.as_deref(),
            Some(super::APP_ID)
        );
    }
}
