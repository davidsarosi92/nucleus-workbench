// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! A newer version of the app: whether there is one, whether it is ours,
//! and its files made ready beside the app's. The UI downloads; nothing
//! downloaded is opened before it is known to be what was released.
//!
//! A release has `update.json`: a text that names each system's package with
//! its size and SHA-256, and the text's Ed25519 signature. They are in one
//! file, as of two the mirror could give one that is older than the other.
//! What puts the files in place is `wb-update`, once the app has ended.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// This version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The version of the nucleus engine inside.
pub fn engine() -> &'static str {
    let all = include_str!("../../../Cargo.toml");
    let from = all.split_once("nucleus-embedded").map_or("", |(_, r)| r);
    from.split_once("tag = \"v").and_then(|(_, r)| r.split_once('"')).map_or("", |(v, _)| v)
}

/// Whose signature a release must have, in hexadecimal; the other half of
/// the key is a secret of the repository's `release` environment.
const KEY: &str = include_str!("update.pub");

#[derive(Deserialize)]
struct Signed {
    /// A [`Manifest`], as the text that was signed.
    text: String,
    /// In hexadecimal.
    signature: String,
}

#[derive(Deserialize)]
struct Manifest {
    version: String,
    files: BTreeMap<String, Package>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Package {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Offer {
    pub version: String,
    /// None: not made for this system.
    pub package: Option<Package>,
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    (s.len().is_multiple_of(2) && s.is_ascii())
        .then(|| (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect())
        .flatten()
}

/// `1.2.3` in numbers; anything else, a preview's `-rc.1` too, is none.
fn numbers(v: &str) -> Option<[u32; 3]> {
    let mut parts = v.split('.').map(|p| p.parse().ok());
    let all = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(all)
}

/// What packages are named for: this system, and what installed the app if
/// that is to replace it too (`-msi`; `-deb` and `-rpm` have no package, as
/// the system's own tools do it).
pub fn system() -> String {
    let by = installer().map_or(String::new(), |i| format!("-{i}"));
    format!("{}-{}{by}", std::env::consts::OS, std::env::consts::ARCH)
}

/// The installer's name, which it leaves in a file beside the program.
fn installer() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let by = std::fs::read_to_string(exe.with_file_name("installed-by")).ok()?;
    let by = by.trim();
    matches!(by, "msi" | "deb" | "rpm").then(|| by.to_string())
}

/// The newer version `news`, an `update.json`, tells of; none if it is this one or older.
/// `key`: of an app built on the workbench, instead of the workbench's: one
/// or the other, never both. `change`: the user asked for another edition in
/// this one's place, which may be of the same version; an older one never is.
pub fn offer(news: &str, key: Option<&str>, change: bool) -> Result<Option<Offer>, String> {
    let s: Signed = serde_json::from_str(news).map_err(|e| e.to_string())?;
    let signature = unhex(&s.signature).ok_or("its signature is not one")?;
    offer_to(s.text.as_bytes(), &signature, key.unwrap_or(KEY), VERSION, change, &system())
}

fn offer_to(
    manifest: &[u8],
    signature: &[u8],
    key: &str,
    now: &str,
    change: bool,
    system: &str,
) -> Result<Option<Offer>, String> {
    let key = unhex(key).filter(|k| k.len() == 32).ok_or("this build has no key to know releases by")?;
    UnparsedPublicKey::new(&ED25519, key)
        .verify(manifest, signature)
        .map_err(|_| "its signature is not the one expected")?;
    let m: Manifest = serde_json::from_slice(manifest).map_err(|e| e.to_string())?;
    let (new, now) =
        (numbers(&m.version).ok_or("its version is not a number")?, numbers(now).unwrap_or_default());
    if new < now || new == now && !change {
        return Ok(None);
    }
    let package = m.files.get(system).cloned();
    // It becomes part of an address and of a path.
    if package.as_ref().is_some_and(|p| {
        p.name.starts_with('.')
            || !p.name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    }) {
        return Err("its file has a strange name".into());
    }
    Ok(Some(Offer { version: m.version, package }))
}

/// Where this app is, and what of it is replaced.
#[derive(Debug, PartialEq)]
struct Place {
    /// The folder whose things are replaced.
    into: PathBuf,
    /// On macOS the app is one thing in it, by the name it has there.
    bundle: Option<PathBuf>,
    exe: PathBuf,
}

const WORK: &str = ".workbench-update";

fn place_of(exe: &Path) -> Result<Place, String> {
    let folder = exe.parent().ok_or("the app's folder is not known")?;
    if cfg!(target_os = "macos") {
        let bundle = exe
            .ancestors()
            .nth(3)
            .filter(|b| b.extension().is_some_and(|e| e == "app"))
            .ok_or("this is not an installed app")?;
        // macOS runs what was downloaded from a hidden copy until it is moved.
        if bundle.components().any(|c| c.as_os_str() == "AppTranslocation") {
            return Err("Move the app to the Applications folder first, and open it from there.".into());
        }
        let into = bundle.parent().ok_or("the app's folder is not known")?;
        return Ok(Place { into: into.into(), bundle: Some(bundle.into()), exe: exe.into() });
    }
    if !folder.join("data").join("flutter_assets").is_dir() {
        return Err("this is not an installed app".into());
    }
    Ok(Place { into: folder.into(), bundle: None, exe: exe.into() })
}

fn place() -> Result<Place, String> {
    let exe = std::env::current_exe().and_then(|e| e.canonicalize()).map_err(|e| e.to_string())?;
    place_of(&exe)
}

/// Whether this app can replace itself; if not, why.
pub fn able() -> Result<(), String> {
    if installer().is_some_and(|i| i == "msi") {
        return Ok(());
    }
    let p = place()?;
    let probe = p.into.join(format!("{WORK}-{}", std::process::id()));
    std::fs::create_dir(&probe)
        .and_then(|()| std::fs::remove_dir(&probe))
        .map_err(|e| format!("{} cannot be written: {e}", p.into.display()))
}

/// Fails unless the file at `path` is `package`.
pub fn genuine(path: &Path, package: &Package) -> Result<(), String> {
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let (mut sum, mut size) = (Sha256::new(), 0u64);
    let mut part = vec![0; 1 << 16];
    loop {
        let n = f.read(&mut part).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        size += n as u64;
        sum.update(&part[..n]);
    }
    if size != package.size || unhex(&package.sha256).as_deref() != Some(&sum.finalize()[..]) {
        return Err("The downloaded file is not the one that was released.".into());
    }
    Ok(())
}

/// The new version, unpacked beside this one.
pub struct Ready {
    place: Place,
    work: PathBuf,
    /// It is an installer, to be run.
    msi: Option<PathBuf>,
}

/// Unpacks the package at `archive`, which is checked first.
pub fn prepare(archive: &Path, package: &Package) -> Result<Ready, String> {
    if package.name.ends_with(".msi") {
        return prepare_msi(place()?, archive, package);
    }
    prepare_at(place()?, archive, package)
}

/// An installer is kept until it is run, by the helper of this version.
fn prepare_msi(place: Place, archive: &Path, package: &Package) -> Result<Ready, String> {
    genuine(archive, package)?;
    let work = std::env::temp_dir().join(WORK);
    clear(&work)?;
    std::fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    let msi = work.join(&package.name);
    std::fs::copy(archive, &msi).map_err(|e| format!("{}: {e}", msi.display()))?;
    Ok(Ready { place, work, msi: Some(msi) })
}

fn prepare_at(place: Place, archive: &Path, package: &Package) -> Result<Ready, String> {
    genuine(archive, package)?;
    let work = place.into.join(WORK);
    clear(&work)?;
    let new = work.join("new");
    std::fs::create_dir_all(&new).map_err(|e| format!("{}: {e}", new.display()))?;
    let ready = Ready { place, work, msi: None };
    if let Err(e) = unpack(archive, &new).and_then(|()| ready.arrange(&new)) {
        let _ = clear(&ready.work);
        return Err(e);
    }
    Ok(ready)
}

/// Unpacks a `.tar.gz`, or on Windows a `.zip`, into a folder that is there.
pub(crate) fn unpack(archive: &Path, into: &Path) -> Result<(), String> {
    // Every system the app runs on has it; it opens .zip on Windows too.
    let tar = if cfg!(windows) {
        PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()))
            .join(r"System32\tar.exe")
    } else {
        "tar".into()
    };
    let out = Command::new(tar)
        .arg("-xf")
        .arg(archive)
        .arg("-C")
        .arg(into)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("tar: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    Err(format!("tar: {}", String::from_utf8_lossy(&out.stderr).trim()))
}

impl Ready {
    /// The package holds one thing: the app on macOS, else its folder.
    fn arrange(&self, new: &Path) -> Result<(), String> {
        let all: Vec<PathBuf> = std::fs::read_dir(new)
            .and_then(|d| d.map(|e| e.map(|e| e.path())).collect())
            .map_err(|e| e.to_string())?;
        let [one] = &all[..] else {
            return Err("the package is not as expected".into());
        };
        if let Some(b) = &self.place.bundle {
            let name = b.file_name().ok_or("the app's name is not known")?;
            if one.file_name() != Some(name) {
                std::fs::rename(one, new.join(name)).map_err(|e| e.to_string())?;
            }
        } else {
            let inner = self.work.join("inner");
            std::fs::rename(one, &inner)
                .and_then(|()| std::fs::remove_dir(new))
                .and_then(|()| std::fs::rename(&inner, new))
                .map_err(|e| e.to_string())?;
        }
        if self.helper().is_file() { Ok(()) } else { Err("the package is not as expected".into()) }
    }

