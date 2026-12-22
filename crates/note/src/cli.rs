use anyhow::{Context, Result, bail, ensure};
use serde_json::{Map, Value, json};
use std::{
    ffi::OsString,
    fs,
    io::{self, Read, Write},
    path::Path,
};
use uuid::Uuid;

const USAGE: &str = "note review start PATH | note review read|list|status|add|edit|reply|changes SESSION [--pending] [--json] [--field-name VALUE ...] | note skills install --agent codex|claude|generic --scope project";
const SKILL: &str = include_str!("../skills/note-review/SKILL.md");

pub fn run(args: impl Iterator<Item = OsString>) -> i32 {
    let result = args
        .map(|s| {
            s.into_string()
                .map_err(|_| anyhow::anyhow!("expected UTF-8 arguments"))
        })
        .collect::<Result<Vec<_>>>()
        .and_then(|args| command(&args.iter().map(String::as_str).collect::<Vec<_>>()));
    let response = result.unwrap_or_else(failure);
    println!("{response}");
    i32::from(response["success"] != true)
}

fn failure(error: anyhow::Error) -> Value {
    json!({"success": false, "error": format!("{error:#}")})
}

fn command(args: &[&str]) -> Result<Value> {
    match args {
        [_, "-h" | "--help"] => Ok(json!({"success": true, "usage": USAGE})),
        ["skills", "install", "--agent", agent, "--scope", "project"]
        | ["skills", "install", "--scope", "project", "--agent", agent] => {
            install(Path::new("."), agent)
        }
        ["review", op, rest @ ..] => {
            let (target, options) = match rest {
                ["--pending", target] if *op == "list" => (target, &rest[..1]),
                [target, options @ ..] => (target, options),
                _ => bail!(USAGE),
            };
            let request = review(op, target, options, io::stdin().lock())?;
            let mut response = send(&request).unwrap_or_else(failure);
            if let Some(id) = request.get("request_id") {
                response["request_id"] = id.clone();
            }
            Ok(response)
        }
        _ => bail!(USAGE),
    }
}

#[cfg(target_os = "linux")]
fn send(request: &Value) -> Result<Value> {
    crate::review_ipc::request(request)
}

#[cfg(not(target_os = "linux"))]
fn send(_: &Value) -> Result<Value> {
    bail!("Note review currently requires Linux")
}

fn review(op: &str, target: &str, options: &[&str], stdin: impl Read) -> Result<Value> {
    let allowed: &[&str] = match op {
        "start" => &["request_id", "author"],
        "read" | "status" | "changes" => &[],
        "list" => &["pending"],
        "add" => &[
            "request_id",
            "author",
            "body",
            "document_revision",
            "quote",
            "prefix",
            "suffix",
        ],
        "edit" => &[
            "request_id",
            "author",
            "thread_id",
            "request_revision",
            "document_revision",
            "edits",
        ],
        "reply" => &[
            "request_id",
            "author",
            "body",
            "thread_id",
            "request_revision",
            "change_ids",
        ],
        _ => bail!(USAGE),
    };
    let mut fields = fields(options, stdin)?;
    for (key, value) in &fields {
        ensure!(
            allowed.contains(&key.as_str()),
            "unexpected field '{key}' for {op}"
        );
        let valid = match key.as_str() {
            "pending" => value.is_boolean(),
            "request_revision" => value.is_u64(),
            "request_id" | "thread_id" => value.as_str().is_some_and(is_uuid),
            "change_ids" => value
                .as_array()
                .is_some_and(|ids| ids.iter().all(|id| id.as_str().is_some_and(is_uuid))),
            "edits" => value.as_array().is_some_and(|edits| {
                !edits.is_empty()
                    && edits
                        .iter()
                        .all(|edit| edit["old_text"].is_string() && edit["new_text"].is_string())
            }),
            _ => value.is_string(),
        };
        ensure!(valid, "invalid '{key}' for {op}");
    }
    if allowed.contains(&"request_id") {
        fields
            .entry("request_id")
            .or_insert_with(|| json!(Uuid::new_v4()));
        fields.entry("author").or_insert_with(|| json!("Agent"));
    }
    if op == "list" {
        fields.entry("pending").or_insert(Value::Bool(false));
    }
    for &field in allowed {
        if !matches!(field, "prefix" | "suffix" | "change_ids") {
            ensure!(fields.contains_key(field), "missing '{field}' for {op}");
        }
    }
    fields.insert("op".into(), json!(op));
    if op == "start" {
        let path = fs::canonicalize(target).with_context(|| format!("cannot locate {target}"))?;
        ensure!(path.is_file(), "expected a named Markdown file");
        fields.insert(
            "path".into(),
            json!(path.to_str().context("expected a UTF-8 path")?),
        );
    } else {
        fields.insert(
            "session_id".into(),
            json!(Uuid::parse_str(target).context("expected a session UUID")?),
        );
    }
    Ok(Value::Object(fields))
}

fn is_uuid(value: &str) -> bool {
    Uuid::parse_str(value).is_ok()
}

fn fields(mut args: &[&str], stdin: impl Read) -> Result<Map<String, Value>> {
    let mut fields = Map::new();
    let mut from_stdin = false;
    while let Some((&option, rest)) = args.split_first() {
        args = rest;
        if option == "--json" {
            ensure!(!from_stdin, "duplicate --json");
            from_stdin = true;
            continue;
        }
        let key = option.strip_prefix("--").context(USAGE)?.replace('-', "_");
        let value = if key == "pending" {
            Value::Bool(true)
        } else {
            let (&value, rest) = args
                .split_first()
                .with_context(|| format!("missing value for {option}"))?;
            args = rest;
            match key.as_str() {
                "request_revision" => json!(value.parse::<u64>()?),
                "edits" | "change_ids" => serde_json::from_str(value)?,
                _ => json!(value),
            }
        };
        ensure!(fields.insert(key, value).is_none(), "duplicate {option}");
    }
    if from_stdin {
        const LIMIT: u64 = 8 << 20;
        let mut bytes = Vec::new();
        stdin.take(LIMIT + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= LIMIT,
            "review stdin exceeds {LIMIT} bytes"
        );
        let input: Map<String, Value> =
            serde_json::from_slice(&bytes).context("expected a JSON object on stdin")?;
        for (key, value) in input {
            ensure!(!fields.contains_key(&key), "duplicate field '{key}'");
            fields.insert(key, value);
        }
    }
    Ok(fields)
}

