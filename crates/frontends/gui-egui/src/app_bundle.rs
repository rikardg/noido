//! The macOS app bundle, `noido.app`, as files on disk: the `Info.plist`
//! text, reading its identity back, and writing the bundle. Pure file work,
//! so it is tested on every platform.

#![allow(
    clippy::disallowed_methods,
    reason = "at launch or for --install, before any window"
)]
// Off macOS only the tests reach most of this.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use std::path::{Path, PathBuf};

use noido_macos::types;

/// The bundle identifier Launch Services knows noido by.
pub const IDENTIFIER: &str = "io.github.rikardg.noido";

/// The bundle's directory name.
pub const APP_NAME: &str = "noido.app";

/// The bundle's icon, `Contents/Resources/noido.icns`, rendered by build.rs
/// from `assets/noido.svg`.
const ICON_FILE: &str = "noido.icns";
const ICON: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/noido.icns"));
/// noido's licence and the notices its libraries and fonts ask a binary
/// to carry, as `Contents/Resources/LICENSE` and `THIRD-PARTY.md`.
const LICENCE: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../LICENSE"));
const NOTICES: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../THIRD-PARTY.md"
));

/// The `Info.plist` of a bundle holding noido `version`: a viewer for PDFs,
/// comics, EPUB and markdown (ranked below the default) and the owner of the
/// `noido` URL scheme. Plain text is not claimed.
///
/// The CBZ type is noido's to export. Markdown's is imported: macOS doesn't
/// declare it, and another app's own declaration wins over this one.
///
/// `version` is the full one, commit included (`0.1.0+69fa5bc6`). macOS
/// gets only the numbers before the `+`; the full version goes in a key of
/// noido's own.
///
/// `binary` is the [`fingerprint`] of the binary the bundle was built from,
/// before it was signed: two builds of one commit have the same version, and
/// signing changes the copy, so nothing else tells them apart.
pub fn info_plist(version: &str, binary: &str) -> String {
    let numbers = version.split('+').next().unwrap_or(version);
    let claims: String = [
        ("PDF document", types::PDF),
        ("Comic book archive", types::CBZ),
        ("EPUB book", types::EPUB),
        ("Markdown document", types::MARKDOWN),
    ]
    .map(|(name, identifier)| {
        format!(
            "<dict>
<key>CFBundleTypeName</key><string>{name}</string>
<key>CFBundleTypeRole</key><string>Viewer</string>
<key>LSHandlerRank</key><string>Alternate</string>
<key>LSItemContentTypes</key><array><string>{identifier}</string></array>
</dict>
"
        )
    })
    .concat();
    let (cbz, markdown, plain_text) = (types::CBZ, types::MARKDOWN, types::PLAIN_TEXT);
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
<key>CFBundleExecutable</key><string>noido</string>
<key>CFBundleIdentifier</key><string>{IDENTIFIER}</string>
<key>CFBundleName</key><string>noido</string>
<key>CFBundleDisplayName</key><string>noido</string>
<key>CFBundleIconFile</key><string>noido</string>
<key>CFBundleShortVersionString</key><string>{numbers}</string>
<key>NoidoVersion</key><string>{version}</string>
<key>NoidoBinary</key><string>{binary}</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>LSMinimumSystemVersion</key><string>11.0</string>
<key>CFBundleDocumentTypes</key>
<array>
{claims}</array>
<key>UTExportedTypeDeclarations</key>
<array>
<dict>
<key>UTTypeIdentifier</key><string>{cbz}</string>
<key>UTTypeDescription</key><string>Comic book archive</string>
<key>UTTypeConformsTo</key><array><string>public.zip-archive</string></array>
<key>UTTypeTagSpecification</key><dict>
<key>public.filename-extension</key><array><string>cbz</string></array>
<key>public.mime-type</key><string>application/vnd.comicbook+zip</string>
</dict>
</dict>
</array>
<key>UTImportedTypeDeclarations</key>
<array>
<dict>
<key>UTTypeIdentifier</key><string>{markdown}</string>
<key>UTTypeDescription</key><string>Markdown document</string>
<key>UTTypeConformsTo</key><array><string>{plain_text}</string></array>
<key>UTTypeTagSpecification</key><dict>
<key>public.filename-extension</key><array><string>md</string><string>markdown</string></array>
<key>public.mime-type</key><string>text/markdown</string>
</dict>
</dict>
</array>
<key>CFBundleURLTypes</key>
<array>
<dict>
<key>CFBundleURLName</key><string>noido</string>
<key>CFBundleURLSchemes</key><array><string>noido</string></array>
</dict>
</array>
</dict>
</plist>
"#
    )
}

/// What an installed bundle says about itself.
#[derive(Debug, PartialEq)]
pub struct Identity {
    pub identifier: String,
    pub version: String,
    /// The [`fingerprint`] of the binary it was built from; an older bundle
    /// has none.
    pub binary: Option<String>,
}

/// The identifier and version in a plist's top-level dict; `None` when it
/// is not XML or lacks either. The version is the full one when the bundle
/// has it, as an older bundle doesn't.
pub fn identity(plist_xml: &str) -> Option<Identity> {
    // Tools that rewrite a plist add a DOCTYPE.
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(plist_xml, options).ok()?;
    let dict = doc
        .root_element()
        .children()
        .find(|n| n.has_tag_name("dict"))?;
    let value = |key: &str| {
        let mut elements = dict.children().filter(|n| n.is_element());
        while let Some(k) = elements.next() {
            let v = elements.next()?;
            if k.has_tag_name("key") && k.text() == Some(key) && v.has_tag_name("string") {
                return v.text().map(str::to_owned);
            }
        }
        None
    };
    Some(Identity {
        identifier: value("CFBundleIdentifier")?,
        version: value("NoidoVersion").or_else(|| value("CFBundleShortVersionString"))?,
        binary: value("NoidoBinary"),
    })
}

/// The blake3 hash of the file at `path`, in hex.
fn fingerprint(path: &Path) -> Result<String, String> {
    let mut hasher = blake3::Hasher::new();
    std::fs::File::open(path)
        .and_then(|file| hasher.update_reader(file).map(|_| ()))
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    Ok(hasher.finalize().to_hex().to_string())
}

/// The identity of the bundle at `app`, `None` when its plist is unreadable.
pub fn read_identity(app: &Path) -> Option<Identity> {
    identity(&std::fs::read_to_string(app.join("Contents/Info.plist")).ok()?)
}

/// The hint for a terminal `noido` when the installed noido.app is noido's
/// at another version than `this_version`.
pub fn stale_hint(installed: Option<&Identity>, this_version: &str) -> Option<String> {
    let installed =
        installed.filter(|i| i.identifier == IDENTIFIER && i.version != this_version)?;
    // Without a commit: from before the bundle carried its full version.
    let which = if installed.version.contains('+') {
        format!("version {}", installed.version)
    } else {
        format!("an older build ({})", installed.version)
    };
    Some(format!(
        "noido.app in ~/Applications is {which}, this is {this_version}; noido --install updates it"
    ))
}

