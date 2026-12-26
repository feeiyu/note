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
            #[cfg(target_os = "macos")]
            Kind::Bundle => replace_bundle(package, &self.path)?,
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
fn replace_bundle(package: &Path, app: &Path) -> Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let mount = tempfile::tempdir()?;
    let staged = tempfile::tempdir_in(app.parent().context("missing Applications directory")?)?;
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
    let from = CString::new(copy.as_os_str().as_bytes())?;
    let to = CString::new(app.as_os_str().as_bytes())?;
    // Swap on the same volume: either the whole signed bundle changes or nothing does.
    // SAFETY: both pointers are live NUL-terminated path strings.
    if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_SWAP) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}
