use super::*;

impl DrawingEditor {
    pub(crate) fn edit_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editable() || self.selected.len() != 1 {
            return;
        }
        self.finish_text(window, cx);
        if self.text.is_some() {
            return;
        }
        self.cancel_gesture();
        let Some(element) = self
            .scene()
            .elements
            .iter()
            .find(|e| self.selected.contains(&e.id))
        else {
            return;
        };
        let (id, value) = (
            element.id.clone(),
            element.attributes.link.clone().unwrap_or_default(),
        );
        let mode = if matches!(element.kind, ElementKind::Embeddable) {
            property_input::InputMode::Embed
        } else {
            property_input::InputMode::Url
        };
        self.crop_edit = None;
        self.popup = Some(Popup::Link(id));
        self.property_input
            .update(cx, |input, cx| input.reset(mode, &value, window, cx));
        cx.notify();
    }

    pub(crate) fn set_link(&mut self, id: &str, value: &str, cx: &mut Context<Self>) {
        if !self.editable() {
            return;
        }
        let mut scene = self.document.scene().clone();
        if let Some(element) = scene.elements.iter_mut().find(|e| e.id == id) {
            element.attributes.link = (!value.is_empty()).then(|| value.to_owned());
            self.commit(scene, cx);
        }
    }

    pub(crate) fn open_link(&self, cx: &mut App) {
        if self.selected.len() != 1 {
            return;
        }
        if let Some(element) = self
            .scene()
            .elements
            .iter()
            .find(|e| self.selected.contains(&e.id))
            && let Some(link) = element.attributes.link.as_deref()
        {
            if matches!(element.kind, ElementKind::Embeddable) {
                if let Ok(url) = drawing::links::web_url(link) {
                    cx.open_url(url.as_str());
                }
            } else if drawing::links::validate(link).is_ok() {
                cx.open_url(link);
            }
        }
    }
}