/// The hint for a launch of `exe`, noido `version`, by a user whose home is
/// `home`: none for noido.app itself, which is no terminal launch.
pub fn hint_if_stale(exe: &Path, home: &Path, version: &str) -> Option<String> {
    if bundle_of(exe).is_some() {
        return None;
    }
    let installed = read_identity(&home.join("Applications").join(APP_NAME));
    stale_hint(installed.as_ref(), version)
}

/// Writes a bundle at `app`, where nothing is yet: the plist, the icon, the
/// licence and third-party notices, and a copy of `exe` (never a link) as
/// `Contents/MacOS/noido`.
pub fn write_bundle(exe: &Path, app: &Path, version: &str) -> Result<(), String> {
    let fail =
        |what: &str, path: &Path, e: std::io::Error| format!("{what} {}: {e}", path.display());
    let macos = app.join("Contents/MacOS");
    std::fs::create_dir_all(&macos).map_err(|e| fail("cannot create", &macos, e))?;
    // First without a fingerprint, so an unfinished bundle is known for
    // noido's own.
    let plist = app.join("Contents/Info.plist");
    let write_plist = |binary: &str| {
        std::fs::write(&plist, info_plist(version, binary))
            .map_err(|e| fail("cannot write", &plist, e))
    };
    write_plist("")?;
    let target = macos.join("noido");
    std::fs::copy(exe, &target)
        .map_err(|e| format!("cannot copy {} to {}: {e}", exe.display(), target.display()))?;
    // The copy's own bytes, before anything changes them.
    write_plist(&fingerprint(&target)?)?;
    let resources = app.join("Contents/Resources");
    std::fs::create_dir_all(&resources).map_err(|e| fail("cannot create", &resources, e))?;
    let icon = resources.join(ICON_FILE);
    std::fs::write(&icon, ICON).map_err(|e| fail("cannot write", &icon, e))?;
    for (name, text) in [("LICENSE", LICENCE), ("THIRD-PARTY.md", NOTICES)] {
        let path = resources.join(name);
        std::fs::write(&path, text).map_err(|e| fail("cannot write", &path, e))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| fail("cannot make executable", &target, e))?;
    }
    // Once writable: a read-only file keeps its attributes.
    #[cfg(target_os = "macos")]
    remove_quarantine(&target)?;
    Ok(())
}

/// Takes the quarantine a downloaded noido passes on to its copy off the
/// file at `path`: the user has run the binary already, and macOS would
/// stop the app built from it. Other attributes stay.
#[cfg(target_os = "macos")]
fn remove_quarantine(path: &Path) -> Result<(), String> {
    match rustix::fs::removexattr(path, "com.apple.quarantine") {
        Ok(()) | Err(rustix::io::Errno::NOATTR) => Ok(()),
        Err(e) => Err(format!(
            "cannot take the quarantine off {}: {e}",
            path.display()
        )),
    }
}

/// The `X.app` when `exe` is `X.app/Contents/MacOS/<name>`, judged by the
/// path's components alone.
pub fn bundle_of(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let app = contents.parent()?;
    let is = |p: &Path, name: &str| p.file_name().is_some_and(|n| n == name);
    let is_app = app.extension().is_some_and(|e| e == "app") && app.file_stem().is_some();
    (is(macos, "MacOS") && is(contents, "Contents") && is_app).then(|| app.to_path_buf())
}

/// Whether `dir` is in a temporary location, where a bundle would vanish.
pub fn in_temp_dir(dir: &Path) -> bool {
    let dir = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
    let temp = std::env::temp_dir();
    let temp = temp.canonicalize().unwrap_or(temp);
    dir.starts_with(&temp)
        || [
            "/tmp",
            "/private/tmp",
            "/var/folders",
            "/private/var/folders",
        ]
        .iter()
        .any(|t| dir.starts_with(t))
}

/// The program that signs a bundle.
pub const CODESIGN: &str = "codesign";

/// Signs `app` ad hoc: macOS won't run an unsigned arm64 binary.
pub fn sign(app: &Path, codesign: &str) -> Result<(), String> {
    let signed = std::process::Command::new(codesign)
        .args(["-s", "-", "--force"])
        .arg(app)
        .output()
        .map_err(|e| format!("cannot run {codesign}: {e}"))?;
    if signed.status.success() {
        Ok(())
    } else {
        let why = String::from_utf8_lossy(&signed.stderr);
        Err(format!(
            "{codesign} failed ({}): {}",
            signed.status,
            why.trim()
        ))
    }
}

/// Where noido.app is built, beside its place: hidden, and no `.app`, so
/// neither Finder nor Launch Services takes it for one.
const STAGING: &str = ".noido-install";

/// Builds and signs the bundle beside `app`, then puts it in place of
/// whatever is there. On an error `app` is as it was, and nothing is left
/// beside it. Returns notes on what went wrong once it was in place.
pub fn replace_bundle(
    exe: &Path,
    app: &Path,
    version: &str,
    codesign: &str,
) -> Result<Vec<String>, String> {
    let new = app.with_file_name(STAGING);
    match found(&new) {
        Found::Missing => {}
        // Left by an interrupted install.
        Found::Ours(_) => std::fs::remove_dir_all(&new)
            .map_err(|e| format!("cannot remove {}: {e}", new.display()))?,
        Found::Foreign => {
            return Err(format!(
                "{} is in the way, perhaps from an interrupted install; remove it and try again",
                new.display()
            ));
        }
    }
    let done = write_bundle(exe, &new, version)
        .and_then(|()| sign(&new, codesign))
        .and_then(|()| {
            put_in_place(&new, app)
                .map_err(|e| format!("cannot put the new {} in place: {e}", app.display()))
        });
    if let Err(e) = done {
        // The error to report is the first one; the next install tries again.
        let _ = std::fs::remove_dir_all(&new);
        return Err(e);
    }
    // The old app is there now, if there was one.
    match std::fs::remove_dir_all(&new) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Ok(vec![format!(
            "The old app is left in {}: {e}",
            new.display()
        )]),
        _ => Ok(Vec::new()),
    }
}

/// Moves `new` to `app`; what was at `app` changes places with it, in one
/// step, so there is an app there all the time.
fn put_in_place(new: &Path, app: &Path) -> std::io::Result<()> {
    if std::fs::symlink_metadata(app).is_err() {
        return std::fs::rename(new, app);
    }
    #[cfg(target_os = "macos")]
    {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        Ok(renameat_with(CWD, new, CWD, app, RenameFlags::EXCHANGE)?)
    }
    // Only tests come here.
    #[cfg(not(target_os = "macos"))]
    {
        std::fs::remove_dir_all(app)?;
        std::fs::rename(new, app)
    }
}

/// Whether `exe` lies inside `app`: writing the bundle would delete it.
fn runs_from(exe: &Path, app: &Path) -> bool {
    let app = app.canonicalize().unwrap_or_else(|_| app.to_path_buf());
    exe.starts_with(app)
}