    /// The program that puts it in place: the new version's own.
    fn helper(&self) -> PathBuf {
        let name = format!("workbench-update{}", std::env::consts::EXE_SUFFIX);
        if self.msi.is_some() {
            return self.place.exe.with_file_name(name);
        }
        let new = self.work.join("new");
        match self.place.bundle.as_ref().and_then(|b| b.file_name()) {
            Some(b) => new.join(b).join("Contents/MacOS").join(name),
            None => new.join(name),
        }
    }

    /// Starts what takes over as soon as this process has ended, which must
    /// be next. The helper runs from a copy, as it moves its own folder.
    pub fn take_over(&self) -> Result<(), String> {
        let c = self.start()?;
        // Its input stays open as long as this process lives.
        std::mem::forget(c);
        Ok(())
    }

    fn start(&self) -> Result<Child, String> {
        let from = self.helper();
        let helper = self.work.join(from.file_name().ok_or("no helper")?);
        std::fs::copy(&from, &helper).map_err(|e| e.to_string())?;
        let mut c = Command::new(&helper);
        if let Some(msi) = &self.msi {
            c.arg("--install").arg(self.work.join("failed.txt")).arg(&self.place.exe);
            c.args(["msiexec", "/i"]).arg(msi).args(["/passive", "/norestart"]);
        } else {
            c.arg(self.work.join("new")).arg(&self.place.into).arg(self.work.join("old"));
            match &self.place.bundle {
                Some(b) => c.args(["/usr/bin/open", "-n"]).arg(b),
                None => c.arg(&self.place.exe),
            };
        }
        c.stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("{}: {e}", helper.display()))
    }
}

