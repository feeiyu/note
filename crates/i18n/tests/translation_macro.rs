use i18n::{Language, set_language, t};

#[test]
fn worker_messages_resolve_on_display_not_creation() {
    let message = std::thread::spawn(|| {
        set_language(Language::English);
        i18n::Message::new("files.operation_failed")
            .arg("error", i18n::Message::new("files.target_exists"))
    })
    .join()
    .unwrap();
    set_language(Language::SimplifiedChinese);
    assert_eq!(message.to_string(), "文件操作失败：目标已存在，不会覆盖");
    set_language(Language::English);
    assert_eq!(
        message.to_string(),
        "File operation failed: The destination already exists and will not be overwritten"
    );
}

#[test]
fn exported_macro_supports_display_values_and_borrowed_results() {
    set_language(Language::English);
    let label: &'static str = t!("welcome.start",);
    assert_eq!(label, "Get started");
    assert_eq!(
        t!("settings.save_failed", error = 42),
        "Unable to save settings: 42"
    );
    assert_eq!(
        t!("settings.save_failed", error = 1.5),
        "Unable to save settings: 1.5"
    );
    assert_eq!(
        t!("settings.save_failed", error = true),
        "Unable to save settings: true"
    );
    let owned = String::from("disk full");
    assert_eq!(
        t!("settings.save_failed", error = owned,),
        "Unable to save settings: disk full"
    );
    assert_eq!(owned, "disk full"); // Formatting borrows rather than consuming.
    let error = std::io::Error::other("disk full");
    assert_eq!(
        t!("settings.save_failed", error = error),
        "Unable to save settings: disk full"
    );
    assert_eq!(error.to_string(), "disk full");
}

#[test]
fn arguments_are_evaluated_once_and_not_recursively_formatted() {
    set_language(Language::English);
    let mut evaluations = 0;
    let result = t!(
        "settings.save_failed",
        error = {
            evaluations += 1;
            "{path}"
        }
    );
    assert_eq!(evaluations, 1);
    assert_eq!(result, "Unable to save settings: {path}");
    // Unknown keys fall back to the key itself; exercise multiple named values.
    assert_eq!(
        t!(
            "{name}: {count} / {enabled}",
            name = "笔记",
            count = 3_u64,
            enabled = false
        ),
        "笔记: 3 / false"
    );
    set_language(Language::SimplifiedChinese);
    assert_eq!(t!("settings.save_failed", error = 42), "设置保存失败：42");
}
