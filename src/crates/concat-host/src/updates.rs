// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! Which release this is, which releases are out, and putting one of them
//! in this one's place.
//!
//! Every release on GitHub carries a `manifest.json` naming each
//! platform's package with its URL, its size and its SHA-256 - the release
//! workflow writes it. That is what a switch reads: the list of releases
//! comes from GitHub's API, the package for this machine from the chosen
//! release's manifest, and the bytes are checked against the manifest's
//! digest before they are put anywhere, the road the models take (see
//! [`crate::models`]).
//!
//! Only releases from [`FIRST_SWITCHABLE`] on are offered. A release before
//! it has no page to come back up by, so a person who went there would be
//! stranded.
//!
//! How a package goes in place is the platform's affair. Windows runs the
//! installer, which replaces the files once the app has closed. macOS
//! copies the app out of the disk image over the bundle this is running
//! from. An AppImage is written over the file it was started from. A .deb,
//! an .rpm or a pacman package is handed to the desktop's installer. The
//! caller closes the app where that is needed and [`relaunch`] starts the
//! new one.

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;

use concat_core::Halt;

use crate::dirs::AppDirs;
use crate::models;

/// The repository the releases are read from.
pub const REPO: &str = "stegasov13-byte/Concat";

/// The first release with a Version page: the earliest one a person can
/// come back from, so the earliest one offered.
pub const FIRST_SWITCHABLE: Version = Version::new(0, 3, 0);

/// GitHub's list of the repository's releases, newest first. A hundred
/// covers years of releases at this pace.
const RELEASES_URL: &str =
    "https://api.github.com/repos/stegasov13-byte/Concat/releases?per_page=100";

/// A release's number: `0.2.5`. A tag carries a `v` in front of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
    /// The first number.
    pub major: u64,
    /// The second.
    pub minor: u64,
    /// The third.
    pub patch: u64,
}

impl Version {
    /// The version with these three numbers.
    pub const fn new(major: u64, minor: u64, patch: u64) -> Version {
        Version {
            major,
            minor,
            patch,
        }
    }

    /// `0.2.5` or `v0.2.5`. Anything else - a pre-release such as
    /// `v0.3.0-beta.1`, the `nightly` tag, two numbers - is `None`: not a
    /// release a person is offered.
    pub fn parse(text: &str) -> Option<Version> {
        let text = text.trim();
        let text = text.strip_prefix('v').unwrap_or(text);
        let mut parts = text.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next()?.parse().ok()?;
        let patch = parts.next()?.parse().ok()?;
        if parts.next().is_some() {
            return None;
        }
        Some(Version::new(major, minor, patch))
    }

    /// The version this binary was built as: the workspace's.
    pub fn current() -> Version {
        Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or(Version::new(0, 0, 0))
    }

    /// The release's tag: `v0.2.5`.
    pub fn tag(self) -> String {
        format!("v{self}")
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// One release a person can switch to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    /// Its number.
    pub version: Version,
    /// Its tag on GitHub, `v0.2.5`, which names its download folder.
    pub tag: String,
    /// The day it was published, `2026-09-24`; empty when GitHub did not
    /// say.
    pub published: String,
}

/// Reads GitHub's answer to the releases request: the stable releases from
/// [`FIRST_SWITCHABLE`] on, newest first. Drafts and pre-releases are left
/// out, as is anything whose tag is not a plain version.
pub fn releases_from_json(json: &str) -> Result<Vec<Release>, String> {
    let value: serde_json::Value = serde_json::from_str(json)
        .map_err(|error| format!("the release list does not read as JSON: {error}"))?;
    let Some(entries) = value.as_array() else {
        // GitHub answers an object with a message when it refuses: the
        // rate limit, for the most part.
        return Err(format!("GitHub answered: {}", github_message(&value)));
    };
    let mut releases: Vec<Release> = entries
        .iter()
        .filter_map(|entry| {
            let flag = |name: &str| {
                entry
                    .get(name)
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false)
            };
            if flag("draft") || flag("prerelease") {
                return None;
            }
            let tag = entry.get("tag_name")?.as_str()?;
            let version = Version::parse(tag)?;
            if version < FIRST_SWITCHABLE {
                return None;
            }
            let published = entry
                .get("published_at")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .chars()
                .take(10)
                .collect();
            Some(Release {
                version,
                tag: tag.to_owned(),
                published,
            })
        })
        .collect();
    releases.sort_by_key(|r| std::cmp::Reverse(r.version));
    releases.dedup_by(|a, b| a.version == b.version);
    Ok(releases)
}

/// The `message` of a GitHub error body, or the body's first line.
fn github_message(value: &serde_json::Value) -> String {
    value
        .get("message")
        .and_then(serde_json::Value::as_str)
        .map_or_else(
            || value.to_string().chars().take(200).collect(),
            str::to_owned,
        )
}

/// Asks GitHub for the releases; see [`releases_from_json`].
pub fn fetch_releases() -> Result<Vec<Release>, String> {
    releases_from_json(&get_text(RELEASES_URL)?)
}

