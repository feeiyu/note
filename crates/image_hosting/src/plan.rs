//! Snapshot-only work. No GPUI state, global settings or document commands.
use super::{ImageAction, ImageUploader};
use i18n::Message;
use language::ImageReference;
use media::ImageSource;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

pub(super) struct Plan {
    pub groups: Vec<(ImageSource, Vec<ImageReference>)>,
    pub failures: Vec<Message>,
}

#[derive(Default)]
pub(super) struct Outcome {
    pub changes: Vec<(ImageReference, String)>,
    pub failures: Vec<Message>,
    pub completed: usize,
}

fn canonical(path: &Path) -> Result<PathBuf, Message> {
    path.canonicalize().map_err(|error| {
        let message = match error.kind() {
            std::io::ErrorKind::NotFound => Message::new("media.not_found"),
            std::io::ErrorKind::PermissionDenied => Message::new("media.permission"),
            _ => Message::new("media.read_failed").arg("error", error.to_string()),
        };
        message.arg("path", i18n::display_path(path))
    })
}

impl Plan {
    pub fn scan(text: &str, document: Option<&Path>, action: ImageAction) -> Self {
        let mut plan = Self {
            groups: Vec::new(),
            failures: Vec::new(),
        };
        let mut indices = HashMap::new();
        for image in language::image_references(text) {
            if let ImageAction::Upload(start) | ImageAction::Download(start) = action
                && image.bytes.start != start
            {
                continue;
            }
            if super::is_drawing(&image.destination) {
                continue;
            }
            let source =
                ImageSource::resolve(&image.destination, document).and_then(
                    |source| match source {
                        ImageSource::Local(path) if !action.download() => {
                            canonical(&path).map(ImageSource::Local)
                        }
                        _ => Ok(source),
                    },
                );
            let source = match source {
                Ok(source) => source,
                Err(error) => {
                    plan.failures.push(error);
                    continue;
                }
            };
            if action != ImageAction::Check
                && matches!(source, ImageSource::Remote(_)) != action.download()
            {
                continue;
            }
            let index = *indices.entry(source.clone()).or_insert_with(|| {
                plan.groups.push((source, Vec::new()));
                plan.groups.len() - 1
            });
            plan.groups[index].1.push(image);
        }
        plan
    }

