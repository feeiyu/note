//! One local session, protected against concurrent app instances.
//! Each checkpoint replaces metadata and document rows in one SQLite transaction.
use editor::RecoverySnapshot;
use fs2::FileExt;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use text::Rope;

/// Loaded before window creation so geometry and documents use the same locked session.
pub struct Session {
    pub(super) loaded: Result<(Arc<Store>, Option<Snapshot>), i18n::Message>,
}

impl Session {
    pub fn load() -> Self {
        Self::load_from(
            path(),
            release_channel::CHANNEL == release_channel::Channel::Dev,
        )
    }

    #[cfg(test)]
    pub(super) fn at(path: Result<PathBuf, String>) -> Self {
        Self::load_from(path, false)
    }

    fn load_from(path: Result<PathBuf, String>, parallel: bool) -> Self {
        Self {
            loaded: path
                .map_err(i18n::Message::from)
                .and_then(|path| Store::open_session(path, parallel))
                .and_then(|store| store.load().map(|snapshot| (store, snapshot))),
        }
    }

    pub fn window_bounds(&self, cx: &gpui::App) -> Option<gpui::WindowBounds> {
        let (_, Some(snapshot)) = self.loaded.as_ref().ok()? else {
            return None;
        };
        let screens: Vec<_> = cx
            .displays()
            .iter()
            .map(|display| display.visible_bounds())
            .collect();
        snapshot.auxiliary.window.as_ref()?.restore(&screens)
    }
}

