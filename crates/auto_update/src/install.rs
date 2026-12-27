//! Install only into layouts shipped by the release workflow / source installer.
//! In particular, never overwrite a package-manager-owned executable by hand.
#[cfg(unix)]
use anyhow::Context;
use anyhow::Result;
#[cfg(not(target_os = "macos"))]
use release_channel::DIRECTORY;
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::process::Command;

pub(super) struct Installation {
    path: PathBuf,
    kind: Kind,
}

enum Kind {
    #[cfg(target_os = "linux")]
    Deb,
    #[cfg(target_os = "linux")]
    Rpm,
    #[cfg(target_os = "linux")]
    User,
    #[cfg(windows)]
    Zip,
    #[cfg(target_os = "macos")]
    Bundle,
}

impl Installation {
    #[cfg(target_os = "macos")]
    pub fn prepare(self, package: &Path) -> Result<Prepared> {
        prepare_bundle(package, self.path)
    }

    pub fn detect() -> Result<Option<Self>> {
        let path = std::env::current_exe()?;
        #[cfg(target_os = "linux")]
        {
            let kind = if path == Path::new("/usr/bin").join(DIRECTORY) {
                if owns_package(
                    Command::new("dpkg-query").arg("-S").arg(&path),
                    &format!("{DIRECTORY}: {}", path.display()),
                ) {
                    Kind::Deb
                } else if owns_package(
                    Command::new("rpm")
                        .args(["-qf", "--qf", "%{NAME}"])
                        .arg(&path),
                    DIRECTORY,
                ) {
                    Kind::Rpm
                } else {
                    return Ok(None);
                }
            } else if path.ends_with(Path::new(DIRECTORY).join("bin").join(DIRECTORY)) {
                Kind::User
            } else {
                return Ok(None);
            };
            Ok(Some(Self { path, kind }))
        }
        #[cfg(windows)]
        {
            let filename = format!("{DIRECTORY}.exe");
            let marker = path.with_file_name("RELEASE_CHANNEL");
            let packaged = path.file_name() == Some(filename.as_ref())
                && std::fs::read_to_string(marker)
                    .is_ok_and(|s| s.trim() == release_channel::CHANNEL.name());
            Ok(packaged.then_some(Self {
                path,
                kind: Kind::Zip,
            }))
        }
        #[cfg(target_os = "macos")]
        {
            let bundle = format!("{}.app", release_channel::APP_NAME);
            Ok(path
                .ends_with(Path::new(&bundle).join("Contents/MacOS/note"))
                .then(|| Self {
                    path: path.ancestors().nth(3).unwrap().to_owned(),
                    kind: Kind::Bundle,
                }))
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
        Ok(None)
    }

    pub fn extension(&self) -> &'static str {
        match self.kind {
            #[cfg(target_os = "linux")]
            Kind::Deb | Kind::User => "deb",
            #[cfg(target_os = "linux")]
            Kind::Rpm => "rpm",
            #[cfg(windows)]
            Kind::Zip => "zip",
            #[cfg(target_os = "macos")]
            Kind::Bundle => "dmg",
        }
    }

    #[cfg(not(target_os = "macos"))]
    pub fn install(self, package: &Path) -> Result<PathBuf> {
        match self.kind {
            #[cfg(target_os = "linux")]
            Kind::Deb => run(Command::new("pkexec")
                .args(["/usr/bin/apt-get", "--no-remove", "-y", "install"])
                .arg(package))?,
            #[cfg(target_os = "linux")]
            Kind::Rpm => run(Command::new("pkexec")
                .args(["/usr/bin/dnf", "-y", "upgrade"])
                .arg(package))?,
            #[cfg(target_os = "linux")]
            Kind::User => {
                // Keep the extracted executable in the private download directory as well.
                let extracted = tempfile::tempdir_in(package.parent().unwrap())?;
                run(Command::new("dpkg-deb")
                    .arg("-x")
                    .arg(package)
                    .arg(extracted.path()))?;
                let staged = tempfile::NamedTempFile::new_in(self.path.parent().unwrap())?;
                std::fs::copy(
                    extracted.path().join("usr/bin").join(DIRECTORY),
                    staged.path(),
                )?;
                staged.persist(&self.path)?;
            }
            #[cfg(windows)]
            Kind::Zip => {
                let name = package.file_stem().unwrap().to_str().unwrap();
                let mut zip = zip::ZipArchive::new(std::fs::File::open(package)?)?;
                // Read one known member rather than unpacking arbitrary paths.
                let mut member = zip.by_name(&format!("{name}/{DIRECTORY}.exe"))?;
                let mut staged = tempfile::NamedTempFile::new()?;
                std::io::copy(&mut member, &mut staged)?;
                self_replace::self_replace(staged.path())?;
            }
        }
        Ok(self.path)
    }
}