/// A release newer than this build, with everything an update needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    /// Its number.
    pub version: Version,
    /// The day it was built, `2027-01-02`.
    pub published: String,
    /// What is new in it, a line each, in the language asked for.
    pub notes: Vec<String>,
    /// What to fetch.
    pub package: Package,
}

/// Reads the newest release's manifest: what it offers a build of
/// `current` on this machine, or `None` when it is not newer.
pub fn offer_from_manifest(
    json: &str,
    current: Version,
    (os, arch): (&str, &str),
    kind: PackageKind,
    language: &str,
) -> Result<Option<Offer>, String> {
    let value: serde_json::Value = serde_json::from_str(json)
        .map_err(|error| format!("the release manifest does not read as JSON: {error}"))?;
    let text = |name: &str| value.get(name).and_then(serde_json::Value::as_str);
    let version = text("version")
        .and_then(Version::parse)
        .ok_or_else(|| "the release manifest has no version".to_owned())?;
    if version <= current {
        return Ok(None);
    }
    let package = package_from_manifest(json, os, arch, kind)?;
    // What is run from here comes from this program's own releases.
    if !package
        .url
        .starts_with(&format!("https://github.com/{REPO}/releases/download/"))
    {
        return Err(format!("the package is somewhere else: {}", package.url));
    }
    let notes = value
        .get("notes")
        .and_then(|notes| notes.get(language).or_else(|| notes.get("en")))
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|line| Some(line.as_str()?.to_owned()))
        .collect();
    Ok(Some(Offer {
        version,
        published: text("published").unwrap_or_default().to_owned(),
        notes,
        package,
    }))
}

/// Asks the newest release what it offers this build.
pub fn look(language: &str) -> Result<Option<Offer>, String> {
    let Ok(kind) = installed_as() else {
        return Ok(None);
    };
    offer_from_manifest(
        &get_text(&format!(
            "https://github.com/{REPO}/releases/latest/download/manifest.json"
        ))?,
        Version::current(),
        (std::env::consts::OS, std::env::consts::ARCH),
        kind,
        language,
    )
}

/// Where this build sits among the releases.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// This build is the newest release.
    Latest,
    /// A newer release is out: this one.
    Behind(Version),
    /// This build is newer than any release: a build from the tree.
    Ahead,
    /// No release from [`FIRST_SWITCHABLE`] on is out.
    NoReleases,
}

/// Where `current` sits among `releases`.
pub fn standing(current: Version, releases: &[Release]) -> Standing {
    match releases.iter().map(|release| release.version).max() {
        None => Standing::NoReleases,
        Some(newest) if newest > current => Standing::Behind(newest),
        Some(newest) if newest < current => Standing::Ahead,
        Some(_) => Standing::Latest,
    }
}

/// The kind of package this build was installed from, which is the kind
/// that goes in its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackageKind {
    /// A macOS disk image with the app in it.
    Dmg,
    /// The Windows installer, `Concat-<version>-windows-<arch>-setup.exe`.
    Setup,
    /// The Windows Installer package, `Concat-<version>-windows-<arch>.msi`:
    /// the per-machine install an administrator deploys.
    Msi,
    /// A Linux AppImage: one file, started where it lies.
    AppImage,
    /// A Debian package.
    Deb,
    /// An RPM.
    Rpm,
    /// An Arch package.
    Pacman,
}

impl PackageKind {
    /// The key the release manifest files the package under.
    pub fn key(self) -> &'static str {
        match self {
            PackageKind::Dmg => "dmg",
            PackageKind::Setup => "setup",
            PackageKind::Msi => "msi",
            PackageKind::AppImage => "appimage",
            PackageKind::Deb => "deb",
            PackageKind::Rpm => "rpm",
            PackageKind::Pacman => "pacman",
        }
    }
}

/// Why this build cannot be replaced from here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fixed {
    /// A Flatpak: Flatpak keeps it up to date.
    Flatpak,
    /// A phone: its app store keeps it up to date.
    Store,
    /// Not installed from any package this knows - a build from the tree,
    /// a distribution's own package.
    NotFromPackage,
}

/// How this build was installed, or why it cannot be switched from here.
/// Worked out once: on Linux it reads the package databases.
pub fn installed_as() -> Result<PackageKind, Fixed> {
    static KNOWN: OnceLock<Result<PackageKind, Fixed>> = OnceLock::new();
    *KNOWN.get_or_init(|| {
        if cfg!(target_os = "macos") {
            own_bundle()
                .map(|_| PackageKind::Dmg)
                .ok_or(Fixed::NotFromPackage)
        } else if cfg!(target_os = "windows") {
            let dir = std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(Path::to_path_buf));
            windows_kind(
                dir.as_deref()
                    .is_some_and(|dir| dir.join("unins000.exe").is_file()),
                dir.as_deref().is_some_and(in_program_files),
            )
        } else if cfg!(target_os = "linux") {
            linux_kind(
                std::env::var_os("APPIMAGE").is_some(),
                std::env::var_os("FLATPAK_ID").is_some(),
                Path::new("/var/lib/dpkg/info/concat.list").exists(),
                pacman_has_concat(),
                rpm_has_concat(),
            )
        } else {
            Err(Fixed::Store)
        }
    })
}

