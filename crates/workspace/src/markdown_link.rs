use super::*;
use std::{fs, io, path::Path};

impl Workspace {
    pub(super) fn follow_markdown_link(
        &mut self,
        path: PathBuf,
        heading: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = workspace::canonical_path(path);
        if DocumentKind::for_path(&path) != DocumentKind::Markdown {
            link_error(&path, i18n::t!("files.link_not_markdown"), window, cx);
            return;
        }
        match path.metadata() {
            Ok(meta) if meta.is_file() => self.open_link_tab(path, heading, true, window, cx),
            Ok(_) => link_error(&path, i18n::t!("files.not_file"), window, cx),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                // A tab can still hold the user's edits after its backing file was removed.
                if self
                    .tabs
                    .iter()
                    .any(|tab| tab.editor.read(cx).path() == Some(&path))
                {
                    self.open_link_tab(path, heading, false, window, cx);
                    return;
                }
                let answer = window.prompt(
                    PromptLevel::Info,
                    i18n::t!("files.link_create"),
                    Some(&i18n::display_path(&path)),
                    &[i18n::t!("common.cancel"), i18n::t!("files.new_file")],
                    cx,
                );
                cx.spawn_in(window, async move |workspace, cx| {
                    if !matches!(answer.await, Ok(1)) {
                        return;
                    }
                    let target = path.clone();
                    let result = cx
                        .background_executor()
                        .spawn(async move {
                            if let Some(parent) = target.parent() {
                                fs::create_dir_all(parent)?;
                            }
                            // Another process may have created it since the prompt. Never truncate.
                            fs::File::create_new(target).map(drop)
                        })
                        .await;
                    workspace
                        .update_in(cx, |workspace, window, cx| match result {
                            Ok(()) => workspace.open_path(path, window, cx),
                            Err(error) => link_error(&path, &error.to_string(), window, cx),
                        })
                        .ok();
                })
                .detach();
            }
            Err(error) => link_error(&path, &error.to_string(), window, cx),
        }
    }

    fn open_link_tab(
        &mut self,
        path: PathBuf,
        heading: Option<String>,
        regular_file: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let previous = self.active;
        self.open_file_tab(path, regular_file, window, cx);
        if let Some(heading) = heading
            && let Some(editor) = self.active_menu_document().and_then(DocumentView::text)
        {
            editor.update(cx, |editor, cx| {
                editor.reveal_link_heading(heading, self.active == previous, cx)
            });
        }
    }
}

fn link_error(path: &Path, error: &str, window: &mut Window, cx: &mut App) {
    let detail = format!("{}\n{error}", i18n::display_path(path));
    drop(window.prompt(
        PromptLevel::Warning,
        i18n::t!("files.open_failed"),
        Some(&detail),
        &[i18n::t!("common.ok")],
        cx,
    ));
}
