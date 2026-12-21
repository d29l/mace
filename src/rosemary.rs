//! Mace's own copy of Rosemary: installed when there's none, and kept at the
//! version Mace was tested with, which `data/rosemary.json` names on Mace's
//! main branch (change it with dev/rosemary.sh). Only for the "auto" runner:
//! one chosen in the settings is left alone, and so are Butter's.
//!
//! Each version has its own folder, so running games keep theirs. The one
//! before stays too: a new version that crashes before it ever opened Roblox
//! is taken back (`recover`).

use std::fs;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::runner::{self, Runner};
use crate::upgrade::is_newer;
use crate::{accounts, builds, fsutil, paths, processes, settings};

const TESTED: &str = "https://raw.githubusercontent.com/d29l/mace/main/data/rosemary.json";
/// The one this Mace came with, for when GitHub can't be asked.
const SHIPPED: &str = include_str!("../data/rosemary.json");
/// What GitHub said is reused for this long.
const REUSE: Duration = Duration::from_secs(10 * 60);
/// A version that couldn't be installed is left this long before it's tried again unasked (seconds).
const TRY_AGAIN: u64 = 24 * 60 * 60;

/// Told the version, and how much of its download is done, of how much.
pub type Progress<'a> = &'a mut dyn FnMut(&str, u64, u64);

/// The version to use, and where it is.
#[derive(Clone, Debug, PartialEq, Deserialize)]
struct Tested {
    version: String,
    url: String,
    sha256: String,
}

