//! Native clipboard formats not exposed by GPUI.
use gpui::{App, AppContext, ClipboardItem, Image, ImageFormat, RenderImage};
use image::ImageEncoder;
use std::sync::Arc;

pub fn clipboard_html(cx: &App) -> Option<String> {
    if cx.is_test() {
        return None;
    }
    arboard::Clipboard::new().ok()?.get().html().ok()
}

pub fn copy_html(html: String, text: String, cx: &mut App) {
    if !cx.is_test() && with_clipboard(|c| c.set_html(html.as_str(), Some(text.as_str()))).is_ok() {
        return;
    }
    cx.write_to_clipboard(ClipboardItem::new_string(text));
}

// On Linux the owner has to stay alive to serve later requests from other apps.
fn with_clipboard(
    write: impl FnOnce(&mut arboard::Clipboard) -> Result<(), arboard::Error>,
) -> Result<(), arboard::Error> {
    #[cfg(target_os = "linux")]
    {
        use std::sync::Mutex;
        static CLIPBOARD: Mutex<Option<arboard::Clipboard>> = Mutex::new(None);
        let mut owner = CLIPBOARD.lock().unwrap_or_else(|err| err.into_inner());
        let clipboard = match owner.as_mut() {
            Some(clipboard) => clipboard,
            None => owner.insert(arboard::Clipboard::new()?),
        };
        write(clipboard)
    }
    #[cfg(not(target_os = "linux"))]
    write(&mut arboard::Clipboard::new()?)
}

pub fn copy_image(image: Arc<RenderImage>, cx: &mut App) {
    #[cfg(target_os = "linux")]
    let native = !cx.is_test();
    let task = cx.background_spawn(async move {
        let size = image.size(0);
        let width = size.width.0 as u32;
        let height = size.height.0 as u32;
        let mut rgba = image.as_bytes(0)?.to_vec();
        for pixel in rgba.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2); // GPUI stores straight-alpha BGRA.
        }
        #[cfg(target_os = "linux")]
        if native && set_linux_image(width, height, &rgba).is_ok() {
            return None;
        }
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(&rgba, width, height, image::ExtendedColorType::Rgba8)
            .ok()?;
        Some(Image::from_bytes(ImageFormat::Png, png))
    });
    cx.spawn(async move |cx| {
        if let Some(image) = task.await {
            cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_image(&image)));
        }
    })
    .detach();
}

// GPUI's Linux backends only advertise text to other applications. Keep the
// native clipboard owner alive to serve image/png requests after copying.
#[cfg(target_os = "linux")]
fn set_linux_image(width: u32, height: u32, rgba: &[u8]) -> Result<(), arboard::Error> {
    with_clipboard(|clipboard| {
        clipboard.set_image(arboard::ImageData {
            width: width as usize,
            height: height as usize,
            bytes: rgba.into(),
        })
    })
}
