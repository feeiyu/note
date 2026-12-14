//! A provider receives one validated image, never Markdown or a user document.
//! All calls (including validation) belong on an I/O worker.
use i18n::Message;
use media::{ImageSource, image_extension};
use std::{
    fs::File,
    io::{self, Read, Seek, Write},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use url::Url;

const TIMEOUT: Duration = Duration::from_secs(60);
const OUTPUT_LIMIT: u64 = 64 * 1024;

pub trait ImageUploader: Send + Sync {
    fn name(&self) -> &str;
    fn send_image(&self, bytes: &[u8], extension: &str) -> Result<String, Message>;

    fn upload(&self, bytes: &[u8]) -> Result<Url, Message> {
        let extension = image_extension(bytes)?;
        let failure = |error: Message| {
            Message::new("hosting.provider_error")
                .arg("program", self.name())
                .arg("reason", error)
        };
        let destination = self.send_image(bytes, extension).map_err(failure)?;
        if !destination.contains(char::is_whitespace)
            && !destination.contains(char::is_control)
            && let Ok(ImageSource::Remote(url)) = ImageSource::resolve(&destination, None)
        {
            return Ok(url);
        }
        Err(failure(Message::new(if destination.starts_with("![") {
            "hosting.markdown_url"
        } else if destination.starts_with('{') || destination.starts_with('[') {
            "hosting.structured_output"
        } else {
            "hosting.bad_url"
        })))
    }
}

/// A synthetic, content-free image for the explicit settings check.
pub fn test_image() -> Vec<u8> {
    let mut output = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(1, 1)
        .write_to(&mut output, image::ImageFormat::Png)
        .unwrap();
    output.into_inner()
}

pub struct CommandUploader {
    program: String,
    arguments: Vec<String>,
}

impl CommandUploader {
    pub fn picgo(executable: &str) -> Self {
        Self {
            program: executable.to_owned(),
            arguments: vec!["upload".into()],
        }
    }

    pub fn custom(command: &str) -> Result<Self, Message> {
        let mut words = shlex::split(command)
            .filter(|words| words.first().is_some_and(|s| !s.is_empty()))
            .ok_or_else(|| Message::new("hosting.command_invalid"))?;
        Ok(Self {
            program: words.remove(0),
            arguments: words,
        })
    }

    fn run(&self, path: &std::path::Path, timeout: Duration) -> Result<String, Message> {
        // Anonymous files avoid pipe deadlocks. Only known diagnostic codes
        // may reach the UI; raw logs can contain signed URLs and credentials.
        let mut output = tempfile::tempfile().map_err(temporary_file_error)?;
        let mut errors = tempfile::tempfile().map_err(temporary_file_error)?;
        let mut command = Command::new(&self.program);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000); // CREATE_NO_WINDOW
        }
        let mut child = command
            .args(&self.arguments)
            .arg(path)
            .stdin(Stdio::null())
            .stderr(errors.try_clone().map_err(temporary_file_error)?)
            .stdout(output.try_clone().map_err(temporary_file_error)?)
            .spawn()
            .map_err(|error| match error.kind() {
                io::ErrorKind::NotFound => Message::new("hosting.program_missing"),
                io::ErrorKind::PermissionDenied => Message::new("hosting.program_denied"),
                _ => Message::new("hosting.start_failed").arg("error", error.to_string()),
            })?;
        let start = Instant::now();
        let status = loop {
            let error = match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if start.elapsed() >= timeout => {
                    Message::new("hosting.timeout").arg("seconds", timeout.as_secs().to_string())
                }
                Ok(None) => match check_size(&output).and_then(|_| check_size(&errors)) {
                    Ok(()) => {
                        std::thread::sleep(Duration::from_millis(40));
                        continue;
                    }
                    Err(error) => error,
                },
                Err(error) => Message::new("hosting.wait_failed").arg("error", error.to_string()),
            };
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        };
        let stdout = read_output(&mut output)?;
        let stderr = read_output(&mut errors)?;
        let last = stdout
            .trim_end()
            .lines()
            .next_back()
            .unwrap_or_default()
            .trim();
        if !status.success() {
            let reason = diagnostic(&stderr, &stdout).unwrap_or_else(|| {
                let picgo = std::path::Path::new(&self.program)
                    .file_stem()
                    .is_some_and(|name| name.eq_ignore_ascii_case("picgo"));
                Message::new(if picgo {
                    "hosting.picgo_logs"
                } else {
                    "hosting.check_logs"
                })
            });
            return Err(match status.code() {
                Some(code) => Message::new("hosting.exit").arg("code", code.to_string()),
                None => Message::new("hosting.terminated"),
            }
            .arg("reason", reason));
        }
        // Some PicGo plugins report errors in their log but exit successfully.
        if !last.starts_with("https://")
            && !last.starts_with("http://")
            && let Some(reason) = diagnostic(&stderr, &stdout)
        {
            return Err(reason);
        }
        if last.is_empty() {
            return Err(Message::new("hosting.empty_output"));
        }
        if last.contains(char::REPLACEMENT_CHARACTER) {
            return Err(Message::new("hosting.bad_url"));
        }
        Ok(last.to_owned())
    }
}

