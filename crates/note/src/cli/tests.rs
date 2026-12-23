use super::*;
use uuid::Uuid;

fn review(op: &str, target: &str, options: &[&str], stdin: impl io::Read) -> Result<Value> {
    let args = ["note", "review", op, target]
        .into_iter()
        .chain(options.iter().copied());
    let Some(Command::Review(action)) = Cli::try_parse_from(args)?.command else {
        panic!("expected a review command");
    };
    action.request(stdin)
}

#[test]
fn paths_are_separate_from_commands() {
    for paths in [
        vec![],
        vec!["one.md", "two files.md"],
        vec!["one.md", "review"],
    ] {
        let cli = Cli::try_parse_from(["note"].into_iter().chain(paths.iter().copied())).unwrap();
        assert!(cli.command.is_none());
        assert_eq!(
            cli.paths,
            paths.iter().map(PathBuf::from).collect::<Vec<_>>()
        );
    }
    for path in ["review", "skills", "help", "--help", "-draft.md"] {
        let cli = Cli::try_parse_from(["note", "--", path]).unwrap();
        assert!(cli.command.is_none());
        assert_eq!(cli.paths, [PathBuf::from(path)]);
    }
}

#[test]
fn review_flags_work_before_and_after_the_session() {
    let cli = Cli::try_parse_from(["note", "review", "list", "--pending", ID]).unwrap();
    let Some(Command::Review(action)) = cli.command else {
        panic!()
    };
    assert_eq!(
        action.request(io::empty()).unwrap(),
        review("list", ID, &["--pending"], io::empty()).unwrap()
    );
    assert!(
        review(
            "list",
            ID,
            &["--pending", "--json"],
            br#"{"pending":false}"#.as_slice()
        )
        .is_err()
    );
    let flags = [
        "--thread-id",
        ID,
        "--request-revision=1",
        "--document-revision=rev",
        "--edits",
        r#"[{"old_text":"abc","new_text":"xyz"}]"#,
    ];
    let edit = review("edit", ID, &flags, io::empty()).unwrap();
    assert_eq!(edit["edits"], json!([{"old_text":"abc","new_text":"xyz"}]));
    assert_eq!(edit["request_revision"], 1);
}

const ID: &str = "00000000-0000-4000-8000-000000000001";

#[test]
fn start_and_list_preserve_the_routing_target() {
    let file = tempfile::Builder::new().suffix(".md").tempfile().unwrap();
    let request = review("start", file.path().to_str().unwrap(), &[], io::empty()).unwrap();
    assert_eq!(request["path"], json!(file.path().canonicalize().unwrap()));
    assert!(Uuid::parse_str(request["request_id"].as_str().unwrap()).is_ok());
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
    let cli = Cli::try_parse_from([
        "note",
        "review",
        "edit",
        "--json",
        ID,
        "--request-revision",
        "2",
    ])
    .unwrap();
    let Some(Command::Review(action)) = cli.command else {
        panic!()
    };
    let before_session = action.request(input.to_string().as_bytes()).unwrap();
    let edit = review("edit", ID, options, input.to_string().as_bytes()).unwrap();
    assert_eq!(before_session, edit);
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