impl Tested {
    fn read(text: &str) -> Option<Tested> {
        let t: Tested = serde_json::from_str(text).ok()?;
        // the version names a folder
        let version = t.version.split('.').count() == 3
            && t.version.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
        let sum = t.sha256.len() == 64 && t.sha256.bytes().all(|b| b.is_ascii_hexdigit());
        (version && sum && (t.url.starts_with("https://") || cfg!(test))).then_some(t)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct State {
    /// The version in use.
    current: Option<String>,
    /// The one before it, to go back to.
    previous: Option<String>,
    /// The last one that got as far as Roblox's window.
    worked: Option<String>,
    /// One that crashed or doesn't start here: not installed again.
    bad: Option<String>,
    /// The last version tried unasked, and when.
    tried: Option<(String, u64)>,
}

fn dir() -> PathBuf {
    paths::data().join("rosemary")
}

fn state_file() -> PathBuf {
    dir().join("state.json")
}

fn state() -> State {
    fsutil::read_json(&state_file()).and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
}

fn save(state: &State) -> anyhow::Result<()> {
    fsutil::write_json(&state_file(), &serde_json::to_value(state)?)
}

fn program(version: &str) -> PathBuf {
    dir().join(version).join("bin/rosemary")
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Held while the installed versions change; waits for another Mace doing it.
fn lock() -> anyhow::Result<fs::File> {
    fs::create_dir_all(dir())?;
    let file = fs::File::create(dir().join(".lock"))?;
    // SAFETY: flock on a descriptor this file owns; it's let go when the file closes.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(file)
}

/// The version Mace installed and uses.
pub fn installed() -> Option<Runner> {
    let version = state().current?;
    let path = program(&version);
    fsutil::is_executable(&path).then(|| Runner { name: format!("Rosemary {version}"), path, version: Some(version) })
}

/// The version to use according to Mace's main branch, or None when it can't be asked.
fn ask(fresh: bool) -> Option<Tested> {
    let cache = paths::cache().join("rosemary.json");
    let recent = cache.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age < REUSE);
    if recent && !fresh
        && let Some(tested) = fs::read_to_string(&cache).ok().and_then(|t| Tested::read(&t))
    {
        return Some(tested);
    }
    if std::env::var_os("MACE_OFFLINE").is_some() {
        return None;
    }
    // MACE_ROSEMARY_URL: a test server in GitHub's place
    let url = std::env::var("MACE_ROSEMARY_URL").unwrap_or_else(|_| TESTED.into());
    let text = builds::agent(Duration::from_secs(10)).get(&url).call().ok()?
        .body_mut().with_config().limit(64 << 10).read_to_string().ok()?;
    let tested = Tested::read(&text)?;
    let _ = fsutil::write_atomic(&cache, text.as_bytes());
    Some(tested)
}

/// The version to install now, if what's here won't do.
fn wanted(fresh: bool) -> Option<Tested> {
    let (tested, asked) = match ask(fresh) {
        Some(tested) => (tested, true),
        None => (Tested::read(SHIPPED)?, false),
    };
    if state().bad.as_ref() == Some(&tested.version) {
        return None;
    }
    let mine = installed();
    let here = runner::newest();
    let install = match &here {
        None => true,
        // Mace's own follows the file, back too; what this Mace came with may be behind it
        Some(r) if mine.as_ref().is_some_and(|m| m.path == r.path) && asked => r.version.as_ref() != Some(&tested.version),
        // Butter's may be newer; one that doesn't say its version is someone's own
        Some(r) => r.version.as_ref().is_some_and(|v| is_newer(&tested.version, v)),
    };
    install.then_some(tested)
}

/// Install the version to use, unless it's here. Returns it when it wasn't.
pub fn update(fresh: bool, progress: Progress) -> anyhow::Result<Option<String>> {
    if wanted(fresh).is_none() {
        return Ok(None);
    }
    let _lock = lock()?;
    // another Mace may just have done it
    let Some(tested) = wanted(false) else { return Ok(None) };
    if !fsutil::is_executable(&program(&tested.version)) {
        download(&tested, progress).with_context(|| format!("couldn't install Rosemary {}", tested.version))?;
    }
    let mut s = state();
    s.previous = s.current.replace(tested.version.clone()).filter(|v| fsutil::is_executable(&program(v)));
    save(&s)?;
    clean_up(&s);
    Ok(Some(tested.version))
}

/// Whether `choice` (the setting) leaves Rosemary to Mace.
pub fn is_auto(choice: &str) -> bool {
    choice.is_empty() || choice == "auto"
}

/// Before anything needs Rosemary: install it if there's none at all.
pub fn ensure(choice: &str, progress: Progress) -> anyhow::Result<()> {
    if is_auto(choice) && runner::find(choice).is_err() {
        update(false, progress)?;
    }
    Ok(())
}

/// Get the next version ahead of time, while nothing is being played (the
/// download would slow the game down). Quiet about failing: it's tried again.
pub fn keep_up() {
    let config = settings::load();
    if !config.check_updates || !is_auto(&config.rosemary) || !processes::running(&accounts::accounts(), None).is_empty() {
        return;
    }
    // with only a Rosemary of the system's, that one is the system's to update
    if runner::newest().is_none() && fsutil::which("rosemary").is_some() {
        return;
    }
    let Some(tested) = wanted(false) else { return };
    let mut s = state();
    if s.tried.as_ref().is_some_and(|(v, at)| *v == tested.version && now().saturating_sub(*at) < TRY_AGAIN) {
        return;
    }
    s.tried = Some((tested.version, now()));
    let _ = save(&s);
    if let Err(error) = update(false, &mut |_, _, _| {}) {
        eprintln!("mace: {error:#}");
    }
}

/// The Rosemary at `used` got as far as Roblox's window.
pub fn worked(used: &Path) {
    let mut s = state();
    if let Some(version) = s.current.clone().filter(|v| program(v) == used)
        && s.worked.as_ref() != Some(&version)
    {
        s.worked = Some(version);
        let _ = save(&s);
    }
}

/// The Rosemary at `used` crashed before Roblox's window. Put another in its
/// place, if there's one that may do better: a newer one when Roblox needed
/// something it doesn't have (`missing`), else the one before it, if it never
/// worked. Returns the one to use now.
pub fn recover(used: &Path, missing: bool, progress: Progress) -> Option<Runner> {
    let other = || runner::newest().filter(|r| r.path != used);
    if missing && update(true, progress).unwrap_or_else(|error| { eprintln!("mace: {error:#}"); None }).is_some() {
        return other();
    }
    let _lock = lock().ok()?;
    let before = state();
    let Some(version) = before.current.clone().filter(|v| program(v) == used) else {
        // the one gone back to crashes as well: the new one wasn't to blame
        if before.bad.is_some() {
            let _ = save(&State { bad: None, tried: None, ..before });
        }
        return None;
    };
    if before.worked.as_ref() == Some(&version) {
        if before.bad.is_some() {
            let _ = save(&State { bad: None, tried: None, ..before });
        }
        return None;
    }
    save(&State { current: before.previous.clone(), previous: None, bad: Some(version), ..before.clone() }).ok()?;
    let found = other();
    if found.is_none() {
        // nothing to go back to
        let _ = save(&before);
    }
    found
}

/// Download, check and unpack a version into its folder, which is only there once it's whole and starts.
fn download(tested: &Tested, progress: Progress) -> anyhow::Result<()> {
    // left by a Mace that was stopped half-way (the lock is ours)
    for entry in fs::read_dir(dir())?.flatten() {
        if entry.file_name().to_string_lossy().starts_with(".work-") {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
    let work = tempfile::Builder::new().prefix(".work-").tempdir_in(dir())?;
    let archive = work.path().join("rosemary.tar.gz");
    let mut response = builds::agent(Duration::from_secs(30)).get(&tested.url).call().context("downloading it")?;
    let total = response.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()).unwrap_or(0);
    let (mut out, mut hash) = (fs::File::create(&archive)?, Sha256::new());
    let mut reader = response.body_mut().as_reader();
    let (mut buffer, mut done) = (vec![0u8; 1 << 20], 0);
    progress(&tested.version, 0, total);
    loop {
        let n = reader.read(&mut buffer).context("downloading it")?;
        if n == 0 {
            break;
        }
        out.write_all(&buffer[..n])?;
        hash.update(&buffer[..n]);
        done += n as u64;
        progress(&tested.version, done, total);
    }
    drop(out);
    let sum: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if sum != tested.sha256.to_ascii_lowercase() {
        bail!("the download is damaged; try again");
    }
    let tar = Command::new("tar").arg("-xzf").arg(&archive).arg("-C").arg(work.path())
        .stdin(Stdio::null()).output().context("running tar")?;
    if !tar.status.success() {
        bail!("unpacking it: {}", String::from_utf8_lossy(&tar.stderr).trim());
    }
    let unpacked = work.path().join("Rosemary");
    let ran = Command::new(unpacked.join("bin/rosemary")).arg("--version").stdin(Stdio::null()).output();
    let says = ran.as_ref().map(|r| String::from_utf8_lossy(&r.stdout).into_owned()).unwrap_or_default();
    if says.lines().next().map(str::trim) != Some(&format!("rosemary {}", tested.version)) {
        // downloading it again wouldn't help
        save(&State { bad: Some(tested.version.clone()), ..state() })?;
        bail!("it doesn't start on this system");
    }
    let target = dir().join(&tested.version);
    if target.exists() {
        fs::remove_dir_all(&target)?; // not whole: it has no program
    }
    fs::rename(&unpacked, &target)?;
    Ok(())
}

/// Delete versions that are neither in use nor to go back to.
fn clean_up(s: &State) {
    let running: Vec<PathBuf> = fs::read_dir("/proc").into_iter().flatten().flatten()
        .filter_map(|p| fs::read_link(p.path().join("exe")).ok()).collect();
    for entry in fs::read_dir(dir()).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let version = name.starts_with(|c: char| c.is_ascii_digit()) && entry.path().is_dir();
        let kept = [&s.current, &s.previous].into_iter().flatten().any(|v| *v == name);
        if version && !kept && !running.iter().any(|exe| exe.starts_with(entry.path())) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::testenv::TempHome;
    use crate::upgrade::tests::serve;
    use std::os::unix::fs::PermissionsExt;

    /// A download whose Rosemary says it's `says` and otherwise runs `script`.
    fn tarball(says: &str, script: &str) -> Vec<u8> {
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("Rosemary/bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("rosemary"),
                  format!("#!/bin/bash\nif [ \"$1\" = --version ]; then echo 'rosemary {says}'; exit; fi\n{script}\n")).unwrap();
        fs::set_permissions(bin.join("rosemary"), fs::Permissions::from_mode(0o755)).unwrap();
        let out = tmp.path().join("out.tar.gz");
        assert!(Command::new("tar").arg("-czf").arg(&out).arg("-C").arg(tmp.path()).arg("Rosemary").status().unwrap().success());
        fs::read(out).unwrap()
    }

    /// Have Mace's main branch name this version from now on (until the TempHome goes).
    pub fn offer(version: &str, says: &str, script: &str) {
        let package = tarball(says, script);
        let sum: String = Sha256::digest(&package).iter().map(|b| format!("{b:02x}")).collect();
        offer_file(version, package, &sum);
    }

    fn offer_file(version: &str, package: Vec<u8>, sum: &str) {
        let (base, _) = serve(|base| vec![
            ("/tested".into(), serde_json::json!({ "version": version, "url": format!("{base}/file"), "sha256": sum })
                .to_string().into_bytes()),
            ("/file".into(), package),
        ]);
        // SAFETY: the caller's TempHome holds the lock for tests that touch the environment.
        unsafe { std::env::set_var("MACE_ROSEMARY_URL", format!("{base}/tested")) };
        let _ = fs::remove_file(paths::cache().join("rosemary.json"));
    }

    /// Read what's offered now, for a test that then goes offline.
    pub fn ask_now() {
        assert!(ask(true).is_some());
    }

    fn get() -> anyhow::Result<Option<String>> {
        update(false, &mut |_, _, _| {})
    }

    fn butter(version: &str) -> PathBuf {
        let folder = paths::data_home().join("butter/runners").join(version);
        fs::create_dir_all(folder.join("bin")).unwrap();
        fs::write(folder.join("bin/rosemary"), "#!/bin/sh\n").unwrap();
        fs::set_permissions(folder.join("bin/rosemary"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(folder.join("runner.toml"), format!("name = \"B\"\ntag = \"v{version}\"\ninstalled = 5\n")).unwrap();
        folder.join("bin/rosemary")
    }

    #[test]
    fn what_mace_ships_is_whole() {
        assert!(Tested::read(SHIPPED).is_some());
        for version in ["../../x", "1.2", "1.2.+3", "1..3"] {
            let text = serde_json::json!({ "version": version, "url": "https://x", "sha256": "0".repeat(64) }).to_string();
            assert_eq!(Tested::read(&text), None, "{version}");
        }
    }

    #[test]
    fn installed_when_missing_then_follows_the_file() {
        let _home = TempHome::new();
        offer("1.0.0", "1.0.0", "");
        let mut seen = Vec::new();
        ensure("auto", &mut |v, done, total| seen.push((v.to_string(), done, total))).unwrap();
        assert_eq!(runner::find("auto").unwrap(), program("1.0.0"));
        let last = seen.last().unwrap();
        assert!(last.0 == "1.0.0" && last.1 == last.2 && last.1 > 0, "{last:?}");
        assert_eq!(get().unwrap(), None);
        for version in ["1.1.0", "1.2.0"] {
            offer(version, version, "");
            assert_eq!(get().unwrap().as_deref(), Some(version));
        }
        // the one before stays, older ones go
        assert!(program("1.1.0").exists() && !program("1.0.0").exists());
        // the file can take a version back
        offer("1.1.0", "1.1.0", "");
        assert_eq!(get().unwrap().as_deref(), Some("1.1.0"));
        assert_eq!(runner::find("auto").unwrap(), program("1.1.0"));
    }

    #[test]
    fn a_bad_download_changes_nothing() {
        let _home = TempHome::new();
        offer("1.0.0", "1.0.0", "");
        get().unwrap();
        offer_file("1.1.0", tarball("1.1.0", ""), &"0".repeat(64));
        assert!(format!("{:#}", get().unwrap_err()).contains("damaged"));
        offer("1.1.0", "", "");
        assert!(format!("{:#}", get().unwrap_err()).contains("doesn't start"));
        assert_eq!(get().unwrap(), None, "not downloaded over and over");
        assert_eq!(runner::find("auto").unwrap(), program("1.0.0"));
        assert!(!fs::read_dir(dir()).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with(".work-")));
    }

    #[test]
    fn butters_is_used_unless_its_too_old() {
        let _home = TempHome::new();
        let theirs = butter("1.0.0");
        offer("1.0.0", "1.0.0", "");
        assert_eq!(get().unwrap(), None);
        assert_eq!(runner::find("auto").unwrap(), theirs);
        offer("1.1.0", "1.1.0", "");
        get().unwrap();
        assert_eq!(runner::find("auto").unwrap(), program("1.1.0"));
        // it crashes before it ever worked: back to Butter's, and not tried again
        let back = recover(&program("1.1.0"), false, &mut |_, _, _| {}).unwrap();
        assert_eq!(back.path, theirs);
        assert_eq!(get().unwrap(), None);
        // Butter's crashes too, so it wasn't the new one's fault
        assert!(recover(&theirs, false, &mut |_, _, _| {}).is_none());
        assert_eq!(get().unwrap().as_deref(), Some("1.1.0"));
        // a newer one in Butter is someone's choice
        let newer = butter("2.0.0");
        fs::remove_dir_all(theirs.parent().unwrap().parent().unwrap()).unwrap();
        assert_eq!(runner::find("auto").unwrap(), newer);
        assert_eq!(get().unwrap(), None);
    }

    #[test]
    fn one_that_worked_isnt_taken_back() {
        let _home = TempHome::new();
        for version in ["1.0.0", "1.1.0"] {
            offer(version, version, "");
            get().unwrap();
        }
        worked(&program("1.1.0"));
        assert!(recover(&program("1.1.0"), false, &mut |_, _, _| {}).is_none());
        assert_eq!(runner::find("auto").unwrap(), program("1.1.0"));
        // but one Roblox has outgrown is replaced
        offer("1.2.0", "1.2.0", "");
        assert_eq!(recover(&program("1.1.0"), true, &mut |_, _, _| {}).unwrap().path, program("1.2.0"));
    }
}