fn temporary_file_error(error: io::Error) -> Message {
    Message::new("hosting.temp_file").arg("error", error.to_string())
}

fn check_size(file: &File) -> Result<(), Message> {
    if file.metadata().map_err(temporary_file_error)?.len() > OUTPUT_LIMIT {
        return Err(Message::new("hosting.output_limit"));
    }
    Ok(())
}

fn read_output(file: &mut File) -> Result<String, Message> {
    file.rewind().map_err(temporary_file_error)?;
    let mut bytes = Vec::new();
    file.take(OUTPUT_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(temporary_file_error)?;
    if bytes.len() > OUTPUT_LIMIT as usize {
        return Err(Message::new("hosting.output_limit"));
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn diagnostic(stderr: &str, stdout: &str) -> Option<Message> {
    // A CLI may print a generic final error after a more specific diagnostic.
    // Prefer the latter, even if it was written to the other stream.
    let mut fallback = None;
    for line in stderr.lines().rev().chain(stdout.lines().rev()) {
        let line = line.to_ascii_lowercase();
        let reason = if line.contains("none of the given paths exist")
            || line.contains("传入的路径都不存在")
            || line.contains("傳入的路徑都不存在")
        {
            "hosting.input_missing"
        } else if line.contains("unknown_uploader")
            || line.contains("no uploader named")
            || (line.contains("uploader ") && line.contains("is not registered"))
        {
            "hosting.unknown_uploader"
        } else if line.contains("no upload configuration matched")
            || line.contains("config not found for type")
            || (line.contains("找不到匹配") && line.contains("上传配置"))
        {
            "hosting.config_missing"
        } else if let Some(provider) = missing_picgo_config(&line) {
            return Some(Message::new("hosting.picgo_config").arg("provider", provider));
        } else if line.contains("enotfound") || line.contains("eai_again") {
            "hosting.dns"
        } else if line.contains("econnrefused") {
            "hosting.refused"
        } else if line.contains("etimedout") || line.contains("esockettimedout") {
            "hosting.network_timeout"
        } else if line.contains("econnreset") {
            "hosting.reset"
        } else if line.contains("eacces") || line.contains("permission denied") {
            "hosting.file_permission"
        } else if line.contains("cannot find module") || line.contains("module_not_found") {
            "hosting.missing_dependency"
        } else if line.contains("enoent") || line.contains("no such file or directory") {
            fallback = Some("hosting.file_missing");
            continue;
        } else if line.contains("[picgo warn]")
            && (line.contains(" does not exist.") || line.contains(" 不存在。"))
        {
            fallback = Some("hosting.input_missing");
            continue;
        } else if let Some(code) = http_error_code(&line) {
            let key = match code {
                "401" => "hosting.unauthorized",
                "403" => "hosting.forbidden",
                "404" => "hosting.endpoint",
                "413" => "hosting.too_large",
                "429" => "hosting.rate_limit",
                _ => "hosting.server",
            };
            return Some(Message::new(key).arg("code", code));
        } else {
            continue;
        };
        return Some(Message::new(reason));
    }
    fallback.map(Message::new)
}

// Only substitute built-in provider names. Arbitrary log content may include
// the user's access keys, filenames, and signed URLs.
fn missing_picgo_config(line: &str) -> Option<&'static str> {
    let (_, rest) = line
        .split_once("can't find ")
        .or_else(|| line.split_once("can not find "))?;
    match rest.split_once(" config")?.0 {
        "smms" => Some("SM.MS"),
        "github" => Some("GitHub"),
        "aliyun oss" => Some("Aliyun OSS"),
        "tencent cos" => Some("Tencent COS"),
        "qiniu" => Some("Qiniu"),
        "upyun" => Some("Upyun"),
        "imgur" => Some("Imgur"),
        _ => None,
    }
}

// Match a status field, never unrelated numbers in file names or signed URLs.
fn http_error_code(line: &str) -> Option<&str> {
    let markers = [
        "http/1.1 ",
        "http/2 ",
        "http ",
        "http error ",
        "status code",
        "statuscodeerror",
        "statuscode",
        "status",
    ];
    markers.iter().find_map(|marker| {
        let (_, rest) = line.split_once(marker)?;
        let code = rest
            .trim_start_matches([' ', ':', '=', '"', '\''])
            .split(|c: char| !c.is_ascii_digit())
            .next()?;
        matches!(
            code,
            "401" | "403" | "404" | "413" | "429" | "500" | "502" | "503" | "504"
        )
        .then_some(code)
    })
}

impl ImageUploader for CommandUploader {
    fn name(&self) -> &str {
        &self.program
    }

    fn send_image(&self, bytes: &[u8], extension: &str) -> Result<String, Message> {
        // Stage only the validated bytes. The uploader cannot accidentally
        // move the user's original or follow a swapped source symlink.
        let mut file = tempfile::Builder::new()
            .prefix("note-")
            .suffix(extension)
            .tempfile()
            .map_err(temporary_file_error)?;
        file.write_all(bytes).map_err(temporary_file_error)?;
        self.run(file.path(), TIMEOUT)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    #[test]
    fn distinguishes_launch_failures_timeout_and_output_limit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing uploader");
        let provider = CommandUploader::picgo(path.to_str().unwrap());
        let upload_error = || {
            provider
                .upload(&test_image())
                .unwrap_err()
                .render(i18n::Locale::English)
        };
        let missing = upload_error();
        assert!(missing.contains("missing uploader") && missing.contains("not found"));
        fs::write(&path, "#!/bin/sh\nexec sleep 3\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(upload_error().contains("execute permissions"));
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        let timeout = provider.run(&path, Duration::from_millis(10)).unwrap_err();
        assert!(
            timeout
                .render(i18n::Locale::English)
                .contains("did not exit")
        );
        fs::write(&path, "#!/bin/sh\nprintf '%070000d' 0\n").unwrap();
        assert!(upload_error().contains("64 KiB"));
    }

    #[test]
    fn picgo_reports_missing_input_separately_from_missing_configuration() {
        let missing = "[PicGo WARN]: /private/01 does not exist.\n\
                       [PicGo WARN]: TODO/assets/sample.png does not exist.\n\
                       [PicGo ERROR]: Nothing to upload: none of the given paths exist.";
        for (stderr, stdout) in [
            (missing, ""),
            ("", missing),
            ("[PicGo ERROR]: 没有可上传的文件：传入的路径都不存在。", ""),
            (
                "",
                "[PicGo WARN]: /private/01 TODO/sample.png does not exist.",
            ),
        ] {
            let error = diagnostic(stderr, stdout)
                .unwrap()
                .render(i18n::Locale::SimplifiedChinese);
            assert!(
                error.contains("找不到待上传的图片") && error.contains("双引号"),
                "{error}"
            );
            assert!(!error.contains("private"));
        }
        for (output, expected) in [
            ("[PicGo ERROR]: Error: Can not find smms config!", "SM.MS"),
            ("[PicGo ERROR]: Error: Can't find github config", "GitHub"),
            ("code: 'UNKNOWN_UPLOADER'", "未注册"),
            (
                "No upload configuration matched private-profile in scope.",
                "图床配置",
            ),
        ] {
            let error = diagnostic("[PicGo ERROR]: Upload failed", output)
                .unwrap()
                .render(i18n::Locale::SimplifiedChinese);
            assert!(
                error.contains(expected) && !error.contains("private"),
                "{error}"
            );
        }
    }

    #[test]
    fn picgo_receives_a_path_with_spaces_as_one_argument() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("01 TODO");
        fs::create_dir(&folder).unwrap();
        let image = folder.join("example image.png");
        fs::write(&image, test_image()).unwrap();
        let tool = dir.path().join("picgo");
        fs::write(
            &tool,
            r#"#!/bin/sh
test "$#" = 2 && test "$1" = upload && test -s "$2" || exit 1
echo 'https://example.org/uploaded.png'
"#,
        )
        .unwrap();
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o700)).unwrap();
        let provider = CommandUploader::picgo(tool.to_str().unwrap());
        assert_eq!(
            provider.run(&image, TIMEOUT).unwrap(),
            "https://example.org/uploaded.png"
        );
        fs::write(&tool, "#!/bin/sh\necho '[PicGo ERROR]: Nothing to upload: none of the given paths exist.' >&2\nexit 1\n").unwrap();
        let error = provider
            .upload(&test_image())
            .unwrap_err()
            .render(i18n::Locale::English);
        assert!(
            error.contains("No input image found") && error.contains("exit code 1"),
            "{error}"
        );
    }

    #[test]
    fn diagnostics_keep_only_known_status_and_never_echo_arguments_or_logs() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("mock.sh");
        let provider =
            CommandUploader::custom(&format!("sh '{}' private-argument", script.display()))
                .unwrap();
        for (command, detail) in [
            ("echo 'status code 401 private-log' >&2; exit 9", "HTTP 401"),
            (
                "echo 'HTTP/1.1 403 Forbidden private-log' >&2; exit 9",
                "HTTP 403",
            ),
            (
                "echo '[PicGo ERROR] getaddrinfo ENOTFOUND private-log'",
                "DNS",
            ),
            (
                "echo 'connect ECONNREFUSED private-log' >&2; exit 9",
                "Connection refused",
            ),
            (
                "echo 'https://host/403/private-log' >&2; exit 9",
                "uploader logs",
            ),
            ("echo '![name](https://host/private-log)'", "Markdown"),
            ("echo '{\"url\":\"private-log\"}'", "structured data"),
            ("exit 0", "empty stdout"),
        ] {
            fs::write(&script, command).unwrap();
            let error = provider
                .upload(&test_image())
                .unwrap_err()
                .render(i18n::Locale::English);
            assert!(error.contains(detail), "{error}");
            if command.ends_with("exit 9") {
                assert!(error.contains("code 9"), "{error}");
            }
            assert!(!error.contains("private-"));
        }
    }

    #[test]
    fn command_presets_stage_validated_bytes_and_require_success_and_http() {
        let dir = tempfile::tempdir().unwrap();
        let tool = dir.path().join("mock uploader");
        fs::write(
            &tool,
            r#"#!/bin/sh
test -s "$2" || exit 1
echo "progress"
case "$1" in
  upload) echo "https://images.example.org/ok.png" ;;
  "two words") echo "http://images.example.org/custom.png" ;;
  fail) echo "https://images.example.org/ignored"; exit 1 ;;
  secret) echo "https://a:b@images.example.org/ignored" ;;
  *) echo "file:///tmp/invalid" ;;
esac
"#,
        )
        .unwrap();
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o700)).unwrap();
        let bytes = test_image();
        let picgo = CommandUploader::picgo(tool.to_str().unwrap());
        assert_eq!(picgo.upload(&bytes).unwrap().path(), "/ok.png");
        assert!(picgo.upload(b"not an image").is_err());
        let custom =
            |args: &str| CommandUploader::custom(&format!("'{}' {args}", tool.display())).unwrap();
        assert_eq!(
            custom("\"two words\"").upload(&bytes).unwrap().path(),
            "/custom.png"
        );
        for arg in ["fail", "secret", "bad"] {
            assert!(custom(arg).upload(&bytes).is_err());
        }
        assert!(CommandUploader::custom("broken 'quote").is_err());
    }
}