/// An error when `exe` runs from `app`.
fn refuse_running_app(exe: &Path, app: &Path) -> Result<(), String> {
    if runs_from(exe, app) {
        return Err(format!(
            "cannot replace {}, the app it is running from",
            app.display()
        ));
    }
    Ok(())
}

/// Builds `dir/noido.app` from the running binary and signs it.
#[cfg(target_os = "macos")]
pub fn app_bundle(dir: &Path) -> Result<(), String> {
    if in_temp_dir(dir) {
        return Err(format!(
            "{} is in a temporary directory, where macOS won't run apps",
            dir.display()
        ));
    }
    let exe = std::env::current_exe()
        .and_then(|e| e.canonicalize())
        .map_err(|e| format!("cannot find the running binary: {e}"))?;
    let app = dir.join(APP_NAME);
    refuse_running_app(&exe, &app)?;
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    for note in replace_bundle(&exe, &app, env!("NOIDO_VERSION"), CODESIGN)? {
        eprintln!("{note}");
    }
    println!("{}", app.display());
    Ok(())
}

/// Launch Services' command line tool.
pub const LSREGISTER: &str = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";

/// Where things are: the two Applications folders, the binary to copy
/// and its version.
pub struct Places {
    pub user_apps: PathBuf,
    pub system_apps: PathBuf,
    pub exe: PathBuf,
    pub version: String,
}

/// One change to the system.
#[derive(Debug, PartialEq)]
pub enum Step {
    /// Remove the bundle; `version` is the one found there.
    Remove {
        app: PathBuf,
        version: Option<String>,
    },
    /// Build the bundle, sign it and put it in place. `replaces` is the
    /// version of the app there now; the same version is another binary's.
    Write {
        app: PathBuf,
        exe: PathBuf,
        version: String,
        replaces: Option<String>,
    },
    Register(PathBuf),
    Unregister(PathBuf),
}

/// What a command will do.
#[derive(Debug, PartialEq)]
pub enum Plan {
    /// Nothing to do; says why.
    Nothing(String),
    Steps(Vec<Step>),
}

enum Found {
    Missing,
    Ours(Identity),
    Foreign,
}

fn found(app: &Path) -> Found {
    if std::fs::symlink_metadata(app).is_err() {
        return Found::Missing;
    }
    match read_identity(app) {
        Some(id) if id.identifier == IDENTIFIER => Found::Ours(id),
        _ => Found::Foreign,
    }
}

pub fn plan_install(places: &Places) -> Result<Plan, String> {
    if places.system_apps.join(APP_NAME).exists() {
        return Ok(Plan::Nothing(format!(
            "{APP_NAME} is already in {}; remove it first, or use that one",
            places.system_apps.display()
        )));
    }
    let app = places.user_apps.join(APP_NAME);
    if runs_from(&places.exe, &app) {
        return Ok(Plan::Nothing(format!(
            "noido is running from {}; run --install from another noido binary",
            app.display()
        )));
    }
    let replaces = match found(&app) {
        Found::Missing => None,
        Found::Ours(installed) => {
            // The binary is hashed only when the version doesn't tell. Its
            // hash covers everything the bundle gets: the icon, the plist
            // and the notices are compiled in.
            let same_version = installed.version == places.version;
            if same_version && installed.binary == Some(fingerprint(&places.exe)?) {
                return Ok(Plan::Nothing(format!(
                    "Already installed: {}, version {}",
                    app.display(),
                    installed.version
                )));
            }
            Some(installed.version)
        }
        Found::Foreign => return Ok(foreign(&app)),
    };
    Ok(Plan::Steps(vec![
        Step::Write {
            app: app.clone(),
            exe: places.exe.clone(),
            version: places.version.clone(),
            replaces,
        },
        Step::Register(app),
    ]))
}

pub fn plan_uninstall(places: &Places) -> Plan {
    let app = places.user_apps.join(APP_NAME);
    match found(&app) {
        Found::Missing => Plan::Nothing(format!("Not installed: no {}", app.display())),
        Found::Foreign => foreign(&app),
        Found::Ours(installed) => Plan::Steps(vec![
            Step::Unregister(app.clone()),
            Step::Remove {
                app,
                version: Some(installed.version),
            },
        ]),
    }
}

fn foreign(app: &Path) -> Plan {
    Plan::Nothing(format!("{} is not noido's; leaving it", app.display()))
}

/// One line for the list shown before asking.
pub fn describe(step: &Step) -> String {
    match step {
        Step::Write {
            app,
            version,
            replaces: None,
            ..
        } => format!(
            "Write {} (noido {version}), signed ad hoc ({CODESIGN})",
            app.display()
        ),
        Step::Write {
            app,
            version,
            replaces: Some(old),
            ..
        } => {
            let why = if old == version {
                "; a different build"
            } else {
                ""
            };
            format!(
                "Replace {} (noido {old}{why}) with noido {version}, signed ad hoc ({CODESIGN})",
                app.display()
            )
        }
        Step::Remove {
            app,
            version: Some(v),
        } => format!("Remove {} (noido {v})", app.display()),
        Step::Remove { app, version: None } => format!("Remove {}", app.display()),
        Step::Register(_) => "Register it with Launch Services (lsregister)".into(),
        Step::Unregister(app) => format!("Unregister {} from Launch Services", app.display()),
    }
}

/// Carries out the steps in order, stopping at the first failure. Launch
/// Services steps that fail are notes: Finder finds the app anyway.
pub fn carry_out(steps: &[Step], codesign: &str, lsregister: &str) -> Result<Vec<String>, String> {
    let mut notes = Vec::new();
    let launch_services = |flag: &str, app: &Path| match std::process::Command::new(lsregister)
        .arg(flag)
        .arg(app)
        .status()
    {
        Ok(status) if status.success() => None,
        Ok(status) => Some(format!("lsregister failed ({status})")),
        Err(e) => Some(format!("Skipped lsregister: {e}")),
    };
    for step in steps {
        match step {
            Step::Remove { app, .. } => std::fs::remove_dir_all(app)
                .map_err(|e| format!("cannot remove {}: {e}", app.display()))?,
            Step::Write {
                app, exe, version, ..
            } => notes.extend(replace_bundle(exe, app, version, codesign)?),
            Step::Register(app) => notes.extend(launch_services("-f", app)),
            Step::Unregister(app) => notes.extend(launch_services("-u", app)),
        }
    }
    Ok(notes)
}

#[cfg(target_os = "macos")]
impl Places {
    fn here() -> Result<Self, String> {
        let home = std::env::home_dir().ok_or("cannot find your home directory")?;
        let exe = std::env::current_exe()
            .and_then(|exe| exe.canonicalize())
            .map_err(|e| format!("cannot find the noido binary: {e}"))?;
        Ok(Self {
            user_apps: home.join("Applications"),
            system_apps: PathBuf::from("/Applications"),
            exe,
            version: env!("NOIDO_VERSION").into(),
        })
    }
}

