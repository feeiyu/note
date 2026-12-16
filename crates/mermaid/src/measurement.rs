//! Measure with the same font database and shaping engine as the final SVG.
use i18n::Message;
use merman::{
    OperationControl,
    svg::{
        DeterministicTextMeasurer, MeasurementProfileId, TextMeasurementPolicy,
        TextMeasurementProfile, TextMeasurementProfileIdentity, TextStyle,
    },
};
use quick_xml::escape::escape;
use resvg::usvg;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
};

// Per render. Wrapping can request many progressively longer candidate strings.
const MEASUREMENT_BUDGET: usize = 2 * 1024 * 1024;

struct Measurements {
    options: Arc<usvg::Options<'static>>,
    remaining: usize,
    widths: HashMap<String, f64>,
}

impl Measurements {
    fn width(&mut self, text: &str, style: &TextStyle) -> Result<f64, Message> {
        let family = style
            .font_family
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.options.font_family);
        let weight = style.font_weight.as_deref().unwrap_or("normal");
        let variant = style.font_style.as_deref().unwrap_or("normal");
        // A single unbroken decoration spans the text advance, including spaces
        // but not the extra pixel usvg adds to the bounds of zero-width glyphs.
        // The escaped probe also keys the cache by every font attribute.
        let probe = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg"><text xml:space="preserve" text-decoration="underline" font-family="{}" font-size="{}" font-weight="{}" font-style="{}">{}</text></svg>"#,
            escape(family),
            style.font_size,
            escape(weight),
            escape(variant),
            escape(text),
        );
        if let Some(width) = self.widths.get(&probe) {
            return Ok(*width);
        }
        let cost = probe.len() + text.len().saturating_mul(text.len()) / 4096;
        self.remaining = self
            .remaining
            .checked_sub(cost)
            .ok_or_else(|| Message::new("media.diagram_text_limit"))?;
        let tree = usvg::Tree::from_str(&probe, &self.options).map_err(|e| e.to_string())?;
        let width = match tree.root().children().first() {
            Some(usvg::Node::Text(node)) => node
                .layouted()
                .iter()
                .filter_map(|span| span.underline.as_ref())
                .map(|path| f64::from(path.bounding_box().width()))
                .sum(),
            _ => 0.,
        };
        self.widths.insert(probe, width);
        Ok(width)
    }
}

pub(super) fn policy(
    control: OperationControl,
    options: Arc<usvg::Options<'static>>,
) -> Result<(TextMeasurementPolicy, Arc<OnceLock<Message>>), String> {
    let cache = Mutex::new(Measurements {
        options,
        remaining: MEASUREMENT_BUDGET,
        widths: HashMap::new(),
    });
    let failure = Arc::new(OnceLock::new());
    let error = failure.clone();
    let measurer = DeterministicTextMeasurer::default().with_width_callback(move |text, style| {
        if control.is_cancelled() {
            return 0.;
        }
        let mut cache = cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.width(text, style).unwrap_or_else(|e| {
            // The width callback has no error channel. Abort the whole render
            // instead of returning a diagram laid out with missing labels.
            let _ = error.set(e);
            control.cancel();
            0.
        })
    });
    let id = MeasurementProfileId::new("note.usvg").map_err(|e| e.to_string())?;
    let identity = TextMeasurementProfileIdentity::new(id, "1").map_err(|e| e.to_string())?;
    let profile = TextMeasurementProfile::new(identity, measurer);
    Ok((TextMeasurementPolicy::uniform(profile), failure))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_uses_shaping_and_cache_is_bounded_and_style_sensitive() {
        let mut cache = Measurements {
            options: crate::svg_options(None),
            remaining: MEASUREMENT_BUDGET,
            widths: HashMap::new(),
        };
        let mut style = TextStyle::default();
        let wide = cache.width("WWW", &style).unwrap();
        assert!(wide > cache.width("iii", &style).unwrap());
        assert!(cache.width(" <&\" >", &style).unwrap() > 0.);
        assert_eq!(
            cache.width("M", &style).unwrap(),
            cache.width("M\u{200b}", &style).unwrap()
        );
        style.font_size *= 2.;
        assert!(cache.width("WWW", &style).unwrap() > wide * 1.9);
        cache.remaining = 0;
        assert!(cache.width("WWW", &style).is_ok());
        style.font_weight = Some("bold".into());
        assert!(cache.width("WWW", &style).is_err());
    }
}