fn decode_panes<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<super::panes::Layout>, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).ok())
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Auxiliary {
    #[serde(default, deserialize_with = "decode_panes")]
    pub panes: Option<super::panes::Layout>,
    #[serde(default)]
    pub pinned_count: usize,
    pub window: Option<WindowState>,
    pub files: Vec<FileView>,
    #[serde(default)]
    pub docks: Option<super::docks::DockState>,
    /// Missing in older sessions: existing users do not need first-run setup.
    #[serde(default)]
    pub onboarding_completed: Option<bool>,
    #[serde(default)]
    pub recent_folders: Option<Vec<PathBuf>>,
    #[serde(default)]
    pub recent_files: Vec<PathBuf>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct FileView {
    pub path: PathBuf,
    pub cursor: usize,
    pub anchor: usize,
    pub source_mode: bool,
    #[serde(default)]
    pub scroll: Option<editor::ScrollPosition>,
}

impl FileView {
    pub fn capture(editor: &editor::Editor) -> Option<Self> {
        if editor.recovery_pending() {
            return None;
        }
        let (cursor, anchor, source_mode) = editor.recovery_view();
        Some(Self {
            path: editor.path()?.to_owned(),
            cursor,
            anchor,
            source_mode,
            scroll: Some(editor.recovery_scroll()),
        })
    }

    pub fn remember(files: &mut Vec<Self>, view: Self) {
        files.retain(|old| old.path != view.path);
        files.push(view);
        if files.len() > 1000 {
            files.remove(0);
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
enum WindowMode {
    Windowed,
    Maximized,
    Fullscreen,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct WindowState {
    bounds: [f32; 4],
    mode: WindowMode,
}

impl WindowState {
    pub fn capture(window: &gpui::Window) -> Self {
        Self::from_bounds(window.window_bounds())
    }

    fn from_bounds(bounds: gpui::WindowBounds) -> Self {
        use gpui::WindowBounds::*;
        let (mode, bounds) = match bounds {
            Windowed(b) => (WindowMode::Windowed, b),
            Maximized(b) => (WindowMode::Maximized, b),
            Fullscreen(b) => (WindowMode::Fullscreen, b),
        };
        Self {
            bounds: [
                bounds.origin.x.into(),
                bounds.origin.y.into(),
                bounds.size.width.into(),
                bounds.size.height.into(),
            ],
            mode,
        }
    }

    fn restore(&self, screens: &[gpui::Bounds<gpui::Pixels>]) -> Option<gpui::WindowBounds> {
        use gpui::{Bounds, WindowBounds, point, px, size};
        let [x, y, width, height] = self.bounds;
        if !self.bounds.iter().all(|n| n.is_finite()) || width <= 0. || height <= 0. {
            return None;
        }
        let screen = screens
            .iter()
            .find(|screen| {
                x < f32::from(screen.right())
                    && x + width > f32::from(screen.left())
                    && y < f32::from(screen.bottom())
                    && y + height > f32::from(screen.top())
            })
            .or_else(|| screens.first());
        // Wayland display discovery may not have completed when the application
        // startup callback creates its first window. An empty list is not proof
        // that the saved display disappeared: pass valid saved geometry through,
        // as Zed does, rather than silently reopening at the default size.
        let (x, y, width, height) = if let Some(screen) = screen {
            let width = width.max(480.).min(screen.size.width.into());
            let height = height.max(320.).min(screen.size.height.into());
            (
                x.clamp(screen.left().into(), f32::from(screen.right()) - width),
                y.clamp(screen.top().into(), f32::from(screen.bottom()) - height),
                width,
                height,
            )
        } else {
            (x, y, width.max(480.), height.max(320.))
        };
        let bounds = Bounds::new(point(px(x), px(y)), size(px(width), px(height)));
        Some(match self.mode {
            WindowMode::Windowed => WindowBounds::Windowed(bounds),
            WindowMode::Maximized => WindowBounds::Maximized(bounds),
            WindowMode::Fullscreen => WindowBounds::Fullscreen(bounds),
        })
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct Snapshot {
    pub roots: Vec<PathBuf>,
    pub active: usize,
    pub documents: Vec<DocumentSnapshot>,
    pub auxiliary: Auxiliary,
}

#[derive(Clone, PartialEq)]
pub(super) enum DocumentSnapshot {
    Text(RecoverySnapshot),
    Drawing(drawing_ui::RecoverySnapshot),
}

impl DocumentSnapshot {
    /// A clean path-only entry is reopened by suffix, with no image bytes or
    /// discarded draft written into the session database.
    pub fn file_reference(path: &Path, outline_folds: editor::OutlineFolds) -> Self {
        Self::Text(RecoverySnapshot {
            path: Some(path.to_owned()),
            name: String::new(),
            contents: None,
            baseline: None,
            comments: None,
            dirty: false,
            cursor: 0,
            anchor: 0,
            source_mode: false,
            scroll: None,
            outline_folds,
        })
    }
}

/// Version 4 stores a shared template by reference to the baseline. The
/// standalone variant also reads version 3's full-string container and retains
/// a note template after deletion or when it differs from the disk baseline.
#[derive(Default, Serialize, Deserialize)]
enum DrawingContainer {
    #[default]
    Json,
    JsonBaseline,
    JsonSource(String),
    Baseline,
    Obsidian(String),
}

impl DrawingContainer {
    fn capture(
        container: &drawing::file_format::Container,
        baseline: Option<&Arc<Vec<u8>>>,
    ) -> Result<Self, std::string::FromUtf8Error> {
        match container {
            drawing::file_format::Container::Json => Ok(Self::Json),
            drawing::file_format::Container::JsonSource(source)
                if baseline.is_some_and(|b| b == source) =>
            {
                Ok(Self::JsonBaseline)
            }
            drawing::file_format::Container::JsonSource(source) => {
                Ok(Self::JsonSource(String::from_utf8((**source).clone())?))
            }
            drawing::file_format::Container::Obsidian(source)
                if baseline.is_some_and(|b| b == source) =>
            {
                Ok(Self::Baseline)
            }
            drawing::file_format::Container::Obsidian(source) => {
                Ok(Self::Obsidian(String::from_utf8((**source).clone())?))
            }
        }
    }

    fn restore(
        self,
        baseline: Option<&Arc<Vec<u8>>>,
    ) -> Result<drawing::file_format::Container, Box<dyn std::error::Error>> {
        use drawing::file_format::Container;
        Ok(match self {
            Self::Json => Container::Json,
            Self::JsonBaseline => Container::JsonSource(
                baseline
                    .ok_or("drawing container references a missing baseline")?
                    .clone(),
            ),
            Self::JsonSource(source) => {
                let source = if let Some(baseline) = baseline
                    && baseline.as_slice() == source.as_bytes()
                {
                    baseline.clone()
                } else {
                    Arc::new(source.into_bytes())
                };
                Container::JsonSource(source)
            }
            Self::Baseline => Container::Obsidian(
                baseline
                    .ok_or("drawing container references a missing baseline")?
                    .clone(),
            ),
            Self::Obsidian(source) => {
                let source = if let Some(baseline) = baseline
                    && baseline.as_slice() == source.as_bytes()
                {
                    baseline.clone()
                } else {
                    Arc::new(source.into_bytes())
                };
                Container::Obsidian(source)
            }
        })
    }
}

#[derive(Serialize, Deserialize)]
struct Document {
    #[serde(default)]
    drawing: bool,
    #[serde(default)]
    viewport: Option<serde_json::Value>,
    #[serde(default)]
    drawing_baseline: Option<Vec<u8>>,
    #[serde(default)]
    drawing_container: DrawingContainer,
    path: Option<PathBuf>,
    name: String,
    contents: Option<String>,
    baseline: Option<String>,
    /// The sidecar for an untitled Markdown tab, checkpointed against `contents`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    comments: Option<String>,
    dirty: bool,
    cursor: usize,
    anchor: usize,
    source_mode: bool,
    #[serde(default)]
    scroll: Option<editor::ScrollPosition>,
    #[serde(default)]
    outline_folds: editor::OutlineFolds,
}

pub(super) struct Store {
    connection: Mutex<Connection>,
    _lock: File,
}

pub(super) fn path() -> Result<PathBuf, String> {
    Ok(data_directory()?.join("db/session.sqlite"))
}

pub fn data_directory() -> Result<PathBuf, String> {
    let base = if cfg!(target_os = "windows") {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|p| PathBuf::from(p).join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share")))
    }
    .ok_or(i18n::t!("session.no_directory"))?;
    Ok(base.join(release_channel::DIRECTORY))
}

impl Store {
    #[cfg(test)]
    pub fn open(path: PathBuf) -> Result<Arc<Self>, i18n::Message> {
        Self::open_session(path, false)
    }

    fn open_session(mut path: PathBuf, parallel: bool) -> Result<Arc<Self>, i18n::Message> {
        let parent = path
            .parent()
            .ok_or_else(|| i18n::Message::new("session.no_parent"))?;
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        // Dev can run multiple GUIs. Give each one a reusable recovery slot
        // without ever letting two writers share a snapshot.
        let mut slot = 1;
        let lock = loop {
            let lock = File::options()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(path.with_extension("lock"))
                .map_err(|e| e.to_string())?;
            match lock.try_lock_exclusive() {
                Ok(()) => break lock,
                Err(error)
                    if error.raw_os_error() == fs2::lock_contended_error().raw_os_error() =>
                {
                    if !parallel {
                        return Err(i18n::Message::new("session.locked"));
                    }
                    slot += 1;
                    path.set_file_name(format!("session-{slot}.sqlite"));
                }
                Err(error) => return Err(error.to_string().into()),
            }
        };
        let connection = Connection::open(&path).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
                .map_err(|e| e.to_string())?;
        }
        let version: i64 = connection
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if version > 5 {
            return Err(i18n::Message::new("session.newer"));
        }
        connection.execute_batch(
            "PRAGMA synchronous=FULL;
             BEGIN;
             CREATE TABLE IF NOT EXISTS session (id INTEGER PRIMARY KEY CHECK(id=1), roots TEXT NOT NULL, active INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS documents (position INTEGER PRIMARY KEY, json TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS session_auxiliary (id INTEGER PRIMARY KEY CHECK(id=1), json TEXT NOT NULL);
             PRAGMA user_version=5;
             COMMIT;"
        ).map_err(|e| e.to_string())?;
        Ok(Arc::new(Self {
            connection: Mutex::new(connection),
            _lock: lock,
        }))
    }

    pub fn load(&self) -> Result<Option<Snapshot>, i18n::Message> {
        self.load_inner().map_err(|e| e.to_string().into())
    }

    fn load_inner(&self) -> Result<Option<Snapshot>, Box<dyn std::error::Error>> {
        use rusqlite::OptionalExtension;
        let db = self.connection.lock().unwrap();
        let meta: Option<(String, usize)> = db
            .query_row("SELECT roots, active FROM session WHERE id=1", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        let Some((roots, active)) = meta else {
            return Ok(None);
        };
        let mut query = db.prepare("SELECT json FROM documents ORDER BY position")?;
        let mut documents = Vec::new();
        for json in query.query_map([], |r| r.get::<_, String>(0))? {
            let d: Document = serde_json::from_str(&json?)?;
            if d.comments.is_some() && (d.drawing || d.path.is_some() || d.contents.is_none()) {
                return Err("recovered comments require an untitled Markdown buffer".into());
            }
            if d.drawing {
                if d.dirty && d.contents.is_none() {
                    return Err("dirty drawing recovery has no contents".into());
                }
                let viewport = d
                    .viewport
                    .map(serde_json::from_value)
                    .transpose()?
                    .unwrap_or_default();
                let contents = d
                    .contents
                    .map(|s| {
                        drawing::excalidraw::decode(s.as_bytes(), drawing::Limits::default())
                            .map(Arc::new)
                    })
                    .transpose()?;
                let baseline = d.drawing_baseline.map(Arc::new);
                let container = d.drawing_container.restore(baseline.as_ref())?;
                documents.push(DocumentSnapshot::Drawing(drawing_ui::RecoverySnapshot {
                    path: d.path,
                    contents,
                    container,
                    baseline,
                    dirty: d.dirty,
                    viewport,
                }));
                continue;
            }
            let contents = d.contents.map(|s| Rope::from_str(&s));
            let comments = d
                .comments
                .as_ref()
                .zip(contents.as_ref())
                .map(|(data, rope)| editor::CommentSnapshot::decode(data, rope))
                .transpose()?;
            documents.push(DocumentSnapshot::Text(RecoverySnapshot {
                path: d.path,
                name: d.name,
                contents,
                baseline: d.baseline.map(|s| Rope::from_str(&s)),
                comments,
                dirty: d.dirty,
                cursor: d.cursor,
                anchor: d.anchor,
                source_mode: d.source_mode,
                scroll: d.scroll,
                outline_folds: d.outline_folds,
            }));
        }
        Ok(Some(Snapshot {
            roots: serde_json::from_str(&roots)?,
            active,
            documents,
            auxiliary: db
                .query_row("SELECT json FROM session_auxiliary WHERE id=1", [], |r| {
                    r.get::<_, String>(0)
                })
                .optional()?
                .map(|json| serde_json::from_str(&json))
                .transpose()?
                .unwrap_or_default(),
        }))
    }

    pub fn save(&self, snapshot: &Snapshot) -> Result<(), i18n::Message> {
        self.save_inner(snapshot).map_err(|e| e.to_string().into())
    }

    fn save_inner(&self, snapshot: &Snapshot) -> Result<(), Box<dyn std::error::Error>> {
        let mut db = self.connection.lock().unwrap();
        let tx = db.transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO session VALUES (1, ?1, ?2)",
            params![serde_json::to_string(&snapshot.roots)?, snapshot.active],
        )?;
        tx.execute("DELETE FROM documents", [])?;
        tx.execute(
            "INSERT OR REPLACE INTO session_auxiliary VALUES (1, ?1)",
            params![serde_json::to_string(&snapshot.auxiliary)?],
        )?;
        for (position, d) in snapshot.documents.iter().enumerate() {
            let document = match d {
                DocumentSnapshot::Text(d) => Document {
                    drawing: false,
                    viewport: None,
                    drawing_baseline: None,
                    drawing_container: Default::default(),
                    path: d.path.clone(),
                    name: d.name.clone(),
                    contents: d.contents.as_ref().map(ToString::to_string),
                    baseline: d.baseline.as_ref().map(ToString::to_string),
                    comments: d
                        .comments
                        .as_ref()
                        .map(|c| {
                            c.encode(d.contents.as_ref().ok_or_else(|| {
                                std::io::Error::other("missing untitled Markdown buffer")
                            })?)
                        })
                        .transpose()?,
                    dirty: d.dirty,
                    cursor: d.cursor,
                    anchor: d.anchor,
                    source_mode: d.source_mode,
                    scroll: d.scroll,
                    outline_folds: d.outline_folds.clone(),
                },
                DocumentSnapshot::Drawing(d) => {
                    let contents = d
                        .contents
                        .as_ref()
                        .map(|scene| {
                            drawing::excalidraw::encode(scene, drawing::Limits::default())
                                .map(|bytes| String::from_utf8(bytes).expect("JSON is UTF-8"))
                        })
                        .transpose()?;
                    let container = DrawingContainer::capture(&d.container, d.baseline.as_ref())?;
                    let baseline = d.baseline.as_ref().map(|bytes| (**bytes).clone());
                    Document {
                        drawing: true,
                        drawing_baseline: baseline,
                        drawing_container: container,
                        viewport: Some(serde_json::to_value(d.viewport)?),
                        path: d.path.clone(),
                        name: "Untitled.excalidraw".into(),
                        contents,
                        baseline: None,
                        comments: None,
                        dirty: d.dirty,
                        cursor: 0,
                        anchor: 0,
                        source_mode: false,
                        scroll: None,
                        outline_folds: Default::default(),
                    }
                }
            };
            let json = serde_json::to_string(&document)?;
            tx.execute(
                "INSERT INTO documents VALUES (?1, ?2)",
                params![position, json],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Snapshot {
        Snapshot {
            auxiliary: Auxiliary::default(),
            roots: vec![PathBuf::from("/notes")],
            active: 1,
            documents: vec![
                DocumentSnapshot::Text(RecoverySnapshot {
                    path: Some("/notes/a.md".into()),
                    name: "a.md".into(),
                    contents: Some(Rope::from_str("local 中文\r\n")),
                    baseline: Some(Rope::from_str("disk")),
                    comments: None,
                    dirty: true,
                    cursor: 3,
                    anchor: 1,
                    source_mode: true,
                    scroll: None,
                    outline_folds: serde_json::from_str(r#"[[["Chapter",0]]]"#).unwrap(),
                }),
                DocumentSnapshot::Text(RecoverySnapshot {
                    path: None,
                    name: "Untitled-2".into(),
                    contents: Some(Rope::from_str("draft")),
                    baseline: None,
                    comments: None,
                    dirty: true,
                    cursor: 0,
                    anchor: 0,
                    source_mode: false,
                    scroll: None,
                    outline_folds: Default::default(),
                }),
            ],
        }
    }

    #[test]
    fn round_trip_reopen_and_empty_session() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.sqlite");
        let store = Store::open(path.clone()).unwrap();
        assert!(store.load().unwrap().is_none());
        let snapshot = sample();
        store.save(&snapshot).unwrap();
        assert!(
            Store::open(path.clone()).is_err(),
            "second instance must not overwrite"
        );
        drop(store);
        let store = Store::open(path).unwrap();
        assert!(store.load().unwrap().unwrap() == snapshot);
        let empty = Snapshot {
            auxiliary: Auxiliary::default(),
            roots: vec![],
            active: 0,
            documents: vec![],
        };
        store.save(&empty).unwrap();
        assert!(store.load().unwrap().unwrap() == empty);
    }

    #[test]
    fn parallel_dev_sessions_keep_separate_recovery_snapshots() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.sqlite");
        let first = Store::open_session(path.clone(), true).unwrap();
        let second = Store::open_session(path.clone(), true).unwrap();
        second.save(&sample()).unwrap();
        assert!(first.load().unwrap().is_none());
        assert!(Store::open(path.clone()).is_err());
        drop(second);
        let restored = Store::open_session(path, true).unwrap();
        assert!(restored.load().unwrap().unwrap() == sample());
    }

    #[test]
    fn failed_checkpoint_rolls_back_metadata_and_documents() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("session.sqlite")).unwrap();
        let original = sample();
        store.save(&original).unwrap();
        store.connection.lock().unwrap().execute_batch(
            "CREATE TRIGGER fail_insert BEFORE INSERT ON documents BEGIN SELECT RAISE(ABORT, 'disk failure'); END;"
        ).unwrap();
        let mut changed = sample();
        changed.roots.clear();
        changed.documents.remove(0);
        assert!(store.save(&changed).is_err());
        assert!(store.load().unwrap().unwrap() == original);
    }

    #[test]
    fn mixed_drawing_recovery_round_trips_and_version_one_migrates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.sqlite");
        let store = Store::open(path.clone()).unwrap();
        let original = sample();
        store.save(&original).unwrap();
        store
            .connection
            .lock()
            .unwrap()
            .pragma_update(None, "user_version", 1)
            .unwrap();
        drop(store);
        let store = Store::open(path).unwrap();
        assert!(store.load().unwrap().unwrap() == original);
        let mut mixed = original;
        let mut drawing = drawing_ui::RecoverySnapshot {
            path: None,
            contents: Some(Arc::new(drawing::Scene::default())),
            container: drawing::file_format::Container::Obsidian(Arc::new(
                drawing::file_format::encode(
                    std::path::Path::new("recovered.excalidraw.md"),
                    &drawing::Scene::default(),
                    &drawing::file_format::Container::Json,
                    drawing::Limits::default(),
                )
                .unwrap(),
            )),
            // Even an externally corrupted non-UTF8 file may be acknowledged as
            // a baseline by keep-local; recovery must retain its exact bytes.
            baseline: Some(Arc::new(vec![0xff, 0xfe])),
            dirty: true,
            viewport: Default::default(),
        };
        drawing.viewport.zoom = 2.5;
        drawing.viewport.offset = [-25., 80.];
        mixed
            .documents
            .insert(1, DocumentSnapshot::Drawing(drawing));
        mixed.active = 1;
        store.save(&mixed).unwrap();
        assert!(store.load().unwrap().unwrap() == mixed);
    }

    #[test]
    fn drawing_checkpoint_does_not_apply_the_text_editor_limit_to_scene_plus_baseline() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("session.sqlite")).unwrap();
        let mut scene = drawing::Scene::default();
        scene
            .extra_fields
            .insert("extension".into(), "x".repeat(8 * 1024 * 1024).into());
        let source = Arc::new(drawing::excalidraw::encode(&scene, Default::default()).unwrap());
        scene.settings.grid_mode_enabled = Some(true);
        let mut snapshot = sample();
        snapshot.active = 0;
        snapshot.documents = vec![DocumentSnapshot::Drawing(drawing_ui::RecoverySnapshot {
            path: Some("large.excalidraw".into()),
            contents: Some(Arc::new(scene)),
            container: drawing::file_format::Container::JsonSource(source.clone()),
            baseline: Some(source),
            dirty: true,
            viewport: Default::default(),
        })];
        store.save(&snapshot).unwrap();
        assert!(store.load().unwrap().unwrap() == snapshot);
    }

    #[test]
    fn json_drawing_recovery_retains_shared_and_standalone_deletion_baselines() {
        use drawing::file_format::{self, Container};
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("session.sqlite")).unwrap();
        let mut value: serde_json::Value = serde_json::from_slice(include_bytes!(
            "../../../tests/fixtures/drawings/basic.excalidraw"
        ))
        .unwrap();
        value["elements"][0]["isDeleted"] = serde_json::json!(true);
        let source = Arc::new(serde_json::to_vec(&value).unwrap());
        let loaded = file_format::decode_shared(
            std::path::Path::new("scene.excalidraw"),
            source.clone(),
            drawing::Limits::default(),
        )
        .unwrap();
        for baseline in [Some(source.clone()), None] {
            let mut snapshot = sample();
            snapshot.active = 0;
            snapshot.documents = vec![DocumentSnapshot::Drawing(drawing_ui::RecoverySnapshot {
                path: Some("scene.excalidraw".into()),
                contents: Some(Arc::new(loaded.scene.clone())),
                container: loaded.container.clone(),
                baseline: baseline.clone(),
                dirty: true,
                viewport: Default::default(),
            })];
            store.save(&snapshot).unwrap();
            let restored = store.load().unwrap().unwrap();
            assert!(restored == snapshot);
            let DocumentSnapshot::Drawing(d) = &restored.documents[0] else {
                panic!()
            };
            let Container::JsonSource(source) = &d.container else {
                panic!()
            };
            if let Some(baseline) = &d.baseline {
                assert!(Arc::ptr_eq(source, baseline));
            }
            let saved = file_format::encode(
                std::path::Path::new("scene.excalidraw"),
                d.contents.as_ref().unwrap(),
                &d.container,
                drawing::Limits::default(),
            )
            .unwrap();
            let saved: serde_json::Value = serde_json::from_slice(&saved).unwrap();
            assert_eq!(saved["elements"][0], value["elements"][0]);
        }
    }

    #[test]
    fn drawing_checkpoint_deduplicates_sources_and_reads_version_three() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.sqlite");
        let store = Store::open(path.clone()).unwrap();
        let bytes = drawing::file_format::encode(
            std::path::Path::new("note.excalidraw.md"),
            &drawing::Scene::default(),
            &drawing::file_format::Container::Json,
            drawing::Limits::default(),
        )
        .unwrap();
        let mut snapshot = sample();
        snapshot.documents = vec![DocumentSnapshot::Drawing(drawing_ui::RecoverySnapshot {
            path: Some("note.excalidraw.md".into()),
            contents: Some(Arc::new(drawing::Scene::default())),
            container: drawing::file_format::Container::Obsidian(Arc::new(bytes.clone())),
            baseline: Some(Arc::new(bytes.clone())),
            dirty: true,
            viewport: Default::default(),
        })];
        snapshot.active = 0;
        store.save(&snapshot).unwrap();
        let json: String = store
            .connection
            .lock()
            .unwrap()
            .query_row("SELECT json FROM documents WHERE position=0", [], |r| {
                r.get(0)
            })
            .unwrap();
        let mut json: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(json["drawing_container"], "Baseline");
        let assert_shared = |restored: Snapshot| {
            assert!(restored == snapshot);
            let DocumentSnapshot::Drawing(d) = &restored.documents[0] else {
                panic!()
            };
            let drawing::file_format::Container::Obsidian(source) = &d.container else {
                panic!()
            };
            assert!(Arc::ptr_eq(source, d.baseline.as_ref().unwrap()));
        };
        assert_shared(store.load().unwrap().unwrap());
        // Version 3 stored the same note twice. Load it without retaining a
        // second allocation, and migrate to the new checkpoint format on save.
        json["drawing_container"] = serde_json::json!({
            "Obsidian": String::from_utf8(bytes).unwrap()
        });
        {
            let db = store.connection.lock().unwrap();
            db.execute(
                "UPDATE documents SET json=?1 WHERE position=0",
                [json.to_string()],
            )
            .unwrap();
            db.pragma_update(None, "user_version", 3).unwrap();
        }
        drop(store);
        let store = Store::open(path).unwrap();
        assert_shared(store.load().unwrap().unwrap());
        // Deletion clears the baseline, not the retained note template.
        let DocumentSnapshot::Drawing(d) = &mut snapshot.documents[0] else {
            panic!()
        };
        d.baseline = None;
        store.save(&snapshot).unwrap();
        assert!(store.load().unwrap().unwrap() == snapshot);
        // A damaged reference must fail rather than silently lose the template.
        json["drawing_container"] = serde_json::json!("Baseline");
        json["drawing_baseline"] = serde_json::Value::Null;
        store
            .connection
            .lock()
            .unwrap()
            .execute(
                "UPDATE documents SET json=?1 WHERE position=0",
                [json.to_string()],
            )
            .unwrap();
        assert!(store.load().is_err());
    }

    #[test]
    fn malformed_and_future_databases_are_not_reset() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.sqlite");
        std::fs::write(&path, b"not sqlite").unwrap();
        assert!(Store::open(path.clone()).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"not sqlite");
        let future = dir.path().join("future.sqlite");
        let db = Connection::open(&future).unwrap();
        db.pragma_update(None, "user_version", 99).unwrap();
        drop(db);
        assert!(Store::open(future).is_err());
    }

    #[test]
    fn window_geometry_round_trips_and_offscreen_bounds_are_clamped() {
        use gpui::{Bounds, WindowBounds, point, px, size};
        let screen = Bounds::new(point(px(0.), px(0.)), size(px(1920.), px(1080.)));
        let bounds = Bounds::new(point(px(100.), px(80.)), size(px(1000.), px(700.)));
        for original in [
            WindowBounds::Windowed(bounds),
            WindowBounds::Maximized(bounds),
            WindowBounds::Fullscreen(bounds),
        ] {
            let stored = WindowState::from_bounds(original);
            let json = serde_json::to_string(&stored).unwrap();
            let restored: WindowState = serde_json::from_str(&json).unwrap();
            assert_eq!(restored.restore(&[screen]), Some(original));
            assert_eq!(restored.restore(&[]), Some(original));
        }
        let offscreen = WindowState {
            bounds: [-3000., 2000., 4000., 2000.],
            mode: WindowMode::Windowed,
        };
        assert_eq!(
            offscreen.restore(&[screen]),
            Some(WindowBounds::Windowed(screen))
        );
        let invalid = WindowState {
            bounds: [0., 0., -1., 100.],
            mode: WindowMode::Windowed,
        };
        assert!(invalid.restore(&[screen]).is_none());
        assert!(invalid.restore(&[]).is_none());
    }

    #[test]
    fn auxiliary_state_survives_when_all_tabs_are_closed() {
        use gpui::{Bounds, WindowBounds, point, px, size};
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("session.sqlite");
        let store = Store::open(path.clone()).unwrap();
        let mut snapshot = sample();
        snapshot.documents.clear();
        snapshot.auxiliary.window = Some(WindowState::from_bounds(WindowBounds::Maximized(
            Bounds::new(point(px(20.), px(30.)), size(px(900.), px(600.))),
        )));
        snapshot.auxiliary.files.push(FileView {
            path: "/notes/closed.md".into(),
            cursor: 81,
            anchor: 70,
            source_mode: true,
            scroll: None,
        });
        store.save(&snapshot).unwrap();
        drop(store);
        assert!(Store::open(path).unwrap().load().unwrap().unwrap() == snapshot);
    }

    #[test]
    fn older_sessions_without_scroll_or_docks_still_load() {
        let auxiliary: Auxiliary = serde_json::from_str(
            r#"{"window":null,"files":[{"path":"/notes/a.md","cursor":42,"anchor":40,"source_mode":true}]}"#
        ).unwrap();
        assert!(auxiliary.docks.is_none());
        assert!(auxiliary.files[0].scroll.is_none());
        let document: Document = serde_json::from_str(
            r#"{"path":null,"name":"draft","contents":"text","baseline":null,"dirty":true,"cursor":2,"anchor":2,"source_mode":false}"#
        ).unwrap();
        assert!(document.scroll.is_none());
        assert_eq!(document.contents.as_deref(), Some("text"));
    }
}