/// What `plan` says before its steps are listed.
fn first_words(plan: &Plan, intro: &str) -> String {
    match plan {
        Plan::Nothing(why) => format!("{why}. Nothing to do."),
        Plan::Steps(_) => intro.to_owned(),
    }
}

/// Says what `plan` is, with `intro` when it has steps; shows them, asks
/// unless `yes`, and carries them out on a yes; `true` when done.
#[cfg(target_os = "macos")]
fn proceed(plan: Plan, intro: &str, yes: bool) -> Result<bool, String> {
    println!("{}", first_words(&plan, intro));
    let Plan::Steps(steps) = plan else {
        return Ok(false);
    };
    let lines: Vec<String> = steps.iter().map(describe).collect();
    if yes {
        crate::desktop::print_steps(&lines);
    } else if !crate::desktop::ask_to_proceed(&lines)? {
        println!("Nothing changed.");
        return Ok(false);
    }
    for note in carry_out(&steps, CODESIGN, LSREGISTER)? {
        println!("{note}");
    }
    println!("Done.");
    Ok(true)
}

/// `noido --install` on macOS; `yes` skips the question.
#[cfg(target_os = "macos")]
pub fn install(yes: bool) -> Result<(), String> {
    let places = Places::here()?;
    let intro = format!(
        "This builds noido.app in ~/Applications from {}, so Finder offers noido for PDFs, comics, EPUB and markdown. Your default apps stay as they are.",
        places.exe.display()
    );
    if proceed(plan_install(&places)?, &intro, yes)? {
        println!();
        println!(
            "To open one of these with noido by default: select a file of that kind in Finder, Get Info, Open With: noido, Change All\u{2026}"
        );
    }
    Ok(())
}

