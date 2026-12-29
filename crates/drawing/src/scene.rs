use crate::Element;

/// The only content model, shared by full-model I/O and the native editor.
/// Array order is drawing/stacking order.
#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    pub source: String,
    /// Uninterpreted top-level metadata, not part of element clipboard payloads.
    pub extra_fields: serde_json::Map<String, serde_json::Value>,
    pub elements: Vec<Element>,
    pub settings: SceneSettings,
    /// Container resources are retained, never fetched or executed by the model.
    pub files: serde_json::Map<String, serde_json::Value>,
    pub extra_app_state: serde_json::Map<String, serde_json::Value>,
}

impl Default for Scene {
    fn default() -> Self {
        Self {
            source: "note".into(),
            extra_fields: Default::default(),
            elements: Vec::new(),
            settings: SceneSettings::default(),
            files: Default::default(),
            extra_app_state: Default::default(),
        }
    }
}

/// Settings understood by the native editor. Others live in extra_app_state.
/// Grid dimensions may be retained while the grid is disabled.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneSettings {
    pub background_color: String,
    pub grid_size: Option<u32>,
    pub grid_step: Option<u32>,
    pub grid_mode_enabled: Option<bool>,
}

impl Default for SceneSettings {
    fn default() -> Self {
        Self {
            background_color: "#ffffff".into(),
            grid_size: None,
            grid_step: None,
            grid_mode_enabled: None,
        }
    }
}
