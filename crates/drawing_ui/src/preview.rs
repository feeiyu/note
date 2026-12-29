//! Read-only native preview uses the editor's exact shape and text painters.
use super::*;
use std::{cell::RefCell, rc::Rc, sync::Arc};

#[derive(Clone)]
pub struct PreviewSource {
    scene: Arc<Scene>,
    bounds: Geometry,
    paint_cache: Rc<RefCell<render::Cache>>,
    images: images::Cache,
    markdown: markdown::Cache,
    path: Option<PathBuf>,
}

impl PreviewSource {
    pub fn new(scene: Arc<Scene>, path: Option<PathBuf>) -> Self {
        Self {
            bounds: scene_bounds(&scene),
            scene,
            paint_cache: Default::default(),
            images: Default::default(),
            markdown: Default::default(),
            path,
        }
    }

    /// Keep the painters' resource caches across edits to the same open scene.
    pub fn update_scene(&mut self, scene: Arc<Scene>) {
        if !Arc::ptr_eq(&self.scene, &scene) {
            self.bounds = scene_bounds(&scene);
            self.scene = scene;
        }
    }

    pub fn preview(&self) -> Preview {
        Preview {
            source: self.clone(),
            frame: None,
        }
    }

    /// A standalone read-only canvas can pan independently of the paint clip.
    pub fn fit(&self, bounds: Bounds<Pixels>) -> Viewport {
        let mut view = self.preview().placement(bounds).0;
        if view.zoom > 8. {
            view.zoom_at(bounds.center(), bounds, 1.);
        }
        view
    }

    pub fn paint_canvas(
        &self,
        bounds: Bounds<Pixels>,
        view: Viewport,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.preview().paint_view(bounds, view, bounds, window, cx);
    }

    pub fn frame_preview(&self, id: &str) -> Option<Preview> {
        let index = self
            .scene
            .elements
            .iter()
            .position(|e| e.id == id && e.is_frame())?;
        Some(Preview {
            source: self.clone(),
            frame: Some(index),
        })
    }
}

#[derive(Clone)]
pub struct Preview {
    source: PreviewSource,
    // Index into this immutable scene snapshot, not a second copy of frame geometry.
    frame: Option<usize>,
}

impl Preview {
    fn frame(&self) -> Option<&Element> {
        self.frame.map(|index| &self.source.scene.elements[index])
    }

    fn scene_area(&self) -> &Geometry {
        self.frame()
            .map_or(&self.source.bounds, |frame| &frame.geometry)
    }

    pub fn natural_size(&self) -> (u32, u32) {
        let area = self.scene_area();
        (
            area.width.ceil().max(1.) as u32,
            area.height.ceil().max(1.) as u32,
        )
    }

    fn placement(&self, bounds: Bounds<Pixels>) -> (Viewport, Bounds<Pixels>) {
        let area = self.scene_area();
        let zoom = (f64::from(f32::from(bounds.size.width)) / area.width)
            .min(f64::from(f32::from(bounds.size.height)) / area.height);
        let size = size(
            px((area.width * zoom) as f32),
            px((area.height * zoom) as f32),
        );
        let origin = bounds.center() - point(size.width / 2., size.height / 2.);
        let padding = origin - bounds.origin;
        let view = Viewport {
            zoom,
            offset: [
                f64::from(f32::from(padding.x)) - area.x * zoom,
                f64::from(f32::from(padding.y)) - area.y * zoom,
            ],
        };
        // A frame can be letterboxed with an explicit width and height.
        // Clip at the projected frame edges, not the outer layout rectangle.
        let clip = if self.frame.is_some() {
            Bounds::new(origin, size)
        } else {
            bounds
        };
        (view, clip)
    }

    pub fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let (view, clip) = self.placement(bounds);
        self.paint_view(bounds, view, clip, window, cx);
    }

    fn paint_view(
        &self,
        bounds: Bounds<Pixels>,
        view: Viewport,
        clip: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        render::register_fonts(cx);
        let source = &self.source;
        let frame_id = self.frame().map(|frame| frame.id.as_str());
        window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
            window.paint_quad(fill(
                clip,
                render::color(&source.scene.settings.background_color, 100),
            ));
            let painter =
                render::ScenePainter::new(&source.scene, source.path.as_deref(), view, bounds, cx);
            source.images.begin_frame(&source.scene, view, bounds, cx);
            let mut cache = source.paint_cache.borrow_mut();
            cache.overview.begin_frame();
            for element in source
                .scene
                .elements
                .iter()
                .filter(|e| frame_id.is_none_or(|id| e.frame_id() == Some(id)))
            {
                painter.paint(
                    element,
                    &source.images,
                    &source.markdown,
                    &mut cache,
                    window,
                    cx,
                );
            }
        });
    }
}

fn scene_bounds(scene: &Scene) -> Geometry {
    let mut bounds = drawing::geometry::union(scene.elements.iter()).unwrap_or(Geometry {
        x: 0.,
        y: 0.,
        width: 320.,
        height: 180.,
    });
    bounds.x -= 16.;
    bounds.y -= 16.;
    bounds.width += 32.;
    bounds.height += 32.;
    bounds
}

#[cfg(test)]
mod tests {
    use super::{Arc, Geometry, PreviewSource, Scene};
    use gpui::{Bounds, point, px, size};

    #[test]
    fn frame_clips_at_its_own_edges_when_letterboxed() {
        let mut source = PreviewSource::new(
            Arc::new(Scene {
                elements: vec![drawing::frames::new(
                    "frame".into(),
                    Geometry {
                        x: -50.,
                        y: 500.,
                        width: 100.,
                        height: 50.,
                    },
                )],
                ..Scene::default()
            }),
            None,
        );
        let preview = source.frame_preview("frame").unwrap();
        assert_eq!(preview.natural_size(), (100, 50));
        let bounds = Bounds::new(point(px(10.), px(20.)), size(px(200.), px(200.)));
        let (view, clip) = preview.placement(bounds);
        assert_eq!(
            clip,
            Bounds::new(point(px(10.), px(70.)), size(px(200.), px(100.)))
        );
        assert_eq!(view.to_screen([-50., 500.], bounds), clip.origin);
        assert_eq!(view.to_screen([50., 550.], bounds), clip.bottom_right());
        assert!(!clip.contains(&view.to_screen([0., 490.], bounds)));
        assert!(bounds.contains(&view.to_screen([0., 490.], bounds)));

        let mut updated = (*source.scene).clone();
        updated.elements[0].geometry.width = 140.;
        updated.elements.insert(
            0,
            drawing::frames::new("other".into(), updated.elements[0].geometry.clone()),
        );
        source.update_scene(Arc::new(updated));
        assert_eq!(
            source.frame_preview("frame").unwrap().natural_size(),
            (140, 50)
        );
        assert_eq!(preview.natural_size(), (100, 50));
    }
}
