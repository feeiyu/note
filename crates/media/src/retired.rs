use gpui::{App, RenderImage};
use std::{cell::RefCell, collections::HashSet, rc::Rc, sync::Arc};

/// One queue per host, shared by all media kinds and inspector images.
/// Collect only after obsolete painted rows/views have released their images.
/// Clones share this host-local queue; it is never global or sent to workers.
#[derive(Clone, Default)]
pub struct RetiredImages {
    images: Rc<RefCell<Vec<Arc<RenderImage>>>>,
}

impl RetiredImages {
    pub fn retire(&mut self, image: Arc<RenderImage>) {
        self.images.borrow_mut().push(image);
    }

    pub fn collect(&mut self, cx: &mut App) {
        let mut dropped = false;
        self.collect_with(|image| {
            cx.drop_image(image, None);
            dropped = true;
        });
        if dropped {
            // GPUI retains old scenes. Refresh before they can reuse a removed
            // atlas tile, particularly on the Blade backend.
            cx.refresh_windows();
        }
    }

    fn collect_with(&mut self, mut drop_image: impl FnMut(Arc<RenderImage>)) {
        // Do not retain a RefCell borrow while invoking GPUI callbacks.
        let mut images = std::mem::take(&mut *self.images.borrow_mut());
        let mut ids = HashSet::new();
        images.retain(|image| ids.insert(image.id));
        images.retain(|image| {
            if Arc::strong_count(image) > 1 {
                return true;
            }
            drop_image(image.clone());
            false
        });
        self.images.borrow_mut().extend(images);
    }
}

#[cfg(test)]
mod tests {
    use super::RetiredImages;
    use gpui::RenderImage;
    use std::sync::Arc;

    #[test]
    fn shared_images_are_deduplicated_and_wait_for_views() {
        let image = Arc::new(RenderImage::new(vec![image::Frame::new(
            image::RgbaImage::new(1, 1),
        )]));
        let mut queue = RetiredImages::default();
        let mut viewer_queue = queue.clone();
        queue.retire(image.clone());
        viewer_queue.retire(image.clone());
        queue.collect_with(|_| panic!("a painted row still owns the image"));
        assert_eq!(viewer_queue.images.borrow().len(), 1);
        drop(image);
        let mut dropped = 0;
        queue.collect_with(|_| dropped += 1);
        assert_eq!(dropped, 1);
        assert!(viewer_queue.images.borrow().is_empty());
        queue.collect_with(|_| panic!("already collected"));
    }
}