/// `noido --uninstall` on macOS; `yes` skips the question.
#[cfg(target_os = "macos")]
pub fn uninstall(yes: bool) -> Result<(), String> {
    let places = Places::here()?;
    let intro = "This removes noido.app from ~/Applications.";
    proceed(plan_uninstall(&places), intro, yes).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_reads_a_plist_with_a_doctype() {
        // What `plutil -replace` and Xcode write.
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>a.b</string>
<key>CFBundleShortVersionString</key><string>1.2</string>
</dict></plist>"#;
        assert_eq!(
            identity(xml),
            Some(Identity {
                identifier: "a.b".into(),
                version: "1.2".into(),
                binary: None,
            })
        );
    }

    #[test]
    fn stale_hint_only_for_our_other_version() {
        let id = |identifier: &str, version: &str| Identity {
            identifier: identifier.into(),
            version: version.into(),
            binary: None,
        };
        assert_eq!(stale_hint(None, "0.2.0"), None);
        let current = id(IDENTIFIER, env!("NOIDO_VERSION"));
        assert_eq!(stale_hint(Some(&current), env!("NOIDO_VERSION")), None);
        assert!(stale_hint(Some(&id(IDENTIFIER, "0.2.0+aaaaaaaa")), "0.2.0+bbbbbbbb").is_some());
        assert_eq!(
            stale_hint(Some(&id("com.example.other", "0.0.1")), "0.2.0"),
            None
        );
        assert_eq!(
            stale_hint(Some(&id(IDENTIFIER, "0.0.1+aaaaaaaa")), "0.2.0").as_deref(),
            Some(
                "noido.app in ~/Applications is version 0.0.1+aaaaaaaa, this is 0.2.0; noido --install updates it"
            )
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn app_bundle_refuses_a_temp_dir() {
        let dir = std::env::temp_dir().join("noido-app-bundle-refused");
        let e = app_bundle(&dir).unwrap_err();
        assert!(e.contains("temporary directory"), "{e}");
        assert!(!dir.exists());
    }

    #[test]
    fn the_running_app_is_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("noido");
        std::fs::write(&exe, b"x").unwrap();
        let app = dir.path().join(APP_NAME);
        write_bundle(&exe, &app, "1.2.3").unwrap();
        // The running binary's path is a canonical one.
        let inside = app.join("Contents/MacOS/noido").canonicalize().unwrap();
        assert_eq!(
            refuse_running_app(&inside, &app),
            Err(format!(
                "cannot replace {}, the app it is running from",
                app.display()
            ))
        );
        assert_eq!(
            refuse_running_app(&exe.canonicalize().unwrap(), &app),
            Ok(())
        );
        // No app there yet.
        assert_eq!(
            refuse_running_app(&inside, &dir.path().join("new/noido.app")),
            Ok(())
        );
    }

    #[test]
    fn the_intro_comes_only_with_steps() {
        let nothing = Plan::Nothing("Already installed: /U/noido.app".into());
        assert_eq!(
            first_words(&nothing, "This builds it."),
            "Already installed: /U/noido.app. Nothing to do."
        );
        let steps = Plan::Steps(vec![Step::Register("/U/noido.app".into())]);
        assert_eq!(first_words(&steps, "This builds it."), "This builds it.");
    }

    #[test]
    fn a_terminal_launch_hints_at_an_app_of_another_version() {
        let home = tempfile::tempdir().unwrap();
        let exe = home.path().join("noido");
        std::fs::write(&exe, b"x").unwrap();
        let hint = |exe: &Path, version| hint_if_stale(exe, home.path(), version);
        assert_eq!(hint(&exe, "2.0.0+bbbbbbbb"), None);
        let app = home.path().join("Applications/noido.app");
        write_bundle(&exe, &app, "2.0.0+aaaaaaaa").unwrap();
        assert_eq!(
            hint(&exe, "2.0.0+bbbbbbbb").as_deref(),
            Some(
                "noido.app in ~/Applications is version 2.0.0+aaaaaaaa, this is 2.0.0+bbbbbbbb; noido --install updates it"
            )
        );
        assert_eq!(hint(&exe, "2.0.0+aaaaaaaa"), None);
        assert_eq!(
            hint(&app.join("Contents/MacOS/noido"), "2.0.0+bbbbbbbb"),
            None
        );
    }

    #[test]
    fn plist_is_xml_and_declares_pdfs_and_the_scheme() {
        let xml = info_plist("1.2.3", "f00d");
        roxmltree::Document::parse(&xml).unwrap();
        for wanted in [
            "<key>CFBundleExecutable</key><string>noido</string>",
            "<key>CFBundleIdentifier</key><string>io.github.rikardg.noido</string>",
            "<key>CFBundleShortVersionString</key><string>1.2.3</string>",
            "<key>CFBundlePackageType</key><string>APPL</string>",
            "<key>LSMinimumSystemVersion</key><string>11.0</string>",
            "<string>com.adobe.pdf</string>",
            "<key>LSHandlerRank</key><string>Alternate</string>",
            "<key>CFBundleTypeRole</key><string>Viewer</string>",
            "<key>CFBundleURLSchemes</key><array><string>noido</string></array>",
            "<key>UTExportedTypeDeclarations</key>",
            "<string>io.github.rikardg.noido.cbz</string>",
            "<string>public.zip-archive</string>",
            "<string>application/vnd.comicbook+zip</string>",
            "<key>CFBundleTypeName</key><string>Comic book archive</string>",
        ] {
            assert!(xml.contains(wanted), "missing {wanted}");
        }
        assert!(!xml.contains("CFBundleTypeExtensions"));
    }

    /// The dicts in the top-level array `list`.
    fn dicts<'a>(doc: &'a roxmltree::Document, list: &str) -> Vec<roxmltree::Node<'a, 'a>> {
        value_of(doc.root_element().first_element_child().unwrap(), list)
            .children()
            .filter(|n| n.has_tag_name("dict"))
            .collect()
    }

    /// The value under `key` in `dict`.
    fn value_of<'a>(dict: roxmltree::Node<'a, 'a>, key: &str) -> roxmltree::Node<'a, 'a> {
        dict.children()
            .find(|n| n.has_tag_name("key") && n.text() == Some(key))
            .and_then(|k| k.next_sibling_element())
            .unwrap_or_else(|| panic!("no {key}"))
    }

    fn strings<'a>(node: roxmltree::Node<'a, 'a>) -> Vec<&'a str> {
        node.descendants()
            .filter(|n| n.has_tag_name("string"))
            .filter_map(|n| n.text())
            .collect()
    }

    #[test]
    fn the_plist_claims_what_noido_opens_but_not_plain_text() {
        let xml = info_plist("1.2.3", "f00d");
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let mut claimed = Vec::new();
        for claim in dicts(&doc, "CFBundleDocumentTypes") {
            assert_eq!(value_of(claim, "CFBundleTypeRole").text(), Some("Viewer"));
            assert_eq!(value_of(claim, "LSHandlerRank").text(), Some("Alternate"));
            claimed.extend(strings(value_of(claim, "LSItemContentTypes")));
        }
        assert_eq!(
            claimed,
            [types::PDF, types::CBZ, types::EPUB, types::MARKDOWN]
        );
    }

    #[test]
    fn the_plist_imports_markdown_which_the_system_does_not_declare() {
        let xml = info_plist("1.2.3", "f00d");
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let imported = dicts(&doc, "UTImportedTypeDeclarations");
        assert_eq!(imported.len(), 1);
        let is = |key| strings(value_of(imported[0], key));
        assert_eq!(is("UTTypeIdentifier"), [types::MARKDOWN]);
        assert_eq!(is("UTTypeConformsTo"), [types::PLAIN_TEXT]);
        let tags = value_of(imported[0], "UTTypeTagSpecification");
        assert_eq!(
            strings(value_of(tags, "public.filename-extension")),
            ["md", "markdown"]
        );
        assert_eq!(
            strings(value_of(tags, "public.mime-type")),
            ["text/markdown"]
        );
        // Only the CBZ type is noido's own to export.
        let exported = dicts(&doc, "UTExportedTypeDeclarations");
        assert_eq!(exported.len(), 1);
        assert_eq!(
            strings(value_of(exported[0], "UTTypeIdentifier")),
            [types::CBZ]
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn install_compares_the_full_version_this_build_stamps() {
        let version = Places::here().unwrap().version;
        assert_eq!(version, env!("NOIDO_VERSION"));
        assert!(version.contains('+'), "{version} lacks the commit");
    }

    #[test]
    fn identity_reads_back_what_the_plist_says() {
        assert_eq!(
            identity(&info_plist("1.2.3", "f00d")),
            Some(Identity {
                identifier: IDENTIFIER.into(),
                version: "1.2.3".into(),
                binary: Some("f00d".into()),
            })
        );
        assert_eq!(identity("not xml"), None);
    }

    #[test]
    fn a_bundle_from_before_the_full_version_counts_as_another_version() {
        // An installed noido.app written before NoidoVersion existed.
        let old = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>{IDENTIFIER}</string>
<key>CFBundleShortVersionString</key><string>0.1.0</string>
</dict></plist>"#
        );
        let installed = identity(&old).unwrap();
        assert_eq!(installed.version, "0.1.0");
        assert_eq!(
            stale_hint(Some(&installed), "0.1.0+abcdef12").as_deref(),
            Some(
                "noido.app in ~/Applications is an older build (0.1.0), this is 0.1.0+abcdef12; noido --install updates it"
            )
        );
    }

    #[test]
    fn the_plist_carries_the_full_version_and_macos_the_numbers() {
        let xml = info_plist("1.2.3+abcdef12", "f00d");
        assert!(xml.contains("<key>CFBundleShortVersionString</key><string>1.2.3</string>"));
        assert!(xml.contains("<key>NoidoVersion</key><string>1.2.3+abcdef12</string>"));
        assert!(!xml.contains("CFBundleVersion<"));
        assert_eq!(identity(&xml).unwrap().version, "1.2.3+abcdef12");
    }

    #[test]
    fn the_plist_names_the_icon() {
        assert!(
            info_plist("1.2.3", "f00d")
                .contains("<key>CFBundleIconFile</key><string>noido</string>")
        );
    }

    /// The entries of an `.icns`: (type, data), checking the lengths.
    fn icns_entries(icns: &[u8]) -> Vec<(String, &[u8])> {
        assert_eq!(&icns[..4], b"icns");
        let total = u32::from_be_bytes(icns[4..8].try_into().unwrap()) as usize;
        assert_eq!(total, icns.len());
        let mut entries = Vec::new();
        let mut at = 8;
        while at < total {
            let kind = String::from_utf8(icns[at..at + 4].to_vec()).unwrap();
            let len = u32::from_be_bytes(icns[at + 4..at + 8].try_into().unwrap()) as usize;
            assert!(len > 8 && at + len <= total, "{kind}: length {len}");
            entries.push((kind, &icns[at + 8..at + len]));
            at += len;
        }
        entries
    }

    #[test]
    fn the_icon_holds_a_png_of_each_size() {
        let entries = icns_entries(ICON);
        let wanted = [
            ("icp4", 16),
            ("icp5", 32),
            ("ic11", 32),
            ("ic12", 64),
            ("ic07", 128),
            ("ic13", 256),
            ("ic08", 256),
            ("ic14", 512),
            ("ic09", 512),
            ("ic10", 1024),
        ];
        let kinds: Vec<&str> = entries.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(kinds, wanted.map(|(k, _)| k));
        for ((kind, png), (_, side)) in entries.iter().zip(wanted) {
            assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "{kind} is not a PNG");
            let width = u32::from_be_bytes(png[16..20].try_into().unwrap());
            let height = u32::from_be_bytes(png[20..24].try_into().unwrap());
            assert_eq!((width, height), (side, side), "{kind}");
        }
    }

    /// The 1024 PNG follows Apple's template: an 824 tile in the middle of
    /// the canvas, its margin left for a drop shadow below it.
    #[test]
    fn the_icon_leaves_apple_s_margin_with_a_shadow_in_it() {
        let entries = icns_entries(ICON);
        let (_, png) = entries.iter().find(|(k, _)| k == "ic10").unwrap();
        let pixmap = tiny_skia::Pixmap::decode_png(png).unwrap();
        let at = |x, y| pixmap.pixel(x, y).unwrap().demultiply();
        // Beside the tile: the margin, empty.
        assert_eq!(at(50, 512).alpha(), 0);
        // Just inside the tile's left edge: the green.
        let tile = at(110, 512);
        assert_eq!(
            (tile.red(), tile.green(), tile.blue(), tile.alpha()),
            (0x0f, 0x33, 0x02, 255)
        );
        // Just above the tile: empty, the shadow falls below it.
        assert_eq!(at(512, 94).alpha(), 0);
        // Just below the tile: the shadow, partly opaque.
        let shadow = at(512, 930).alpha();
        assert!((1..255).contains(&shadow), "shadow alpha {shadow}");
        // The canvas's bottom edge: empty.
        assert_eq!(at(512, 1020).alpha(), 0);
    }

    #[test]
    fn install_same_version_with_another_binary_replaces() {
        let dir = tempfile::tempdir().unwrap();
        let places = places(dir.path());
        install_at(&places, "2.0.0");
        std::fs::write(&places.exe, b"rebuilt").unwrap();
        assert_eq!(
            plan_install(&places).unwrap(),
            Plan::Steps(steps(&places, Some("2.0.0")))
        );
    }

    #[test]
    fn install_same_version_without_a_fingerprint_replaces() {
        // As an app from before the fingerprint.
        let dir = tempfile::tempdir().unwrap();
        let places = places(dir.path());
        install_at(&places, "2.0.0");
        let plist = app_of(&places).join("Contents/Info.plist");
        let without: String = std::fs::read_to_string(&plist)
            .unwrap()
            .lines()
            .filter(|l| !l.contains("NoidoBinary"))
            .collect();
        std::fs::write(&plist, without).unwrap();
        assert_eq!(
            plan_install(&places).unwrap(),
            Plan::Steps(steps(&places, Some("2.0.0")))
        );
    }

    #[test]
    fn install_from_a_binary_that_cannot_be_read_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let places = places(dir.path());
        install_at(&places, "2.0.0");
        std::fs::remove_file(&places.exe).unwrap();
        let e = plan_install(&places).unwrap_err();
        assert!(e.contains(places.exe.to_str().unwrap()), "{e}");
    }

    /// Signing rewrites the copy; the fingerprint is the source binary's.
    #[cfg(target_os = "macos")]
    #[test]
    fn install_again_after_signing_is_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut places = places(dir.path());
        places.exe = "/usr/bin/true".into();
        let app = app_of(&places);
        write_bundle(&places.exe, &app, "2.0.0").unwrap();
        sign(&app, CODESIGN).unwrap();
        assert_ne!(
            std::fs::read(app.join("Contents/MacOS/noido")).unwrap(),
            std::fs::read(&places.exe).unwrap()
        );
        assert!(matches!(plan_install(&places).unwrap(), Plan::Nothing(_)));
    }

    #[test]
    fn a_bundle_says_which_binary_it_was_built_from() {
        let dir = tempfile::tempdir().unwrap();
        let places = places(dir.path());
        install_at(&places, "2.0.0");
        let plist = std::fs::read_to_string(app_of(&places).join("Contents/Info.plist")).unwrap();
        let hash = blake3::hash(b"bin").to_hex();
        assert!(
            plist.contains(&format!("<key>NoidoBinary</key><string>{hash}</string>")),
            "{plist}"
        );
    }

    #[test]
    fn install_from_another_commit_replaces() {
        let dir = tempfile::tempdir().unwrap();
        let mut places = places(dir.path());
        places.version = "2.0.0+bbbbbbbb".into();
        install_at(&places, "2.0.0+aaaaaaaa");
        assert_eq!(
            plan_install(&places).unwrap(),
            Plan::Steps(steps(&places, Some("2.0.0+aaaaaaaa")))
        );
    }

    #[test]
    fn bundle_layout() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("fake-noido");
        std::fs::write(&exe, b"binary bytes").unwrap();
        let app = dir.path().join(APP_NAME);
        write_bundle(&exe, &app, "1.2.3").unwrap();
        let copy = app.join("Contents/MacOS/noido");
        let meta = std::fs::symlink_metadata(&copy).unwrap();
        assert!(meta.file_type().is_file());
        assert_eq!(std::fs::read(&copy).unwrap(), b"binary bytes");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_ne!(meta.permissions().mode() & 0o111, 0);
        }
        assert_eq!(read_identity(&app).unwrap().version, "1.2.3");
        assert_eq!(
            std::fs::read(app.join("Contents/Resources/noido.icns")).unwrap(),
            ICON
        );
    }

    #[cfg(target_os = "macos")]
    fn attribute(path: &Path, name: &str) -> Option<Vec<u8>> {
        let mut value = Vec::with_capacity(256);
        rustix::fs::getxattr(path, name, rustix::buffer::spare_capacity(&mut value)).ok()?;
        Some(value)
    }

    /// The source is read-only, as an attribute can't be removed from such
    /// a file and the copy starts with its mode.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_quarantined_binary_gives_an_app_without_the_quarantine() {
        use rustix::fs::{XattrFlags, setxattr};
        use std::os::unix::fs::PermissionsExt;

        const QUARANTINE: &str = "com.apple.quarantine";
        const OTHER: &str = "io.github.rikardg.noido.test";
        let value: &[u8] = b"0081;00000000;Safari;";
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("fake-noido");
        std::fs::write(&exe, b"binary bytes").unwrap();
        setxattr(&exe, QUARANTINE, value, XattrFlags::empty()).unwrap();
        setxattr(&exe, OTHER, b"kept", XattrFlags::empty()).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o555)).unwrap();
        let app = dir.path().join(APP_NAME);
        write_bundle(&exe, &app, "1.2.3").unwrap();
        let copy = app.join("Contents/MacOS/noido");
        assert_eq!(attribute(&copy, QUARANTINE), None);
        assert_eq!(attribute(&copy, OTHER).as_deref(), Some(&b"kept"[..]));
        // The source binary keeps both.
        assert!(attribute(&exe, QUARANTINE).is_some());
        assert_eq!(attribute(&exe, OTHER).as_deref(), Some(&b"kept"[..]));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn only_a_missing_quarantine_is_fine() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("noido");
        assert!(remove_quarantine(&file).is_err());
        std::fs::write(&file, b"x").unwrap();
        assert_eq!(remove_quarantine(&file), Ok(()));
    }

    #[test]
    fn a_bundle_carries_the_licence_and_the_third_party_notices() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("noido");
        std::fs::write(&exe, b"binary bytes").unwrap();
        let app = dir.path().join("noido.app");
        write_bundle(&exe, &app, "1.2.3").unwrap();
        let resources = app.join("Contents/Resources");
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        for name in ["LICENSE", "THIRD-PARTY.md"] {
            assert_eq!(
                std::fs::read_to_string(resources.join(name)).unwrap(),
                std::fs::read_to_string(root.join(name)).unwrap(),
                "{name}"
            );
        }
        let notices = std::fs::read_to_string(resources.join("THIRD-PARTY.md")).unwrap();
        assert!(notices.contains("libjpeg-turbo"), "{notices}");
        assert!(notices.contains("Independent JPEG Group"), "{notices}");
    }

    #[test]
    fn bundle_of_finds_the_app_by_its_path() {
        assert_eq!(
            bundle_of(Path::new("/A/noido.app/Contents/MacOS/noido")),
            Some(PathBuf::from("/A/noido.app"))
        );
        assert_eq!(bundle_of(Path::new("/opt/homebrew/bin/noido")), None);
        assert_eq!(bundle_of(Path::new("/A/noido/Contents/MacOS/noido")), None);
        assert_eq!(bundle_of(Path::new("/A/noido.app/Contents/noido")), None);
    }

    #[test]
    fn temp_dirs_are_recognised() {
        assert!(in_temp_dir(Path::new("/tmp/x")));
        assert!(in_temp_dir(Path::new("/private/var/folders/ab/T/x")));
        assert!(in_temp_dir(&std::env::temp_dir().join("x")));
        assert!(!in_temp_dir(Path::new("/Users/someone/repo/target/app")));
    }

    fn places(dir: &Path) -> Places {
        Places {
            user_apps: dir.join("user"),
            system_apps: dir.join("system"),
            exe: dir.join("noido-binary"),
            version: "2.0.0".into(),
        }
    }

    fn install_at(places: &Places, version: &str) {
        std::fs::write(&places.exe, b"bin").unwrap();
        write_bundle(&places.exe, &places.user_apps.join(APP_NAME), version).unwrap();
    }

    fn app_of(places: &Places) -> PathBuf {
        places.user_apps.join(APP_NAME)
    }

    /// The steps of an install, replacing an app of version `old`.
    fn steps(places: &Places, old: Option<&str>) -> Vec<Step> {
        let app = app_of(places);
        vec![
            Step::Write {
                app: app.clone(),
                exe: places.exe.clone(),
                version: places.version.clone(),
                replaces: old.map(str::to_owned),
            },
            Step::Register(app),
        ]
    }

    #[test]
    fn install_fresh() {
        let dir = tempfile::tempdir().unwrap();
        let places = places(dir.path());
        assert_eq!(
            plan_install(&places).unwrap(),
            Plan::Steps(steps(&places, None))
        );
    }

    #[test]
    fn install_same_version_is_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let places = places(dir.path());
        install_at(&places, "2.0.0");
        assert_eq!(
            plan_install(&places).unwrap(),
            Plan::Nothing(format!(
                "Already installed: {}, version 2.0.0",
                app_of(&places).display()
            ))
        );
    }

    #[test]
    fn install_other_version_replaces() {
        let dir = tempfile::tempdir().unwrap();
        let places = places(dir.path());
        install_at(&places, "1.0.0");
        assert_eq!(
            plan_install(&places).unwrap(),
            Plan::Steps(steps(&places, Some("1.0.0")))
        );
    }

    #[test]
    fn install_stops_for_system_app() {
        let dir = tempfile::tempdir().unwrap();
        let places = places(dir.path());
        std::fs::create_dir_all(places.system_apps.join(APP_NAME)).unwrap();
        assert_eq!(
            plan_install(&places).unwrap(),
            Plan::Nothing(format!(
                "noido.app is already in {}; remove it first, or use that one",
                places.system_apps.display()
            ))
        );
    }

    #[test]
    fn install_stops_when_running_from_the_installed_app() {
        let dir = tempfile::tempdir().unwrap();
        let mut places = places(dir.path());
        install_at(&places, "1.0.0");
        let app = app_of(&places).canonicalize().unwrap();
        places.exe = app.join("Contents/MacOS/noido");
        assert_eq!(
            plan_install(&places).unwrap(),
            Plan::Nothing(format!(
                "noido is running from {}; run --install from another noido binary",
                app_of(&places).display()
            ))
        );
    }

    fn someone_elses_app(places: &Places) {
        let contents = app_of(places).join("Contents");
        std::fs::create_dir_all(&contents).unwrap();
        std::fs::write(
            contents.join("Info.plist"),
            info_plist("1.0.0", "f00d").replace(IDENTIFIER, "com.example.other"),
        )
        .unwrap();
    }

    #[test]
    fn install_leaves_someone_elses_app() {
        let dir = tempfile::tempdir().unwrap();
        let places = places(dir.path());
        someone_elses_app(&places);
        assert_eq!(
            plan_install(&places).unwrap(),
            Plan::Nothing(format!(
                "{} is not noido's; leaving it",
                app_of(&places).display()
            ))
        );
    }

    #[test]
    fn uninstall_ours() {
        let dir = tempfile::tempdir().unwrap();
        let places = places(dir.path());
        install_at(&places, "1.0.0");
        let app = app_of(&places);
        assert_eq!(
            plan_uninstall(&places),
            Plan::Steps(vec![
                Step::Unregister(app.clone()),
                Step::Remove {
                    app,
                    version: Some("1.0.0".into()),
                }
            ])
        );
    }

    #[test]
    fn uninstall_missing_is_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let places = places(dir.path());
        assert_eq!(
            plan_uninstall(&places),
            Plan::Nothing(format!("Not installed: no {}", app_of(&places).display()))
        );
    }

    #[test]
    fn uninstall_leaves_someone_elses_app() {
        let dir = tempfile::tempdir().unwrap();
        let places = places(dir.path());
        someone_elses_app(&places);
        assert_eq!(
            plan_uninstall(&places),
            Plan::Nothing(format!(
                "{} is not noido's; leaving it",
                app_of(&places).display()
            ))
        );
    }

    #[test]
    fn describe_says_which_version_replaces_which() {
        let app = PathBuf::from("/U/noido.app");
        let write = |replaces: Option<&str>| {
            describe(&Step::Write {
                app: app.clone(),
                exe: "/x".into(),
                version: "2.0.0".into(),
                replaces: replaces.map(str::to_owned),
            })
        };
        assert_eq!(
            write(None),
            "Write /U/noido.app (noido 2.0.0), signed ad hoc (codesign)"
        );
        assert_eq!(
            write(Some("1.0.0")),
            "Replace /U/noido.app (noido 1.0.0) with noido 2.0.0, signed ad hoc (codesign)"
        );
        assert_eq!(
            write(Some("2.0.0")),
            "Replace /U/noido.app (noido 2.0.0; a different build) with noido 2.0.0, signed ad hoc (codesign)"
        );
        assert_eq!(
            describe(&Step::Remove {
                app: app.clone(),
                version: Some("1.0.0".into()),
            }),
            "Remove /U/noido.app (noido 1.0.0)"
        );
        assert_eq!(
            describe(&Step::Register(app.clone())),
            "Register it with Launch Services (lsregister)"
        );
        assert_eq!(
            describe(&Step::Unregister(app)),
            "Unregister /U/noido.app from Launch Services"
        );
    }

    #[test]
    fn a_failing_registration_is_a_note_not_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join(APP_NAME);
        let notes = carry_out(
            &[Step::Register(app.clone()), Step::Unregister(app)],
            CODESIGN,
            "noido-no-such-tool",
        )
        .unwrap();
        assert_eq!(notes.len(), 2, "{notes:?}");
    }

    #[cfg(unix)]
    #[test]
    fn an_lsregister_that_exits_with_an_error_is_a_note_too() {
        let app = PathBuf::from("/U/noido.app");
        let notes = carry_out(
            &[Step::Register(app.clone()), Step::Unregister(app)],
            CODESIGN,
            "false",
        );
        let notes = notes.unwrap();
        assert_eq!(notes.len(), 2, "{notes:?}");
        assert!(
            notes.iter().all(|n| n.starts_with("lsregister failed")),
            "{notes:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn carrying_out_writes_then_removes_the_bundle() {
        let dir = tempfile::tempdir().unwrap();
        let places = places(dir.path());
        std::fs::write(&places.exe, b"bin").unwrap();
        let app = app_of(&places);
        let steps = [Step::Write {
            app: app.clone(),
            exe: places.exe.clone(),
            version: "2.0.0".into(),
            replaces: None,
        }];
        carry_out(&steps, "true", "noido-no-such-tool").unwrap();
        assert_eq!(read_identity(&app).unwrap().version, "2.0.0");
        let remove = [Step::Remove {
            app: app.clone(),
            version: None,
        }];
        carry_out(&remove, CODESIGN, "noido-no-such-tool").unwrap();
        assert!(!app.exists());
    }

    /// What is in the folder noido.app is installed in.
    #[cfg(unix)]
    fn installed_files(places: &Places) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&places.user_apps)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// `--install` on a yes, with `codesign` standing in for the signer.
    #[cfg(unix)]
    fn install_with(places: &Places, codesign: &str) -> Result<Vec<String>, String> {
        let Plan::Steps(steps) = plan_install(places)? else {
            panic!("nothing to install");
        };
        carry_out(&steps, codesign, "true")
    }

    #[cfg(unix)]
    #[test]
    fn an_install_that_cannot_copy_the_binary_keeps_the_old_app() {
        let dir = tempfile::tempdir().unwrap();
        let places = places(dir.path());
        install_at(&places, "1.0.0");
        std::fs::remove_file(&places.exe).unwrap();
        let e = install_with(&places, "true").unwrap_err();
        assert!(e.contains(places.exe.to_str().unwrap()), "{e}");
        assert_eq!(installed_files(&places), [APP_NAME]);
        let old = read_identity(&app_of(&places)).map(|i| i.version);
        assert_eq!(old.as_deref(), Some("1.0.0"));
    }

    #[cfg(unix)]
    #[test]
    fn an_install_that_cannot_sign_keeps_the_old_app() {
        let dir = tempfile::tempdir().unwrap();
        let places = places(dir.path());
        install_at(&places, "1.0.0");
        let e = install_with(&places, "false").unwrap_err();
        assert!(e.contains("false failed"), "{e}");
        assert_eq!(installed_files(&places), [APP_NAME]);
        let old = read_identity(&app_of(&places)).map(|i| i.version);
        assert_eq!(old.as_deref(), Some("1.0.0"));
        // The next one is not "Already installed".
        assert_eq!(install_with(&places, "true"), Ok(vec![]));
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_first_install_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let places = places(dir.path());
        std::fs::write(&places.exe, b"bin").unwrap();
        install_with(&places, "false").unwrap_err();
        assert_eq!(installed_files(&places), [""; 0]);
    }

    #[cfg(unix)]
    #[test]
    fn an_install_replaces_the_app_whole_and_leaves_nothing_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        let places = places(dir.path());
        install_at(&places, "1.0.0");
        let old = app_of(&places).join("Contents/Resources/old");
        std::fs::write(&old, b"old").unwrap();
        // What an interrupted install left.
        write_bundle(&places.exe, &places.user_apps.join(STAGING), "1.5.0").unwrap();
        assert_eq!(install_with(&places, "true"), Ok(vec![]));
        assert_eq!(installed_files(&places), [APP_NAME]);
        assert!(!old.exists());
        assert_eq!(read_identity(&app_of(&places)).unwrap().version, "2.0.0");
    }

    #[cfg(unix)]
    #[test]
    fn an_install_leaves_what_is_not_noidos_in_its_way() {
        let dir = tempfile::tempdir().unwrap();
        let places = places(dir.path());
        install_at(&places, "1.0.0");
        let theirs = places.user_apps.join(STAGING).join("file");
        std::fs::create_dir(theirs.parent().unwrap()).unwrap();
        std::fs::write(&theirs, b"theirs").unwrap();
        let e = install_with(&places, "true").unwrap_err();
        assert!(e.contains(STAGING), "{e}");
        assert_eq!(std::fs::read(&theirs).unwrap(), b"theirs");
        assert_eq!(read_identity(&app_of(&places)).unwrap().version, "1.0.0");
    }

    /// The new app is in place by then, and is still to be registered.
    #[cfg(target_os = "macos")]
    #[test]
    fn an_old_app_that_cannot_be_removed_is_a_note() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let places = places(dir.path());
        install_at(&places, "1.0.0");
        let locked = "Contents/Resources";
        let mode = |path: &Path, mode| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        mode(&app_of(&places).join(locked), 0o555);
        let done = install_with(&places, "true");
        let left = places.user_apps.join(STAGING);
        for app in [&left, &app_of(&places)] {
            if app.exists() {
                mode(&app.join(locked), 0o755);
            }
        }
        let notes = done.unwrap();
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].contains(left.to_str().unwrap()), "{notes:?}");
        assert_eq!(read_identity(&app_of(&places)).unwrap().version, "2.0.0");
    }

    /// Signed beside its place under another name, then moved.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_installed_app_s_signature_holds() {
        let dir = tempfile::tempdir().unwrap();
        let mut places = places(dir.path());
        install_at(&places, "1.0.0");
        places.exe = "/usr/bin/true".into();
        assert_eq!(install_with(&places, CODESIGN), Ok(vec![]));
        let checked = std::process::Command::new(CODESIGN)
            .args(["--verify", "--strict", "--verbose=2"])
            .arg(app_of(&places))
            .output()
            .unwrap();
        assert!(checked.status.success(), "{checked:?}");
    }

    /// So the next install knows it for noido's own.
    #[test]
    fn a_bundle_says_it_is_noidos_before_the_binary_is_copied() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("unfinished");
        write_bundle(&dir.path().join("missing"), &app, "2.0.0").unwrap_err();
        let identity = read_identity(&app).expect("a plist");
        assert_eq!(identity.identifier, IDENTIFIER);
        assert_eq!(identity.binary, None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_app_that_cannot_be_put_in_place_leaves_the_old_one() {
        let dir = tempfile::tempdir().unwrap();
        let places = places(dir.path());
        install_at(&places, "1.0.0");
        let app = app_of(&places);
        put_in_place(&dir.path().join("missing"), &app).unwrap_err();
        assert_eq!(read_identity(&app).unwrap().version, "1.0.0");
    }
}