#[cfg(target_os = "linux")]
fn owns_package(cmd: &mut Command, expected: &str) -> bool {
    cmd.output()
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == expected)
}

#[cfg(unix)]
fn run(cmd: &mut Command) -> Result<()> {
    let result = cmd.output().with_context(|| format!("start {cmd:?}"))?;
    anyhow::ensure!(
        result.status.success(),
        "{cmd:?}: {}: {}",
        result.status,
        String::from_utf8_lossy(&result.stderr).trim()
    );
    Ok(())
}

#[cfg(target_os = "macos")]
pub struct Prepared {
    app: PathBuf,
    staged: tempfile::TempDir,
}

#[cfg(target_os = "macos")]
fn prepare_bundle(package: &Path, app: PathBuf) -> Result<Prepared> {
    use std::os::unix::fs::PermissionsExt;
    let mount = tempfile::tempdir()?;
    // Keep the verified copy private and on the same volume until confirmation.
    let staged = tempfile::Builder::new()
        .prefix(".note-update-")
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir_in(app.parent().context("missing Applications directory")?)?;
    let name = app.file_name().unwrap();
    let copy = staged.path().join(name);
    run(Command::new("hdiutil")
        .args(["attach", "-readonly", "-nobrowse", "-mountpoint"])
        .arg(mount.path())
        .arg(package))?;
    let result = run(Command::new("ditto")
        .arg(mount.path().join(name))
        .arg(&copy));
    // Never recursively remove a directory while an image is mounted on it.
    if let Err(error) = run(Command::new("hdiutil")
        .args(["detach", "-force"])
        .arg(mount.path()))
    {
        let _ = mount.keep();
        return Err(error);
    }
    result?;
    run(Command::new("codesign")
        .args(["--verify", "--strict"])
        .arg(&copy))?;
    Ok(Prepared { app, staged })
}

#[cfg(target_os = "macos")]
impl Prepared {
    pub fn install(self) -> Result<PathBuf> {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        let copy = self.staged.path().join(self.app.file_name().unwrap());
        let from = CString::new(copy.as_os_str().as_bytes())?;
        let to = CString::new(self.app.as_os_str().as_bytes())?;
        // On success the temporary directory owns the old bundle instead.
        // SAFETY: both pointers are live NUL-terminated path strings.
        if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_SWAP) } != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(self.app)
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn dropping_prepared_update_preserves_installed_bundle() -> Result<()> {
        let root = tempfile::tempdir()?;
        let app = root.path().join("Note.app");
        fs::create_dir(&app)?;
        fs::write(app.join("version"), "old")?;
        let staged = tempfile::tempdir_in(root.path())?;
        let path = staged.path().to_owned();
        fs::create_dir(path.join("Note.app"))?;
        drop(Prepared {
            app: app.clone(),
            staged,
        });
        assert!(!path.exists());
        assert_eq!(fs::read_to_string(app.join("version"))?, "old");
        Ok(())
    }

    #[test]
    #[ignore = "mounts a temporary disk image with hdiutil"]
    fn dmg_preparation_defers_bundle_swap_until_confirmation() -> Result<()> {
        let root = tempfile::tempdir()?;
        let app = root.path().join("Note.app");
        fs::create_dir(&app)?;
        fs::write(app.join("old"), "old")?;
        let source = root.path().join("source");
        let bundle = source.join("Note.app");
        fs::create_dir_all(bundle.join("Contents/MacOS"))?;
        fs::copy("/usr/bin/true", bundle.join("Contents/MacOS/note"))?;
        fs::write(
            bundle.join("Contents/Info.plist"),
            r#"<plist version="1.0"><dict>
            <key>CFBundleExecutable</key><string>note</string>
            <key>CFBundleIdentifier</key><string>test.note</string>
            <key>CFBundlePackageType</key><string>APPL</string>
        </dict></plist>"#,
        )?;
        run(Command::new("codesign")
            .args(["--force", "--sign", "-"])
            .arg(&bundle))?;
        let dmg = root.path().join("test.dmg");
        run(Command::new("hdiutil")
            .args(["create", "-srcfolder"])
            .arg(source)
            .arg(&dmg))?;
        let prepared = prepare_bundle(&dmg, app.clone())?;
        let staged = prepared.staged.path().to_owned();
        assert!(app.join("old").exists());
        assert!(staged.join("Note.app/Contents/MacOS/note").exists());
        fs::remove_file(dmg)?;
        assert_eq!(prepared.install()?, app);
        assert!(!app.join("old").exists());
        assert!(app.join("Contents/MacOS/note").exists());
        assert!(!staged.exists());
        Ok(())
    }
}