fn install(project: &Path, agent: &str) -> Result<Value> {
    let base = match agent {
        "codex" | "generic" => ".agents",
        "claude" => ".claude",
        _ => bail!(USAGE),
    };
    let mut dir = project.to_owned();
    for name in [base, "skills", "note-review"] {
        dir.push(name);
        if let Err(error) = fs::create_dir(&dir) {
            ensure!(
                error.kind() == io::ErrorKind::AlreadyExists && dir.symlink_metadata()?.is_dir(),
                "cannot install into {}: {error}",
                dir.display()
            );
        }
    }
    let path = dir.join("SKILL.md");
    // Never follow an existing link or overwrite a project customization.
    match fs::File::create_new(&path) {
        Ok(mut file) => file.write_all(SKILL.as_bytes())?,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            let meta = path.symlink_metadata()?;
            ensure!(
                meta.is_file()
                    && meta.len() == SKILL.len() as u64
                    && fs::read(&path)? == SKILL.as_bytes(),
                "{} already exists with different content",
                path.display()
            );
        }
        Err(error) => return Err(error.into()),
    }
    Ok(json!({"success": true, "path": path, "agent": agent, "scope": "project"}))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "00000000-0000-4000-8000-000000000001";

    #[test]
    fn start_and_list_preserve_the_routing_target() {
        let file = tempfile::Builder::new().suffix(".md").tempfile().unwrap();
        let request = review("start", file.path().to_str().unwrap(), &[], io::empty()).unwrap();
        assert_eq!(request["path"], json!(file.path().canonicalize().unwrap()));
        assert!(is_uuid(request["request_id"].as_str().unwrap()));
        assert_eq!(
            review("list", ID, &["--pending"], io::empty()).unwrap(),
            json!({"op": "list", "session_id": ID, "pending": true})
        );
        for bad in [r#"{"op":"edit"}"#, r#"{"session_id":"other"}"#, "[]"] {
            assert!(review("read", ID, &["--json"], bad.as_bytes()).is_err());
        }
        assert!(review("read", "not-a-uuid", &[], io::empty()).is_err());
    }

    #[test]
    fn add_combines_flags_and_stdin_without_overriding_fields() {
        let options = &["--document-revision", "current", "--json"];
        let input = json!({
            "quote": "paragraph", "prefix": "a ", "suffix": ".", "body": "Check this."
        });
        let add = review("add", ID, options, input.to_string().as_bytes()).unwrap();
        assert_eq!(add["session_id"], ID);
        assert_eq!(add["document_revision"], "current");
        assert_eq!(add["prefix"], "a ");
        assert_eq!(add["suffix"], ".");
        let mut conflict = input;
        conflict["document_revision"] = json!("other");
        assert!(review("add", ID, options, conflict.to_string().as_bytes()).is_err());
    }

    #[test]
    fn preserves_edits_and_typed_revisions() {
        let input = json!({
            "thread_id": ID, "document_revision": "unsaved", "request_id": ID,
            "edits": [{"old_text":"旧\n文","new_text":"新\n文"},{"old_text":"x","new_text":""}]
        });
        let options = &["--json", "--request-revision", "2"];
        let edit = review("edit", ID, options, input.to_string().as_bytes()).unwrap();
        assert_eq!(edit["edits"], input["edits"]);
        assert_eq!(edit["request_revision"], 2);
        assert_eq!(edit["request_id"], ID);
        assert_eq!(edit["author"], "Agent");
        let reply = review(
            "reply",
            ID,
            &[
                "--thread-id",
                ID,
                "--request-revision",
                "2",
                "--body",
                "Done",
                "--change-ids",
                &json!([ID]).to_string(),
            ],
            io::empty(),
        )
        .unwrap();
        assert_eq!(reply["change_ids"], json!([ID]));
        assert!(review("edit", ID, &["--json"], input.to_string().as_bytes()).is_err());
        assert!(
            review(
                "reply",
                ID,
                options,
                br#"{"request_revision":2}"#.as_slice()
            )
            .is_err()
        );
    }

    #[test]
    fn skill_install_is_local_and_never_overwrites() {
        let project = tempfile::tempdir_in(".").unwrap();
        let root = project.path();
        for (agent, dir) in [
            ("codex", ".agents"),
            ("generic", ".agents"),
            ("claude", ".claude"),
        ] {
            install(root, agent).unwrap();
            assert_eq!(
                fs::read_to_string(root.join(dir).join("skills/note-review/SKILL.md")).unwrap(),
                SKILL
            );
        }
        let path = root.join(".agents/skills/note-review/SKILL.md");
        fs::write(&path, "custom").unwrap();
        assert!(install(root, "codex").is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "custom");
    }

    #[cfg(unix)]
    #[test]
    fn skill_install_does_not_follow_project_symlinks() {
        let project = tempfile::tempdir_in(".").unwrap();
        let root = project.path();
        std::os::unix::fs::symlink(".", root.join(".agents")).unwrap();
        assert!(install(root, "codex").is_err());
        assert!(!root.join("skills").exists());
    }
}