/// Removes the folder an update was made ready in: only one of ours.
fn clear(work: &Path) -> Result<(), String> {
    if work.file_name().is_none_or(|n| n != WORK) || work.symlink_metadata().is_err() {
        return Ok(());
    }
    std::fs::remove_dir_all(work).map_err(|e| format!("{}: {e}", work.display()))
}

/// At the app's start: removes what the last update left. Why that one did
/// not succeed, if it did not.
pub fn finish() -> Option<String> {
    let work = if installer().is_some() { std::env::temp_dir() } else { place().ok()?.into }.join(WORK);
    let failed = std::fs::read_to_string(work.join("failed.txt")).ok();
    // The helper may be ending still; what stays is removed the next time.
    let _ = clear(&work);
    failed
}

#[cfg(test)]
mod tests {
    use ring::signature::{Ed25519KeyPair, KeyPair};

    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn signed(text: &str) -> (Vec<u8>, String) {
        let k = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
        (k.sign(text.as_bytes()).as_ref().to_vec(), hex(k.public_key().as_ref()))
    }

    const NEWS: &str = r#"{"version": "0.10.0", "files": {
        "linux-x86_64": {"name": "nucleus-workbench-0.10.0-linux-x86_64.tar.gz", "size": 3, "sha256": "00"}}}"#;

    #[test]
    fn offers_only_what_is_ours_and_newer() {
        let (sig, key) = signed(NEWS);
        let at = |now: &str, system: &str| offer_to(NEWS.as_bytes(), &sig, &key, now, false, system).unwrap();
        // By number, not by letter.
        assert_eq!(at("0.9.0", "linux-x86_64").unwrap().package.unwrap().size, 3);
        assert_eq!(at("0.9.0", "plan9-mips").unwrap().package, None);
        assert_eq!(at("0.10.0", "linux-x86_64"), None);
        assert_eq!(at("1.0.0", "linux-x86_64"), None);
        // Another edition may be of this version, and never older.
        let change = |now: &str| offer_to(NEWS.as_bytes(), &sig, &key, now, true, "linux-x86_64").unwrap();
        assert_eq!(change("0.10.0").unwrap().version, "0.10.0");
        assert!(change("0.9.0").is_some());
        assert_eq!(change("0.10.1"), None);

        let other = NEWS.replace("0.10.0\",", "0.11.0\",");
        for (text, sig, key) in [
            (other.as_str(), &sig[..], key.as_str()),
            (NEWS, &sig[..60], &key),
            (NEWS, &[], &key),
            (NEWS, &sig, &"11".repeat(32)),
            (NEWS, &sig, ""),
        ] {
            assert!(offer_to(text.as_bytes(), sig, key, "0.9.0", false, "linux-x86_64").is_err());
            assert!(offer_to(text.as_bytes(), sig, key, "0.9.0", true, "linux-x86_64").is_err());
        }
        for name in ["../x", "a/b", ".x", "a b", "a?b"] {
            let bad = NEWS.replace("nucleus-workbench-0.10.0-linux-x86_64.tar.gz", name);
            let (sig, key) = signed(&bad);
            assert!(offer_to(bad.as_bytes(), &sig, &key, "0.9.0", false, "linux-x86_64").is_err(), "{name}");
        }
    }

    #[test]
    fn knows_its_engine() {
        assert!(numbers(engine()).is_some(), "{}", engine());
    }

    #[test]
    fn the_key_is_whole() {
        assert!(unhex(KEY).is_some_and(|k| k.len() == 32));
    }

    #[test]
    fn reads_what_is_released() {
        let news = NEWS.replace("0.10.0", "99.0.0");
        let (sig, key) = signed(&news);
        let file = serde_json::json!({"text": news, "signature": hex(&sig)}).to_string();
        assert_eq!(offer(&file, Some(&key), false).unwrap().unwrap().version, "99.0.0");
        // Not by the workbench's own key.
        assert!(offer(&file, None, false).is_err());
        assert!(offer("<html>", Some(&key), false).is_err());
    }

    /// From a package to files in their place, the helper a stand-in.
    #[cfg(unix)]
    #[test]
    fn unpacks_beside_the_app() {
        use std::os::unix::fs::PermissionsExt;
        let d = std::env::temp_dir().join(format!("wb-prepare-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let bundle = cfg!(target_os = "macos");
        // As it is installed, by a name of the user's.
        let (home, inner) = if bundle { ("My tools.app", "Contents/MacOS") } else { ("app", "") };
        let bin = d.join("at").join(home).join(inner);
        std::fs::create_dir_all(bin.join("data/flutter_assets")).unwrap();
        std::fs::write(bin.join("workbench"), "1").unwrap();
        // And as it is packed.
        let packed = if bundle { "workbench.app" } else { "nucleus-workbench" };
        let new = d.join("pack").join(packed).join(inner);
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(new.join("workbench"), "2").unwrap();
        let helper = new.join("workbench-update");
        std::fs::write(&helper, "#!/bin/sh\ncat >/dev/null\nprintf '%s\\n' \"$@\" > \"$3.txt\"\n").unwrap();
        std::fs::set_permissions(&helper, PermissionsExt::from_mode(0o755)).unwrap();
        let archive = d.join("p.tar.gz");
        let ok =
            Command::new("tar").arg("-czf").arg(&archive).arg("-C").arg(d.join("pack")).arg(packed).status();
        assert!(ok.unwrap().success());
        let bytes = std::fs::read(&archive).unwrap();
        let package = Package {
            name: "p.tar.gz".into(),
            size: bytes.len() as u64,
            sha256: hex(&Sha256::digest(&bytes)),
        };
        let at = || place_of(&bin.join("workbench")).unwrap();

        let wrong = Package { sha256: "00".repeat(32), ..package.clone() };
        assert!(prepare_at(at(), &archive, &wrong).is_err());
        assert!(!at().into.join(WORK).exists());

        let r = prepare_at(at(), &archive, &package).unwrap();
        let mut c = r.start().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(!r.work.join("old.txt").exists(), "it waits for the app to end");
        drop(c.stdin.take());
        c.wait().unwrap();
        let told = std::fs::read_to_string(r.work.join("old.txt")).unwrap();
        let start =
            if bundle { bin.ancestors().nth(2).unwrap().to_path_buf() } else { bin.join("workbench") };
        assert_eq!(told.lines().last(), start.to_str());
        let now = r.work.join("new").join(if bundle { home } else { "" }).join(inner).join("workbench");
        assert_eq!(std::fs::read_to_string(now).unwrap(), "2");
        clear(&r.work).unwrap();
        assert!(bin.join("workbench").exists() && !r.work.exists());
        let _ = std::fs::remove_dir_all(d);
    }
}
