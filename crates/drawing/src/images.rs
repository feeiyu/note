//! Self-contained raster resources. Never resolve paths or network URLs.
use crate::{Error, Limits, Scene};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::{borrow::Cow, io::Cursor};

/// Change the visible rectangle in the image's local axes without resampling
/// its resource. Delta is measured from the gesture's initial pointer.
pub fn crop(element: &mut crate::Element, natural: [f64; 2], direction: [f64; 2], delta: [f64; 2]) {
    let crate::ElementKind::Image(image) = &element.kind else {
        return;
    };
    let old = image.crop.clone().unwrap_or(crate::ImageCrop {
        x: 0.,
        y: 0.,
        width: natural[0],
        height: natural[1],
        natural_width: natural[0],
        natural_height: natural[1],
    });
    let g = &element.geometry;
    let ratios = [g.width / old.width, g.height / old.height];
    let sizes = [g.width, g.height];
    let starts = [old.x, old.y];
    let spans = [old.width, old.height];
    let full = [old.natural_width, old.natural_height];
    let mut edges = [[0., sizes[0]], [0., sizes[1]]];
    for axis in 0..2 {
        let before = if image.scale[axis] > 0. {
            starts[axis]
        } else {
            full[axis] - starts[axis] - spans[axis]
        };
        let min = -before * ratios[axis];
        let max = (full[axis] - before) * ratios[axis];
        let minimum = ratios[axis].min(sizes[axis]);
        if direction[axis] < 0. {
            edges[axis][0] = delta[axis].clamp(min, sizes[axis] - minimum);
        } else if direction[axis] > 0. {
            edges[axis][1] = (sizes[axis] + delta[axis]).clamp(minimum, max);
        }
    }
    let width = edges[0][1] - edges[0][0];
    let height = edges[1][1] - edges[1][0];
    let mut origin = [0.; 2];
    for axis in 0..2 {
        origin[axis] = starts[axis]
            + if image.scale[axis] > 0. {
                edges[axis][0] / ratios[axis]
            } else {
                spans[axis] - edges[axis][1] / ratios[axis]
            };
    }
    let center = crate::geometry::center(element);
    let new_center = crate::geometry::rotate_point(
        [
            g.x + edges[0][0] + width / 2.,
            g.y + edges[1][0] + height / 2.,
        ],
        center,
        element.angle,
    );
    element.geometry = crate::Geometry {
        x: new_center[0] - width / 2.,
        y: new_center[1] - height / 2.,
        width,
        height,
    };
    if let crate::ElementKind::Image(image) = &mut element.kind {
        image.crop = Some(crate::ImageCrop {
            x: origin[0].max(0.),
            y: origin[1].max(0.),
            width: width / ratios[0],
            height: height / ratios[1],
            natural_width: old.natural_width,
            natural_height: old.natural_height,
        });
    }
}

/// Pan source pixels inside the existing crop rectangle without moving it.
pub fn pan_crop(element: &mut crate::Element, delta: [f64; 2]) {
    let crate::ElementKind::Image(image) = &mut element.kind else {
        return;
    };
    let Some(crop) = &mut image.crop else { return };
    crop.x = (crop.x - delta[0] * crop.width / element.geometry.width * image.scale[0])
        .clamp(0., (crop.natural_width - crop.width).max(0.));
    crop.y = (crop.y - delta[1] * crop.height / element.geometry.height * image.scale[1])
        .clamp(0., (crop.natural_height - crop.height).max(0.));
}

/// Reveal the original image at the same scale, keeping visible pixels fixed.
pub fn uncrop(element: &mut crate::Element) {
    let crate::ElementKind::Image(image) = &element.kind else {
        return;
    };
    let Some(crop) = &image.crop else { return };
    let old = crop.clone();
    crop_full(element, &old);
}

fn crop_full(element: &mut crate::Element, crop: &crate::ImageCrop) {
    let crate::ElementKind::Image(image) = &element.kind else {
        return;
    };
    let g = &element.geometry;
    let width = g.width / crop.width * crop.natural_width;
    let height = g.height / crop.height * crop.natural_height;
    let x = if image.scale[0] > 0. {
        crop.x
    } else {
        crop.natural_width - crop.x - crop.width
    };
    let y = if image.scale[1] > 0. {
        crop.y
    } else {
        crop.natural_height - crop.y - crop.height
    };
    let center = crate::geometry::rotate_point(
        [
            g.x - x * g.width / crop.width + width / 2.,
            g.y - y * g.height / crop.height + height / 2.,
        ],
        crate::geometry::center(element),
        element.angle,
    );
    element.geometry = crate::Geometry {
        x: center[0] - width / 2.,
        y: center[1] - height / 2.,
        width,
        height,
    };
    if let crate::ElementKind::Image(image) = &mut element.kind {
        image.crop = None;
    }
}

/// Reflect selected image objects around their common scene-axis center.
pub fn flip(scene: &mut Scene, selected: &std::collections::HashSet<String>, vertical: bool) {
    let Some(bounds) =
        crate::geometry::union(scene.elements.iter().filter(|e| {
            selected.contains(&e.id) && matches!(e.kind, crate::ElementKind::Image(_))
        }))
    else {
        return;
    };
    let pivot = [bounds.x + bounds.width / 2., bounds.y + bounds.height / 2.];
    for element in &mut scene.elements {
        if !selected.contains(&element.id) {
            continue;
        }
        let center = crate::geometry::center(element);
        let crate::ElementKind::Image(image) = &mut element.kind else {
            continue;
        };
        let axis = usize::from(vertical);
        image.scale[axis] *= -1.;
        element.angle = (-element.angle).rem_euclid(std::f64::consts::TAU);
        if vertical {
            element.geometry.y += 2. * (pivot[1] - center[1]);
        } else {
            element.geometry.x += 2. * (pivot[0] - center[0]);
        }
    }
    crate::relations::sync(scene);
}

