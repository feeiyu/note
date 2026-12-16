use super::*;
use std::path::Path;

impl Workspace {
    pub(super) fn export_pdf(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.active_menu_document().and_then(DocumentView::text) else {
            return;
        };
        let editor = editor.read(cx);
        let Some(snapshot) = editor.markdown_snapshot() else {
            return;
        };
        if self.exporting_pdf {
            return;
        }
        // Capture the document and font choices before the dialog opens.
        let typography = settings::get(cx).typography.clone();
        let document = editor.path().map(Path::to_owned);
        let parent = document
            .as_deref()
            .and_then(Path::parent)
            .unwrap_or(Path::new("."));
        let filename = PathBuf::from(editor.display_name()).with_extension("pdf");
        let dialog = cx.prompt_for_new_path(parent, filename.to_str());
        self.exporting_pdf = true;
        cx.notify();
        cx.spawn_in(window, async move |workspace, cx| {
            let result = match dialog.await {
                Ok(Ok(Some(path))) => {
                    cx.background_executor()
                        .spawn(async move {
                            pdf_export::write(&snapshot, document.as_deref(), &path, &typography)
                                .map(Some)
                        })
                        .await
                }
                Ok(Ok(None)) => Ok(None),
                error => Err(i18n::Message::new("status.save_dialog_failed")
                    .arg("error", format!("{error:?}"))),
            };
            workspace
                .update_in(cx, |workspace, window, cx| {
                    workspace.exporting_pdf = false;
                    cx.notify();
                    let (level, title, detail) = match result {
                        Ok(None) => return,
                        Ok(Some(path)) => (
                            PromptLevel::Info,
                            i18n::t!("pdf.exported"),
                            i18n::display_path(path),
                        ),
                        Err(error) => (
                            PromptLevel::Warning,
                            i18n::t!("pdf.failed"),
                            error.to_string(),
                        ),
                    };
                    drop(window.prompt(level, title, Some(&detail), &[i18n::t!("common.ok")], cx));
                })
                .ok();
        })
        .detach();
    }
}
