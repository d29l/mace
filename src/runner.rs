//! Finding Rosemary: the runner chosen in the settings, else Mace's own (see
//! `rosemary`) or a newer one Butter installed, else one on PATH.

use std::path::PathBuf;

use anyhow::bail;

use crate::{fsutil, paths, rosemary, upgrade};

#[derive(Clone, Debug)]
pub struct Runner {
    pub name: String,
    pub path: PathBuf,
    pub version: Option<String>,
}

fn butter_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![paths::data_home().join("butter/runners")];
    if !cfg!(test) { // tests have a data folder of their own, but not a home
        dirs.push(paths::home().join(".var/app/io.github.microlift.butter/data/butter/runners"));
    }
    dirs
}

/// `key = "value"` lines of a runner.toml.
fn fields(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let (key, value) = line.split_once('=')?;
            let key = key.trim();
            if key.is_empty() || !key.chars().all(|c| c.is_alphanumeric() || c == '_') {
                return None;
            }
            Some((key.to_string(), value.trim().trim_matches('"').to_string()))
        })
        .collect()
}

/// Butter's installed runners, newest install first, named as Butter names them.
pub fn butter_runners() -> Vec<Runner> {
    let mut found = Vec::new();
    for base in butter_dirs() {
        let Ok(entries) = std::fs::read_dir(&base) else { continue };
        for entry in entries.flatten() {
            let manifest = entry.path().join("runner.toml");
            let Ok(text) = std::fs::read_to_string(&manifest) else { continue };
            let fields = fields(&text);
            let get = |key: &str| fields.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
            let program = entry.path().join(get("executable").unwrap_or_else(|| "bin/rosemary".into()));
            if !fsutil::is_executable(&program) {
                continue;
            }
            let installed = get("installed").and_then(|v| v.parse::<u64>().ok()).unwrap_or_else(|| {
                manifest
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_secs())
            });
            let name = get("name").unwrap_or_else(|| entry.file_name().to_string_lossy().into_owned());
            let version = get("tag").map(|t| t.trim_start_matches('v').to_string());
            found.push((installed, Runner { name, path: program, version }));
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.into_iter().map(|(_, r)| r).collect()
}

/// What "auto" uses, if Mace or Butter installed any.
pub fn newest() -> Option<Runner> {
    let butters = butter_runners().into_iter().next();
    match (rosemary::installed(), butters) {
        (Some(mine), Some(theirs)) => {
            let newer = matches!((&theirs.version, &mine.version), (Some(t), Some(m)) if upgrade::is_newer(t, m));
            Some(if newer { theirs } else { mine })
        }
        (mine, theirs) => mine.or(theirs),
    }
}

pub fn find(choice: &str) -> anyhow::Result<PathBuf> {
    if !rosemary::is_auto(choice) {
        let path = match choice.strip_prefix("~/") {
            Some(rest) => paths::home().join(rest),
            None => PathBuf::from(choice),
        };
        if fsutil::is_executable(&path) {
            return Ok(path);
        }
        bail!("the chosen Rosemary is missing: {}", path.display());
    }
    if let Some(runner) = newest() {
        return Ok(runner.path);
    }
    if let Some(path) = fsutil::which("rosemary") {
        return Ok(path);
    }
    bail!("Rosemary isn't installed: `mace rosemary` installs it")
}
