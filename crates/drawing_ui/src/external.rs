//! Disk arbitration is separate from undo history. A watch event never authorizes
//! overwriting an edited scene; save checks the last acknowledged disk bytes.
use super::*;
use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct DiskUpdate {
    bytes: Option<Arc<Vec<u8>>>,
    loaded: Result<Option<Arc<drawing::file_format::Loaded>>, String>,
}

#[derive(Default)]
pub(crate) struct External {
    pub baseline: Option<Arc<Vec<u8>>>,
    pub pending: Option<DiskUpdate>,
    pub generation: u64,
    reading: bool,
    requested: bool,
    prompting: bool,
}

/// Read bytes first. Unchanged (even invalid) baselines need no scene decoding.
fn read_update(path: &Path, baseline: Option<&[u8]>) -> Result<Option<DiskUpdate>, drawing::Error> {
    let bytes = drawing::persistence::disk_bytes(path, Limits::default())?.map(Arc::new);
    if bytes.as_deref().map(Vec::as_slice) == baseline {
        return Ok(None);
    }
    let loaded = bytes
        .as_ref()
        .map(|bytes| {
            drawing::file_format::decode_shared(path, bytes.clone(), Limits::default())
                .map(Arc::new)
        })
        .transpose()
        .map_err(|e| e.to_string());
    Ok(Some(DiskUpdate { bytes, loaded }))
}

impl DrawingEditor {
    pub fn retry_open(&mut self, cx: &mut Context<Self>) {
        if self.load_failed {
            self.refresh_from_disk(cx);
        }
    }

    pub(crate) fn refresh_pending_disk_read(&mut self, cx: &mut Context<Self>) {
        if self.external.requested {
            self.refresh_from_disk(cx);
        }
    }

    pub fn begin_external_prompt(&mut self) -> bool {
        if self.external.prompting || self.external.pending.is_none() {
            return false;
        }
        self.external.prompting = true;
        true
    }

    pub fn refresh_from_disk(&mut self, cx: &mut Context<Self>) {
        self.external.requested = true;
        if self.is_busy() || self.external.reading {
            return;
        }
        let Some(path) = self.path.clone() else {
            return;
        };
        self.external.requested = false;
        self.external.reading = true;
        let generation = self.external.generation;
        let baseline = self.external.baseline.clone();
        let expected_baseline = baseline.clone();
        let target = path.clone();
        let task = cx.background_spawn(async move {
            read_update(&target, baseline.as_deref().map(Vec::as_slice))
        });
        cx.spawn(async move |entity, cx| {
            let result = task.await;
            entity
                .update(cx, |this, cx| {
                    this.external.reading = false;
                    if generation == this.external.generation
                        && this.path.as_ref() == Some(&path)
                        && this.external.baseline == expected_baseline
                        && !this.is_busy()
                    {
                        match result {
                            Ok(Some(update)) => this.accept_disk(update, cx),
                            Ok(None) => this.external.pending = None,
                            Err(error) => this.error = Some(error.to_string()),
                        }
                    } else {
                        this.external.requested = true;
                    }
                    if this.external.requested {
                        this.refresh_from_disk(cx);
                    }
                    cx.notify();
                })
                .ok();
        })
        .detach();
    }

    fn accept_disk(&mut self, update: DiskUpdate, cx: &mut Context<Self>) {
        let bytes = &update.bytes;
        if self
            .external
            .pending
            .as_ref()
            .is_some_and(|pending| &pending.bytes == bytes)
        {
            return;
        }
        if !self.is_dirty() && bytes.is_none() {
            self.external.baseline = None;
            self.document.mark_dirty();
            self.error = Some(i18n::t!("drawing.deleted").into());
            return;
        }
        if !self.is_dirty() && bytes.is_some() {
            match &update.loaded {
                Ok(Some(loaded)) => {
                    self.cancel_gesture();
                    self.text = None;
                    self.document = Document::new(loaded.scene.clone());
                    self.container = loaded.container.clone();
                    self.external.baseline = bytes.clone();
                    self.external.pending = None;
                    self.set_selection(HashSet::new());
                    if std::mem::take(&mut self.load_failed) {
                        cx.emit(DrawingEvent::FileLoaded);
                    }
                    self.error = None;
                    return;
                }
                Err(error) => self.error = Some(error.to_string()),
                Ok(None) => unreachable!(),
            }
        }
        self.external.pending = Some(update);
        cx.emit(DrawingEvent::ExternalChange);
    }

    pub fn resolve_external_change(&mut self, reload: bool, cx: &mut Context<Self>) {
        self.external.prompting = false;
        let Some(update) = self.external.pending.clone() else {
            return;
        };
        if reload {
            if update.bytes.is_none() {
                self.error = Some(i18n::t!("drawing.deleted").into());
                cx.notify();
                return;
            }
            match &update.loaded {
                Ok(Some(loaded)) => {
                    self.cancel_gesture();
                    self.text = None;
                    match self.document.commit(loaded.scene.clone()) {
                        Ok(_) => {
                            self.document.mark_saved(&self.document.snapshot());
                            self.set_selection(HashSet::new());
                            if std::mem::take(&mut self.load_failed) {
                                cx.emit(DrawingEvent::FileLoaded);
                            }
                        }
                        Err(error) => {
                            self.error = Some(error.to_string());
                            cx.notify();
                            return;
                        }
                    }
                }
                Err(error) => {
                    self.error = Some(error.clone());
                    cx.notify();
                    return;
                }
                Ok(None) => unreachable!(),
            }
        } else {
            // Explicit keep-local authorizes a later save against this baseline,
            // not against arbitrary subsequent external changes.
            if let Err(error) = &update.loaded
                && self
                    .path
                    .as_deref()
                    .is_some_and(drawing::file_format::is_markdown)
            {
                // A corrupt note cannot supply a safe replacement container.
                self.error = Some(error.clone());
                cx.notify();
                return;
            }
            self.document.mark_dirty();
        }
        if let Ok(Some(loaded)) = update.loaded {
            // Keep local drawing edits, but adopt the acknowledged note body.
            self.container = loaded.container.clone();
        }
        self.external.baseline = update.bytes;
        self.external.pending = None;
        self.error = None;
        self.refresh_from_disk(cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::read_update;

    #[test]
    fn unchanged_bytes_skip_decoding_and_changed_invalid_bytes_are_retained() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("drawing.excalidraw.md");
        let invalid = b"not an Excalidraw scene";
        std::fs::write(&path, invalid).unwrap();
        assert!(read_update(&path, Some(invalid)).unwrap().is_none());
        let update = read_update(&path, Some(b"previous")).unwrap().unwrap();
        assert!(update.loaded.is_err());
        assert_eq!(update.bytes.unwrap().as_slice(), invalid);
        std::fs::remove_file(&path).unwrap();
        let deleted = read_update(&path, Some(invalid)).unwrap().unwrap();
        assert!(deleted.bytes.is_none());
        assert!(deleted.loaded.unwrap().is_none());
        assert!(read_update(&path, None).unwrap().is_none());
    }
}