/// A checked encoded raster and its header metadata. Parsing is done once at
/// each untrusted input boundary; decoding and resource creation reuse it.
pub struct ImageData<'a> {
    bytes: Cow<'a, [u8]>,
    format: image::ImageFormat,
    dimensions: (u32, u32),
}

impl<'a> ImageData<'a> {
    pub fn parse(bytes: impl Into<Cow<'a, [u8]>>) -> Result<Self, Error> {
        let bytes = bytes.into();
        if bytes.len() > Limits::default().file_bytes {
            return Err(Error::limit("image bytes", Limits::default().file_bytes));
        }
        let reader = image::ImageReader::new(Cursor::new(bytes.as_ref()))
            .with_guessed_format()
            .map_err(|e| Error::invalid("image", e.to_string()))?;
        let format = reader
            .format()
            .ok_or_else(|| Error::invalid("image", "unknown format"))?;
        if !matches!(
            format,
            image::ImageFormat::Png
                | image::ImageFormat::Jpeg
                | image::ImageFormat::Gif
                | image::ImageFormat::WebP
        ) {
            return Err(Error::unsupported(
                "image",
                "expected PNG, JPEG, GIF or WebP",
            ));
        }
        let (width, height) = reader
            .into_dimensions()
            .map_err(|e| Error::invalid("image", e.to_string()))?;
        if width == 0
            || height == 0
            || width > 8192
            || height > 8192
            || u64::from(width) * u64::from(height) > 8_000_000
        {
            return Err(Error::limit("image pixels", 8_000_000));
        }
        Ok(Self {
            bytes,
            format,
            dimensions: (width, height),
        })
    }

    pub fn from_resource(resource: &serde_json::Value) -> Result<ImageData<'static>, Error> {
        let mime = resource["mimeType"].as_str().unwrap_or_default();
        if !matches!(
            mime,
            "image/png" | "image/jpeg" | "image/gif" | "image/webp"
        ) {
            return Err(Error::unsupported("files.mimeType", "raster images only"));
        }
        let url = resource["dataURL"].as_str().unwrap_or_default();
        if url.len() > Limits::default().file_bytes {
            return Err(Error::limit("image data URL", Limits::default().file_bytes));
        }
        let data = url
            .strip_prefix(&format!("data:{mime};base64,"))
            .ok_or_else(|| Error::invalid("files.dataURL", "expected embedded base64 image"))?;
        let bytes = STANDARD
            .decode(data)
            .map_err(|e| Error::invalid("files.dataURL", e.to_string()))?;
        let image = ImageData::parse(bytes)?;
        if image.format.to_mime_type() != mime {
            return Err(Error::invalid(
                "files.mimeType",
                "does not match image content",
            ));
        }
        Ok(image)
    }

    pub fn dimensions(&self) -> (u32, u32) {
        self.dimensions
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn decode(&self) -> Result<image::DynamicImage, Error> {
        let mut reader = image::ImageReader::with_format(Cursor::new(self.bytes()), self.format);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        limits.max_alloc = Some(64 * 1024 * 1024);
        reader.limits(limits);
        reader
            .decode()
            .map_err(|e| Error::invalid("image", e.to_string()))
    }

    pub fn resource(&self, id: &str) -> Result<serde_json::Value, Error> {
        // Header validation alone cannot reject a truncated pixel payload.
        self.decode()?;
        let mime = self.format.to_mime_type();
        Ok(serde_json::json!({
            "id": id, "mimeType": mime, "created": 0,
            "dataURL": format!("data:{mime};base64,{}", STANDARD.encode(self.bytes()))
        }))
    }
}

pub(crate) fn validate(scene: &Scene, limits: Limits) -> Result<(), Error> {
    let mut size = 0usize;
    let mut pixels = 0u64;
    let mut sizes = std::collections::HashMap::new();
    for (id, resource) in &scene.files {
        size = size.saturating_add(resource.to_string().len());
        if size > limits.file_bytes {
            return Err(Error::limit("image resources", limits.file_bytes));
        }
        if resource["id"].as_str() != Some(id) {
            return Err(Error::invalid("files.id", "resource ID must match its key"));
        }
        let (w, h) = ImageData::from_resource(resource)?.dimensions();
        sizes.insert(id, u64::from(w) * u64::from(h));
        pixels += u64::from(w) * u64::from(h);
        if pixels > 16_000_000 {
            return Err(Error::limit("total image pixels", 16_000_000));
        }
    }
    let mut rendered_pixels = 0u64;
    for element in &scene.elements {
        if let crate::ElementKind::Image(image) = &element.kind
            && !image
                .file_id
                .as_ref()
                .is_some_and(|id| scene.files.contains_key(id))
        {
            return Err(Error::invalid("fileId", "missing image resource"));
        }
        if let crate::ElementKind::Image(image) = &element.kind {
            rendered_pixels += sizes[image.file_id.as_ref().unwrap()];
            if rendered_pixels > 16_000_000 {
                return Err(Error::limit("rendered image pixels", 16_000_000));
            }
        }
    }
    Ok(())
}