/// A Windows install, from where the executable is and what sits beside
/// it. The setup leaves its
/// uninstaller beside the program; the .msi leaves none and always
/// installs under Program Files. Anything else - the portable zip, a build
/// from the tree - came from no installer, and an update from here would
/// put a second copy beside it rather than replace it.
fn windows_kind(uninstaller: bool, program_files: bool) -> Result<PackageKind, Fixed> {
    if uninstaller {
        Ok(PackageKind::Setup)
    } else if program_files {
        Ok(PackageKind::Msi)
    } else {
        Err(Fixed::NotFromPackage)
    }
}

/// Whether `dir` is under one of Windows' Program Files folders.
fn in_program_files(dir: &Path) -> bool {
    ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"]
        .into_iter()
        .filter_map(std::env::var_os)
        .any(|root| dir.starts_with(root))
}

/// A Linux install, from what is on the machine: an AppImage says so in
/// the environment, and a package is in its manager's database.
fn linux_kind(
    appimage: bool,
    flatpak: bool,
    dpkg: bool,
    pacman: bool,
    rpm: bool,
) -> Result<PackageKind, Fixed> {
    if flatpak {
        Err(Fixed::Flatpak)
    } else if appimage {
        Ok(PackageKind::AppImage)
    } else if dpkg {
        Ok(PackageKind::Deb)
    } else if pacman {
        Ok(PackageKind::Pacman)
    } else if rpm {
        Ok(PackageKind::Rpm)
    } else {
        Err(Fixed::NotFromPackage)
    }
}

/// Whether pacman's database lists the `concat` package: a folder named
/// `concat-<version>-<release>` under its local store.
fn pacman_has_concat() -> bool {
    std::fs::read_dir("/var/lib/pacman/local").is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.strip_prefix("concat-")
                .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
        })
    })
}

/// Whether the RPM database lists `concat`. Asked of `rpm` itself, and only
/// where there is a database to ask about.
fn rpm_has_concat() -> bool {
    Path::new("/var/lib/rpm").exists()
        && Command::new("rpm")
            .args(["-q", "concat"])
            .output()
            .is_ok_and(|output| output.status.success())
}

/// One platform's package in a release: what to fetch and what it must
/// hash to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    /// Its file name, `Concat-0.2.5-macos-arm64.dmg`.
    pub file: String,
    /// Where to fetch it.
    pub url: String,
    /// Its size, for the progress bar before the server has said.
    pub bytes: u64,
    /// Its SHA-256 as lowercase hex.
    pub sha256: String,
}

/// The name the manifest gives this machine's architecture: the builds
/// say `arm64` for a Mac and `aarch64` everywhere else.
pub fn manifest_arch(os: &str, arch: &str) -> String {
    match (os, arch) {
        ("macos", "aarch64") => "arm64".to_owned(),
        _ => arch.to_owned(),
    }
}

/// The package of `kind` for `os` on `arch` in a release's manifest.
pub fn package_from_manifest(
    json: &str,
    os: &str,
    arch: &str,
    kind: PackageKind,
) -> Result<Package, String> {
    let value: serde_json::Value = serde_json::from_str(json)
        .map_err(|error| format!("the release manifest does not read as JSON: {error}"))?;
    let entry = value
        .get("binaries")
        .and_then(|binaries| binaries.get(os))
        .and_then(|platform| platform.get(manifest_arch(os, arch)))
        .and_then(|machine| machine.get(kind.key()))
        .ok_or_else(|| format!("the release has no {} package for {os} {arch}", kind.key()))?;
    let text = |name: &str| {
        entry
            .get(name)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| format!("the manifest's package has no {name}"))
    };
    let file = text("file")?;
    // The name goes into a path under the app's own folder, and comes off
    // the network: a name with a folder in it is refused, not honoured.
    if file.is_empty() || file.starts_with('.') || file.contains(['/', '\\']) {
        return Err(format!(
            "the manifest names the package {file:?}, which is not a file name"
        ));
    }
    Ok(Package {
        file,
        url: text("url")?,
        bytes: entry
            .get("bytes")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0),
        sha256: text("sha256")?,
    })
}

/// Where a release's manifest is.
pub fn manifest_url(tag: &str) -> String {
    format!("https://github.com/{REPO}/releases/download/{tag}/manifest.json")
}

/// The package of `kind` for this machine in `release`, from its manifest.
pub fn fetch_package(release: &Release, kind: PackageKind) -> Result<Package, String> {
    package_from_manifest(
        &get_text(&manifest_url(&release.tag))?,
        std::env::consts::OS,
        std::env::consts::ARCH,
        kind,
    )
}

/// Where packages are downloaded to.
pub fn folder(dirs: &AppDirs) -> PathBuf {
    dirs.data.join("updates")
}