    pub fn inventory(&self) -> String {
        self.groups
            .iter()
            .map(|(source, _)| match source {
                ImageSource::Local(path) => i18n::display_path(path).escape_debug().to_string(),
                ImageSource::Remote(url) => url.origin().ascii_serialization(),
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn run(
        self,
        action: ImageAction,
        uploader: Option<&dyn ImageUploader>,
        document: Option<&Path>,
        directory: &Path,
    ) -> Outcome {
        let mut result = Outcome {
            failures: self.failures,
            ..Default::default()
        };
        for (source, uses) in self.groups {
            let transfer = || -> Result<Option<String>, Message> {
                match &source {
                    ImageSource::Local(path) => {
                        // The user approved this resolved path, not an arbitrary
                        // target a symlink might point to after confirmation.
                        if canonical(path)? != *path {
                            return Err(Message::new("hosting.changed"));
                        }
                        if action == ImageAction::Check {
                            media::load_image_pixels(path)?;
                            return Ok(None);
                        }
                        let bytes = media::read_image_file(path)?;
                        let url = uploader
                            .ok_or_else(|| Message::new("hosting.disabled"))?
                            .upload(&bytes)?;
                        Ok(Some(url.to_string()))
                    }
                    ImageSource::Remote(url) => {
                        let bytes = media::download_image(url)
                            .map_err(|_| Message::new("hosting.download_failed"))?;
                        if action == ImageAction::Check {
                            media::image_extension(&bytes)?;
                            return Ok(None);
                        }
                        let file = media::prepare_attachment(
                            document.ok_or_else(|| Message::new("paste.save_first"))?,
                            directory,
                            chrono::Local::now().naive_local(),
                            &bytes,
                        )?;
                        let path = directory.join(file.path().file_name().unwrap());
                        let path = path
                            .to_str()
                            .ok_or_else(|| Message::new("paste.invalid_path"))?;
                        #[cfg(windows)]
                        let path = &path.replace('\\', "/");
                        file.commit().map_err(|error| {
                            Message::new("paste.keep_failed").arg("error", error)
                        })?;
                        Ok(Some(path.to_owned()))
                    }
                }
            };
            match transfer() {
                Ok(destination) => {
                    result.completed += 1;
                    if let Some(destination) = destination {
                        result.changes.extend(uses.into_iter().map(|image| {
                            let md = image.replacement(&destination, action.publish());
                            (image, md)
                        }));
                    }
                }
                Err(error) => {
                    let name = match &source {
                        ImageSource::Local(path) => i18n::display_path(path),
                        ImageSource::Remote(url) => url.origin().ascii_serialization(),
                    };
                    result.failures.push(
                        Message::new("hosting.failure")
                            .arg("name", name)
                            .arg("error", error),
                    );
                }
            }
        }
        result.changes.sort_by_key(|(image, _)| image.bytes.start);
        result
    }

    /// An attachment can be shared by other notes or needed by undo, even
    /// when absent from this snapshot. Only offer a review list, never unlink.
    pub fn unused(&self, document: &Path, directory: &Path) -> Result<Vec<PathBuf>, Message> {
        let root = document
            .parent()
            .ok_or_else(|| Message::new("media.no_parent"))?
            .join(directory);
        let mut paths = Vec::new();
        for item in std::fs::read_dir(root)
            .map_err(|_| Message::new("media.assets_directory"))?
            .flatten()
        {
            let path = item.path();
            if item.file_type().is_ok_and(|kind| kind.is_file())
                && media::is_image_path(&path)
                && let Ok(path) = path.canonicalize()
                && !self
                    .groups
                    .iter()
                    .any(|(source, _)| matches!(source, ImageSource::Local(used) if *used == path))
            {
                paths.push(path);
            }
        }
        paths.sort();
        Ok(paths)
    }
}

impl Outcome {
    pub fn published(&self, snapshot: &text::Snapshot) -> String {
        let mut text = String::with_capacity(snapshot.rope.len_bytes());
        let mut from = 0;
        for (image, replacement) in &self.changes {
            text.extend(snapshot.rope.byte_slice(from..image.bytes.start).chunks());
            text.push_str(replacement);
            from = image.bytes.end;
        }
        text.extend(snapshot.rope.byte_slice(from..).chunks());
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Mock(AtomicUsize);
    impl ImageUploader for Mock {
        fn name(&self) -> &str {
            "mock"
        }
        fn send_image(&self, _: &[u8], _: &str) -> Result<String, Message> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok("https://img.example.org/a.png".into())
        }
    }

    #[test]
    fn publish_deduplicates_resolved_paths_preserving_links_and_local_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        let file = dir.path().join("a.png");
        std::fs::write(&file, crate::test_image()).unwrap();
        let text = "![图](a.png)\r\n\r\n![same][img]\r\n\r\n[img]: ./a.png\r\n\r\n[link][img]\r\n\r\n`![code](missing)`\r\n\r\n![remote](https://example.org/k)\r\n";
        let snapshot = text::Snapshot {
            rope: text::Rope::from_str(text),
            revision: 0,
        };
        let action = ImageAction::CopyPublished;
        let plan = Plan::scan(text, Some(&path), action);
        assert_eq!(plan.groups.len(), 1);
        let provider = Mock(AtomicUsize::new(0));
        let outcome = plan.run(action, Some(&provider), Some(&path), dir.path());
        assert!(outcome.failures.is_empty());
        assert_eq!(provider.0.load(Ordering::SeqCst), 1);
        let published = outcome.published(&snapshot);
        assert_eq!(
            published,
            text.replace("(a.png)", "(https://img.example.org/a.png)")
                .replace("![same][img]", "![same](https://img.example.org/a.png)")
        );
        assert_eq!(snapshot.rope, text);
        assert!(file.is_file());
    }

    #[test]
    fn partial_failure_preserves_failed_uses_and_lists_external_files() {
        let dir = tempfile::tempdir().unwrap();
        let notes = dir.path().join("notes");
        std::fs::create_dir(&notes).unwrap();
        let outside = dir.path().join("external.png");
        std::fs::write(&outside, crate::test_image()).unwrap();
        std::fs::write(notes.join("invalid.png"), b"invalid").unwrap();
        let document = notes.join("note.md");
        let text = "![ok](../external.png)\n![missing](gone.png)\n![bad](invalid.png)";
        let plan = Plan::scan(text, Some(&document), ImageAction::UploadAll);
        assert!(plan.inventory().contains("external.png"));
        let provider = Mock(AtomicUsize::new(0));
        let outcome = plan.run(
            ImageAction::UploadAll,
            Some(&provider),
            Some(&document),
            &notes,
        );
        assert_eq!(provider.0.load(Ordering::SeqCst), 1);
        assert_eq!(outcome.failures.len(), 2);
        assert_eq!(outcome.changes.len(), 1);
        assert_eq!(outcome.changes[0].0.destination, "../external.png");
    }

    #[test]
    fn download_preserves_bytes_and_rewrites_only_selected_reference() {
        use std::{
            io::{Read, Write},
            net::TcpListener,
        };
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/image", server.local_addr().unwrap());
        let thread = std::thread::spawn(move || {
            let (mut client, _) = server.accept().unwrap();
            let mut request = [0; 1024];
            assert!(client.read(&mut request).unwrap() > 0);
            let image = crate::test_image();
            write!(
                client,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                image.len()
            )
            .unwrap();
            client.write_all(&image).unwrap();
        });
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        let action = ImageAction::Download(0);
        let text = format!("![a]({url})\n![b]({url})");
        let plan = Plan::scan(&text, Some(&path), action);
        let outcome = plan.run(action, None, Some(&path), Path::new("./my assets"));
        assert_eq!(outcome.changes.len(), 1, "{:?}", outcome.failures);
        let embed = language::ImageEmbed::from_line(&outcome.changes[0].1).unwrap();
        assert_eq!(
            std::fs::read(dir.path().join(embed.destination)).unwrap(),
            crate::test_image()
        );
        thread.join().unwrap();
    }
}
