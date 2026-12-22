//! Bundled icons for GPUI. Install with `.with_assets(ui::UiAssets)`.
use crate::Icon;
use gpui::{AssetSource, Result, SharedString};
use std::borrow::Cow;

pub struct UiAssets;

impl AssetSource for UiAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == "app/note.png" {
            return Ok(Some(Cow::Borrowed(include_bytes!(
                "../assets/app/note.png"
            ))));
        }
        Ok(Icon::ALL
            .iter()
            .find(|icon| icon.path() == path)
            .map(|icon| Cow::Borrowed(icon.bytes())))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(Icon::ALL
            .iter()
            .filter(|icon| icon.path().starts_with(path))
            .map(|icon| icon.path().into())
            .chain(
                "app/note.png"
                    .starts_with(path)
                    .then(|| "app/note.png".into()),
            )
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::UiAssets;
    use crate::Icon;
    use gpui::AssetSource;
    use std::collections::HashSet;

    #[test]
    fn all_icon_paths_resolve_to_embedded_svgs() {
        assert!(!Icon::ALL.is_empty());
        assert_eq!(UiAssets.list("icons/").unwrap().len(), Icon::ALL.len());
        let mut paths = HashSet::new();
        for icon in Icon::ALL {
            let path = icon.path();
            assert!(paths.insert(path), "duplicate icon path: {path}");
            let bytes = UiAssets.load(path).unwrap().unwrap();
            assert_eq!(&*bytes, icon.bytes());
            let svg = std::str::from_utf8(&bytes).unwrap();
            assert!(
                svg.starts_with("<svg ") && svg.trim_end().ends_with("</svg>"),
                "{path}"
            );
            // These compact icons intentionally use a 16-unit coordinate system.
            if matches!(
                icon,
                Icon::Note
                    | Icon::Download
                    | Icon::CaseSensitive
                    | Icon::WholeWord
                    | Icon::Regex
                    | Icon::Replace
                    | Icon::ReplaceNext
                    | Icon::ReplaceAll
                    | Icon::Copy
                    | Icon::PreviewCode
                    | Icon::Maximize
                    | Icon::PlusMinus
                    | Icon::SplitColumns
                    | Icon::SplitRows
                    | Icon::OutlineLeft
                    | Icon::OutlineRight
                    | Icon::Swap
                    | Icon::ArrowUp
                    | Icon::ArrowDown
                    | Icon::ArrowUpRight
                    | Icon::InsertLeft
                    | Icon::InsertRight
                    | Icon::InsertAbove
                    | Icon::InsertBelow
            ) {
                assert!(svg.contains("width=\"16\"") && svg.contains("height=\"16\""));
            } else if path.starts_with("icons/head_") {
                // Excalidraw's endpoint previews have a 2:1 viewport. Some
                // markers are filled and some are outlined; don't impose the
                // square Lucide icon contract on these upstream paths.
                for attribute in ["viewBox=\"0 0 40 20\"", "stroke=\"currentColor\""] {
                    assert!(svg.contains(attribute), "{path}: missing {attribute}");
                }
            } else if matches!(
                icon,
                Icon::ObjectAlignLeft
                    | Icon::ObjectAlignCenter
                    | Icon::ObjectAlignRight
                    | Icon::ObjectAlignTop
                    | Icon::ObjectAlignMiddle
                    | Icon::ObjectAlignBottom
                    | Icon::DistributeHorizontal
                    | Icon::DistributeVertical
            ) {
                // Preserve Excalidraw's native geometry rather than Lucide's.
                for attribute in [
                    "width=\"20\"",
                    "height=\"20\"",
                    "viewBox=\"0 0 20 20\"",
                    "fill=\"none\"",
                    "stroke=\"currentColor\"",
                    "stroke-width=\"1.25\"",
                    "stroke-linecap=\"round\"",
                    "stroke-linejoin=\"round\"",
                ] {
                    assert!(svg.contains(attribute), "{path}: missing {attribute}");
                }
            } else {
                for attribute in [
                    "width=\"24\"",
                    "height=\"24\"",
                    "viewBox=\"0 0 24 24\"",
                    "fill=\"none\"",
                    "stroke=\"currentColor\"",
                    "stroke-width=\"2\"",
                    "stroke-linecap=\"round\"",
                    "stroke-linejoin=\"round\"",
                ] {
                    assert!(svg.contains(attribute), "{path}: missing {attribute}");
                }
            }
        }
        assert!(UiAssets.load("icons/missing.svg").unwrap().is_none());
    }

    #[test]
    fn listing_filters_paths_without_falling_back_to_disk() {
        assert_eq!(UiAssets.list("").unwrap().len(), Icon::ALL.len() + 1);
        assert!(UiAssets.load("app/note.png").unwrap().is_some());
        assert_eq!(UiAssets.list("icons/replace").unwrap().len(), 3);
        assert!(UiAssets.list("unknown/").unwrap().is_empty());
        assert!(UiAssets.load("../Cargo.toml").unwrap().is_none());
    }
}