/// Fetches `package` into `folder` and checks it against its digest,
/// reporting `(received, total)` bytes as it goes and ending with
/// [`Halt::Cancelled`] when `cancel` is set. One package at a time:
/// whatever an earlier switch left in the folder goes first, but a partial
/// of this same package stays and is resumed.
pub fn download_package(
    package: &Package,
    folder: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<PathBuf, Halt> {
    std::fs::create_dir_all(folder)
        .map_err(|error| format!("could not create {}: {error}", folder.display()))?;
    let partial = folder.join(format!("{}.part", package.file));
    let done = folder.join(&package.file);
    if let Ok(entries) = std::fs::read_dir(folder) {
        for path in entries.flatten().map(|entry| entry.path()) {
            if path != partial {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
    models::download(&package.url, &partial, package.bytes, cancel, progress)?;
    if let Err(error) = models::verify(&partial, &package.sha256) {
        let _ = std::fs::remove_file(&partial);
        return Err(Halt::Failed(error));
    }
    std::fs::rename(&partial, &done)
        .map_err(|error| format!("could not write {}: {error}", done.display()))?;
    Ok(done)
}

/// What [`install`] did, which decides what the app does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Installed {
    /// The installer is running: the app closes so it can finish.
    InstallerRunning,
    /// The new build is in this one's place: the app closes and
    /// [`relaunch`] starts it.
    Replaced,
    /// The package is open in the desktop's installer: the person finishes
    /// there and starts the app again.
    Opened,
}

/// Puts `package`, a file of `kind` already checked against its digest, in
/// this build's place.
pub fn install(package: &Path, kind: PackageKind) -> Result<Installed, String> {
    match kind {
        PackageKind::Setup => {
            Command::new(package)
                .spawn()
                .map_err(|error| format!("could not start {}: {error}", package.display()))?;
            Ok(Installed::InstallerRunning)
        }
        // msiexec asks for the elevation a per-machine package needs, and
        // the package's MajorUpgrade takes the old version out.
        PackageKind::Msi => {
            Command::new("msiexec")
                .arg("/i")
                .arg(package)
                .spawn()
                .map_err(|error| format!("could not start msiexec: {error}"))?;
            Ok(Installed::InstallerRunning)
        }
        PackageKind::Dmg => replace_from_dmg(package),
        PackageKind::AppImage => replace_appimage(package),
        PackageKind::Deb | PackageKind::Rpm | PackageKind::Pacman => {
            run(Command::new("xdg-open").arg(package))?;
            Ok(Installed::Opened)
        }
    }
}

/// The `.app` this process runs from, or `None` for a bare binary.
fn own_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.ancestors()
        .find(|path| path.extension().is_some_and(|extension| extension == "app"))
        .map(Path::to_path_buf)
}

/// Mounts the image, copies the app out of it over this one's bundle, and
/// unmounts. A process not running from a bundle - a build from the tree -
/// gets the image opened in the Finder instead, to drag from as always;
/// so does one whose bundle could not be replaced, with the reason.
fn replace_from_dmg(dmg: &Path) -> Result<Installed, String> {
    let Some(bundle) = own_bundle() else {
        run(Command::new("open").arg(dmg))?;
        return Ok(Installed::Opened);
    };
    let mount = std::env::temp_dir().join(format!("concat-update-{}", std::process::id()));
    run(Command::new("hdiutil")
        .args([
            "attach",
            "-nobrowse",
            "-readonly",
            "-noverify",
            "-mountpoint",
        ])
        .arg(&mount)
        .arg(dmg))?;
    let swapped = swap_bundle(&mount, &bundle);
    let _ = run(Command::new("hdiutil")
        .arg("detach")
        .arg(&mount)
        .arg("-quiet"));
    match swapped {
        Ok(()) => Ok(Installed::Replaced),
        Err(error) => {
            let _ = run(Command::new("open").arg(dmg));
            Err(error)
        }
    }
}

/// Whether the app in `bundle` is whole and starts: its signature holds,
/// and its program says which version it is. The program and every library
/// it links are loaded for that.
fn starts(bundle: &Path) -> Result<(), String> {
    run(Command::new("codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(bundle))?;
    run(Command::new(bundle.join("Contents/MacOS/concat")).arg("--version"))
}

/// Where the build an update took the place of waits until the new one has
/// started.
fn retired(bundle: &Path) -> PathBuf {
    bundle.with_extension("app.old")
}

/// Where a new build that did not start is put out of the way.
fn failed(bundle: &Path) -> PathBuf {
    bundle.with_extension("app.failed")
}

/// The file a build that an update put in place writes once it is up.
fn arrival(dirs: &AppDirs) -> PathBuf {
    folder(dirs).join("started")
}

/// This build is up: says so to [`relaunch`]'s watch, and clears away what
/// its update left.
pub fn arrived(dirs: &AppDirs) {
    let folder = folder(dirs);
    if !folder.is_dir() {
        return;
    }
    if let Err(error) = std::fs::write(arrival(dirs), Version::current().to_string()) {
        log::warn!("update: could not say that this build is up: {error}");
        return;
    }
    if let Some(bundle) = own_bundle() {
        for left in [retired(&bundle), failed(&bundle)] {
            let _ = std::fs::remove_dir_all(left);
        }
    }
    for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|end| end == "dmg") {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// The app in `mount` copied beside `bundle`, then swapped in once it was
/// seen to start; the old bundle is put back if the swap fails halfway, and
/// kept beside it until the new one is up.
fn swap_bundle(mount: &Path, bundle: &Path) -> Result<(), String> {
    let fresh = std::fs::read_dir(mount)
        .map_err(|error| format!("could not read the disk image: {error}"))?
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|extension| extension == "app"))
        .ok_or_else(|| "the disk image holds no app".to_owned())?;
    let staged = bundle.with_extension("app.new");
    let retired = retired(bundle);
    let _ = std::fs::remove_dir_all(&staged);
    let _ = std::fs::remove_dir_all(&retired);
    // ditto, not a copy of our own: it keeps the bundle's signature,
    // its links and its resource forks as the Finder would.
    run(Command::new("ditto").arg(&fresh).arg(&staged))?;
    // The bundle came off the network, and Gatekeeper would refuse an
    // unsigned one for that - the README's own advice for a first install.
    let _ = run(Command::new("xattr")
        .args(["-dr", "com.apple.quarantine"])
        .arg(&staged));
    if let Err(error) = starts(&staged) {
        let _ = std::fs::remove_dir_all(&staged);
        return Err(format!("the new app does not start: {error}"));
    }
    std::fs::rename(bundle, &retired)
        .map_err(|error| format!("could not move {} aside: {error}", bundle.display()))?;
    if let Err(error) = std::fs::rename(&staged, bundle) {
        let _ = std::fs::rename(&retired, bundle);
        let _ = std::fs::remove_dir_all(&staged);
        return Err(format!("could not put the new app in place: {error}"));
    }
    Ok(())
}

/// Writes the new AppImage over the file this one was started from, which
/// the environment names; the launcher entries that point at it keep
/// working.
fn replace_appimage(package: &Path) -> Result<Installed, String> {
    let target = std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .ok_or_else(|| "this is not running as an AppImage".to_owned())?;
    let mut staged = target.clone().into_os_string();
    staged.push(".new");
    let staged = PathBuf::from(staged);
    std::fs::copy(package, &staged)
        .map_err(|error| format!("could not write {}: {error}", staged.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))
            .map_err(|error| format!("could not mark {} executable: {error}", staged.display()))?;
    }
    std::fs::rename(&staged, &target)
        .map_err(|error| format!("could not replace {}: {error}", target.display()))?;
    Ok(Installed::Replaced)
}

/// Starts the new bundle `$0` once the process `$3` is gone, and waits for
/// it to write `$2`. When it has not within `$4` seconds and is not running
/// either, the old one, `$1`, is put back and started, and the new one is
/// left at `$5`. It only moves things: [`arrived`] clears them away.
const WATCH: &str = r#"
i=0
while kill -0 "$3" 2>/dev/null && [ $i -lt 120 ]; do sleep 0.5; i=$((i+1)); done
open -n "$0"
i=0
while [ $i -lt "$4" ]; do
  [ -f "$2" ] && exit 0
  sleep 1
  i=$((i+1))
done
ps -axo command= | grep -F -- "$0/Contents/MacOS/" | grep -v -F grep >/dev/null && exit 0
[ -d "$1" ] || exit 1
mv "$0" "$5" && mv "$1" "$0"
open -n "$0"
"#;

/// Starts the build now in place once this one has quit, and the one before
/// it again when the new one does not come up; see [`arrived`]. Nothing on
/// Windows, where the installer offers to start the app itself.
pub fn relaunch(dirs: &AppDirs) -> Result<(), String> {
    if cfg!(target_os = "macos") {
        let bundle = own_bundle().ok_or_else(|| "not running from an app bundle".to_owned())?;
        let _ = std::fs::remove_file(arrival(dirs));
        let _ = std::fs::remove_dir_all(failed(&bundle));
        detach(
            Command::new("sh")
                .args(["-c", WATCH])
                .arg(&bundle)
                .arg(retired(&bundle))
                .arg(arrival(dirs))
                .arg(std::process::id().to_string())
                .arg("90")
                .arg(failed(&bundle)),
        )
    } else if cfg!(target_os = "linux") {
        let target = std::env::var_os("APPIMAGE")
            .map(PathBuf::from)
            .or_else(|| std::env::current_exe().ok())
            .ok_or_else(|| "could not tell what to start".to_owned())?;
        detach(
            Command::new("sh")
                .args(["-c", "sleep 1; exec \"$0\""])
                .arg(target),
        )
    } else {
        Ok(())
    }
}

/// Starts this build again, on `project` when one was open, so a setting
/// read only at launch - drawing on the GPU or in software - takes hold.
/// The caller saves, closes the project and quits; the new process opens
/// it once this one has let go of its lock. A Mac's app is started from
/// its bundle, so the Dock shows the one Concat; a build from the tree,
/// Linux and Windows start the executable itself. Nothing on a phone.
pub fn restart(project: Option<&Path>) -> Result<(), String> {
    if cfg!(target_os = "android") {
        return Err("a phone's app is started from its launcher".to_owned());
    }
    let mut args: Vec<std::ffi::OsString> = Vec::new();
    if let Some(project) = project {
        args.push("--project".into());
        args.push(project.into());
    }
    if cfg!(target_os = "macos")
        && let Some(bundle) = own_bundle()
    {
        return detach(
            Command::new("sh")
                .args(["-c", "sleep 1; exec open -n \"$0\" --args \"$@\""])
                .arg(bundle)
                .args(&args),
        );
    }
    let target = std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok())
        .ok_or_else(|| "could not tell what to start".to_owned())?;
    if cfg!(windows) {
        // The project is saved and its lock let go before this is called,
        // so the new window can open it straight away.
        return detach(Command::new(target).args(&args));
    }
    detach(
        Command::new("sh")
            .args(["-c", "sleep 1; exec \"$0\" \"$@\""])
            .arg(target)
            .args(&args),
    )
}

/// Runs a command to its end and reads its failure off standard error.
fn run(command: &mut Command) -> Result<(), String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let output = command
        .output()
        .map_err(|error| format!("could not run {program}: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&output.stderr);
    let said = said.trim();
    Err(if said.is_empty() {
        format!("{program} failed ({})", output.status)
    } else {
        format!("{program} failed: {said}")
    })
}

/// Starts a command and lets it go, with no pipes back to this process.
fn detach(command: &mut Command) -> Result<(), String> {
    let program = command.get_program().to_string_lossy().into_owned();
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("could not start {program}: {error}"))
}

/// One GET, read whole as text. GitHub wants a user agent and says so with
/// a 403 otherwise.
fn get_text(url: &str) -> Result<String, String> {
    let agent = format!("Concat/{}", Version::current());
    let response = crate::net::get(
        url,
        std::time::Duration::from_secs(20),
        std::time::Duration::from_secs(30),
        crate::net::Trust::Shipped,
        &|request| {
            request
                .set("User-Agent", &agent)
                .set("Accept", "application/vnd.github+json")
        },
    )
    .map_err(|failure| {
        let crate::net::Failure {
            error,
            cause,
            proxy,
        } = *failure;
        match error {
            ureq::Error::Status(code, response) => {
                let body = response.into_string().unwrap_or_default();
                let said = serde_json::from_str::<serde_json::Value>(&body)
                    .map(|value| github_message(&value))
                    .unwrap_or_else(|_| body.chars().take(200).collect());
                format!("{url} answered {code}: {said}")
            }
            other => {
                let through = proxy
                    .map(|proxy| format!(" (through the proxy {proxy})"))
                    .unwrap_or_default();
                format!(
                    "{url} did not answer: {}{through}: {other}",
                    cause.describe()
                )
            }
        }
    })?;
    response
        .into_string()
        .map_err(|error| format!("{url} was cut short: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_newer_release_of_our_own_is_offered() {
        let manifest = |version: &str, repo: &str| {
            format!(
                r#"{{"version":"{version}","published":"2027-01-02",
                "notes":{{"en":["New"],"ru":["Новое","Ещё"]}},
                "binaries":{{"macos":{{"x86_64":{{"dmg":{{"file":"T.dmg",
                "url":"https://github.com/{repo}/releases/download/v{version}/T.dmg",
                "bytes":5,"sha256":"ab"}}}}}}}}}}"#
            )
        };
        let read = |json: &str, language: &str| {
            let here = Version::new(0, 3, 0);
            offer_from_manifest(json, here, ("macos", "x86_64"), PackageKind::Dmg, language)
        };
        assert_eq!(read(&manifest("0.3.0", REPO), "ru"), Ok(None));
        assert_eq!(read(&manifest("0.2.9", REPO), "ru"), Ok(None));
        let offer = read(&manifest("0.3.1", REPO), "ru")
            .expect("it reads")
            .expect("it is newer");
        assert_eq!(offer.version, Version::new(0, 3, 1));
        assert_eq!(offer.notes, ["Новое", "Ещё"]);
        assert_eq!(offer.package.bytes, 5);
        let other = read(&manifest("0.3.1", REPO), "fr").expect("it reads");
        assert_eq!(other.expect("newer").notes, ["New"]);
        assert!(read(&manifest("0.3.1", "someone/else"), "ru").is_err());
        assert!(read("{}", "ru").is_err());
    }

    /// A bundle whose program is a script that ends with `status`.
    #[cfg(target_os = "macos")]
    fn app(at: &Path, says: &str, status: u8) {
        use std::os::unix::fs::PermissionsExt;
        let program = at.join("Contents/MacOS/concat");
        std::fs::create_dir_all(program.parent().expect("a folder")).expect("a folder");
        std::fs::write(
            at.join("Contents/Info.plist"),
            r#"<?xml version="1.0"?><plist version="1.0"><dict>
            <key>CFBundleExecutable</key><string>concat</string>
            <key>CFBundleIdentifier</key><string>test.tarvelo</string>
            </dict></plist>"#,
        )
        .expect("a plist");
        std::fs::write(&program, format!("#!/bin/sh\necho {says}\nexit {status}\n"))
            .expect("a program");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
            .expect("it runs");
        run(Command::new("codesign")
            .args(["--force", "-s", "-"])
            .arg(at))
        .expect("signed");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_app_that_starts_takes_the_place_and_one_that_does_not_is_refused() {
        let folder = tempfile::tempdir().expect("a folder");
        let image = folder.path().join("image");
        let bundle = folder.path().join("Tarvelo Studio.app");
        app(&bundle, "old", 0);
        let said = |bundle: &Path| {
            std::fs::read_to_string(bundle.join("Contents/MacOS/concat")).expect("a program")
        };

        app(&image.join("Tarvelo Studio.app"), "broken", 1);
        assert!(swap_bundle(&image, &bundle).is_err());
        assert!(said(&bundle).contains("old"));
        assert!(!bundle.with_extension("app.new").exists());

        std::fs::remove_dir_all(&image).expect("gone");
        app(&image.join("Tarvelo Studio.app"), "new", 0);
        swap_bundle(&image, &bundle).expect("swapped");
        assert!(said(&bundle).contains("new"));
        // The one before it is there until the new one is up.
        assert!(said(&retired(&bundle)).contains("old"));
    }

    #[test]
    fn a_version_reads_a_tag_and_orders_by_its_numbers() {
        assert_eq!(Version::parse("v0.2.5"), Some(Version::new(0, 2, 5)));
        assert_eq!(Version::parse("0.2.5"), Some(Version::new(0, 2, 5)));
        assert_eq!(Version::parse(" v1.0.0 "), Some(Version::new(1, 0, 0)));
        for not_a_release in ["v0.3.0-beta.1", "nightly", "0.2", "0.2.5.1", "", "v"] {
            assert_eq!(Version::parse(not_a_release), None, "{not_a_release:?}");
        }
        // By number, not by text: ten comes after nine.
        assert!(Version::new(0, 2, 10) > Version::new(0, 2, 9));
        assert!(Version::new(0, 3, 0) > Version::new(0, 2, 99));
        assert!(Version::new(1, 0, 0) > Version::new(0, 9, 9));
        assert_eq!(Version::new(0, 2, 5).to_string(), "0.2.5");
        assert_eq!(Version::new(0, 2, 5).tag(), "v0.2.5");
        assert!(Version::current() >= Version::new(0, 2, 4));
    }

    const RELEASES: &str = r#"[
        {"tag_name": "nightly", "draft": false, "prerelease": true, "published_at": "2026-10-03T01:00:00Z"},
        {"tag_name": "v0.3.2", "draft": true, "prerelease": false, "published_at": null},
        {"tag_name": "v0.4.0-beta.1", "draft": false, "prerelease": true, "published_at": "2026-10-02T12:00:00Z"},
        {"tag_name": "v0.3.0", "draft": false, "prerelease": false, "published_at": "2026-09-28T09:30:00Z"},
        {"tag_name": "v0.3.1", "draft": false, "prerelease": false, "published_at": "2026-10-01T17:34:02Z"},
        {"tag_name": "v0.2.9", "draft": false, "prerelease": false, "published_at": "2026-09-24T17:34:02Z"},
        {"tag_name": "v0.3.1", "draft": false, "prerelease": false, "published_at": "2026-10-01T17:34:02Z"}
    ]"#;

    #[test]
    fn the_list_keeps_stable_releases_from_the_first_switchable_newest_first() {
        let releases = releases_from_json(RELEASES).expect("reads");
        let versions: Vec<String> = releases
            .iter()
            .map(|release| release.version.to_string())
            .collect();
        assert_eq!(versions, ["0.3.1", "0.3.0"]);
        assert_eq!(releases[0].tag, "v0.3.1");
        assert_eq!(releases[0].published, "2026-10-01");
        assert_eq!(releases[1].published, "2026-09-28");
        assert!(releases_from_json("[]").expect("reads").is_empty());
    }

    #[test]
    fn a_refusal_from_github_is_read_out_in_its_own_words() {
        let error = releases_from_json(r#"{"message": "API rate limit exceeded for 1.2.3.4."}"#)
            .expect_err("refused");
        assert!(error.contains("rate limit"), "{error}");
        assert!(releases_from_json("not json").is_err());
    }

    #[test]
    fn standing_says_where_this_build_sits() {
        let releases = releases_from_json(RELEASES).expect("reads");
        assert_eq!(
            standing(Version::new(0, 3, 0), &releases),
            Standing::Behind(Version::new(0, 3, 1))
        );
        assert_eq!(standing(Version::new(0, 3, 1), &releases), Standing::Latest);
        assert_eq!(standing(Version::new(0, 3, 2), &releases), Standing::Ahead);
        assert_eq!(standing(Version::new(0, 3, 1), &[]), Standing::NoReleases);
    }

    const MANIFEST: &str = r#"{
        "schema": 2, "version": "0.2.6", "tag": "v0.2.6",
        "binaries": {
            "macos": {"arm64": {"dmg": {"file": "Concat-0.2.6-macos-arm64.dmg", "url": "https://example.test/arm64.dmg", "bytes": 59456586, "sha256": "26cc"}}},
            "linux": {"x86_64": {"appimage": {"file": "Concat-0.2.6-linux-x86_64.AppImage", "url": "https://example.test/x.AppImage", "bytes": 1, "sha256": "5c75"},
                                 "deb": {"file": "../evil.deb", "url": "https://example.test/evil", "bytes": 1, "sha256": "00"}}},
            "windows": {"aarch64": {"setup": {"file": "Concat-0.2.6-windows-aarch64-setup.exe", "url": "https://example.test/setup.exe", "sha256": "7042"}}}
        }
    }"#;

    #[test]
    fn the_package_is_found_by_platform_architecture_and_kind() {
        let mac =
            package_from_manifest(MANIFEST, "macos", "aarch64", PackageKind::Dmg).expect("a Mac's");
        assert_eq!(mac.file, "Concat-0.2.6-macos-arm64.dmg");
        assert_eq!(mac.bytes, 59456586);
        assert_eq!(mac.sha256, "26cc");
        let appimage = package_from_manifest(MANIFEST, "linux", "x86_64", PackageKind::AppImage)
            .expect("an AppImage");
        assert_eq!(appimage.url, "https://example.test/x.AppImage");
        // A size the manifest leaves out is zero, not a refusal.
        let setup = package_from_manifest(MANIFEST, "windows", "aarch64", PackageKind::Setup)
            .expect("an installer");
        assert_eq!(setup.bytes, 0);
        let missing = package_from_manifest(MANIFEST, "windows", "x86_64", PackageKind::Setup)
            .expect_err("no x86_64 Windows build in this manifest");
        assert!(
            missing.contains("no setup package for windows x86_64"),
            "{missing}"
        );
        // A file name with a folder in it is not a file name.
        let evil = package_from_manifest(MANIFEST, "linux", "x86_64", PackageKind::Deb)
            .expect_err("refused");
        assert!(evil.contains("not a file name"), "{evil}");
    }

    #[test]
    fn the_manifest_names_a_mac_arm64_and_everything_else_aarch64() {
        assert_eq!(manifest_arch("macos", "aarch64"), "arm64");
        assert_eq!(manifest_arch("macos", "x86_64"), "x86_64");
        assert_eq!(manifest_arch("linux", "aarch64"), "aarch64");
        assert_eq!(manifest_arch("windows", "aarch64"), "aarch64");
    }

    #[test]
    fn a_linux_install_is_told_by_what_is_on_the_machine() {
        assert_eq!(
            linux_kind(true, false, false, false, false),
            Ok(PackageKind::AppImage)
        );
        assert_eq!(
            linux_kind(false, false, true, false, false),
            Ok(PackageKind::Deb)
        );
        assert_eq!(
            linux_kind(false, false, false, true, false),
            Ok(PackageKind::Pacman)
        );
        assert_eq!(
            linux_kind(false, false, false, false, true),
            Ok(PackageKind::Rpm)
        );
        // A Flatpak is a Flatpak whatever else the environment says.
        assert_eq!(
            linux_kind(true, true, true, false, false),
            Err(Fixed::Flatpak)
        );
        assert_eq!(
            linux_kind(false, false, false, false, false),
            Err(Fixed::NotFromPackage)
        );
        // The setup's uninstaller wins even under Program Files,
        // where an administrator's run of the setup also puts it; the .msi
        // is the Program Files install without one; the portable zip is
        // neither.
        assert_eq!(windows_kind(true, false), Ok(PackageKind::Setup));
        assert_eq!(windows_kind(true, true), Ok(PackageKind::Setup));
        assert_eq!(windows_kind(false, true), Ok(PackageKind::Msi));
        assert_eq!(windows_kind(false, false), Err(Fixed::NotFromPackage));
        for kind in [
            PackageKind::Dmg,
            PackageKind::Setup,
            PackageKind::Msi,
            PackageKind::AppImage,
            PackageKind::Deb,
            PackageKind::Rpm,
            PackageKind::Pacman,
        ] {
            assert!(!kind.key().is_empty());
        }
        assert_eq!(
            manifest_url("v0.2.6"),
            "https://github.com/stegasov13-byte/Concat/releases/download/v0.2.6/manifest.json"
        );
    }

    #[test]
    fn the_updates_folder_hangs_off_the_data_directory() {
        let dirs = AppDirs::under(Path::new("/tmp/concat-updates-test"));
        assert_eq!(folder(&dirs), Path::new("/tmp/concat-updates-test/updates"));
    }
}
