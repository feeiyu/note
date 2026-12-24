use super::*;
use uuid::Uuid;

fn review(op: &str, target: &str, options: &[&str], stdin: impl io::Read) -> Result<Value> {
    let args = ["note", "review", op, target]
        .into_iter()
        .chain(options.iter().copied());
    let Some(Command::Review(action)) = Cli::try_parse_from(args)?.command else {
        panic!("expected a review command");
    };
    Ok(serde_json::to_value(action.request(stdin)?)?)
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
        serde_json::to_value(action.request(io::empty()).unwrap()).unwrap(),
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
        "--round",
        ID,
        "--thread-id",
        ID,
        "--request-revision=1",
        "--document-revision=rev",
        "--edits",
        r#"[{"old_text":"abc","new_text":"xyz"}]"#,
    ];
    let edit = review("edit", ID, &flags, io::empty()).unwrap();
    assert_eq!(
        edit["edits"],
        json!([{"old_text":"abc","new_text":"xyz","thread_id":ID,"request_revision":1}])
    );
    assert!(edit.get("request_revision").is_none());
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
        "round_id":ID,"thread_id": ID, "document_revision": "unsaved", "request_id": ID,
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
    assert_eq!(serde_json::to_value(before_session).unwrap(), edit);
    for (i, item) in edit["edits"].as_array().unwrap().iter().enumerate() {
        assert_eq!(item["old_text"], input["edits"][i]["old_text"]);
        assert_eq!(item["new_text"], input["edits"][i]["new_text"]);
        assert_eq!(item["thread_id"], ID);
        assert_eq!(item["request_revision"], 2);
    }
    assert_eq!(edit["request_id"], ID);
    assert_eq!(edit["author"], "Agent");
    let reply = review(
        "reply",
        ID,
        &[
            "--round",
            ID,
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
    assert_eq!(reply["replies"][0]["change_ids"], json!([ID]));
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
fn short_start_resume_and_finish_wait_only_when_requested() {
    let file = tempfile::Builder::new().suffix(".md").tempfile().unwrap();
    let path = file.path().to_str().unwrap();
    for (args, wait, op) in [
        (vec![path], true, "start"),
        (vec![path, "--no-wait"], false, "start"),
        (vec!["start", path], true, "start"),
        (vec!["start", path, "--no-wait"], false, "start"),
        (vec!["resume", ID], true, "resume"),
        (vec!["resume", ID, "--no-wait"], false, "resume"),
        (
            vec!["finish-round", ID, "--round", ID],
            false,
            "finish-round",
        ),
        (
            vec!["finish-round", ID, "--round", ID, "--wait"],
            true,
            "finish-round",
        ),
    ] {
        let cli = Cli::try_parse_from(["note", "review"].into_iter().chain(args)).unwrap();
        let Some(Command::Review(action)) = cli.command else {
            panic!()
        };
        assert_eq!(action.waits(), wait);
        let request = serde_json::to_value(action.request(io::empty()).unwrap()).unwrap();
        assert_eq!(request["op"], op);
        if op == "start" {
            assert_eq!(request["path"], json!(file.path().canonicalize().unwrap()));
        } else {
            assert_eq!(request["session_id"], ID);
        }
    }
}

#[test]
fn single_and_batch_inputs_share_one_wire_format() {
    let item = json!({"thread_id":ID,"request_revision":2,"body":"done"});
    let mut single = item.clone();
    single["round_id"] = json!(ID);
    let batch = json!({"round_id":ID,"replies":[item]});
    let parse = |body: Value| {
        review(
            "reply",
            ID,
            &["--json", "--request-id", ID],
            body.to_string().as_bytes(),
        )
    };
    let canonical = parse(batch.clone()).unwrap();
    assert_eq!(parse(single).unwrap(), canonical);
    let serialized = serde_json::to_vec(&canonical).unwrap();
    assert!(matches!(
        serde_json::from_slice::<ReviewRequest>(&serialized).unwrap(),
        ReviewRequest::Reply(_)
    ));
    let mut mixed = batch;
    mixed["body"] = json!("other");
    assert!(parse(mixed).is_err());
    let mut invalid = canonical;
    invalid["thread_id"] = json!(ID);
    assert!(serde_json::from_value::<ReviewRequest>(invalid).is_err());
}
