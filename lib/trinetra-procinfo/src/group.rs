//! Which processes make up one application (pure).
use crate::Proc;
use std::collections::HashMap;

/// Shells and system hosts: they start other applications, so they never absorb a child.
const NEVER_ABSORB: &[&str] = &[
    "explorer", "services", "svchost", "cmd", "powershell", "pwsh", "bash", "sh", "zsh", "windowsterminal", "openconsole", "conhost",
    "wininit", "winlogon", "systemd", "launchd",
];

/// Folders shared by unrelated programs; living under one says nothing about belonging together.
const SHARED_FOLDERS: &[&str] = &[
    "program files", "program files (x86)", "programs", "local", "roaming", "locallow", "appdata", "programdata", "windowsapps",
    "common files", "temp", "downloads", "desktop", "users", "bin", "usr", "opt", "sbin", "applications", "local/bin",
];

/// Maps processes to applications.
#[derive(Clone, Copy, Debug, Default)]
pub struct Grouper;

impl Grouper {
    /// `exes`: executable path by [`Proc::id`], where known. Returns the application id of every
    /// process by [`Proc::id`]: the lower-case executable path of the application's root process
    /// (version folders removed, so an update keeps the id), or its lower-case name when the path
    /// is hidden.
    #[must_use]
    pub fn assign(&self, procs: &[Proc], exes: &HashMap<String, String>) -> HashMap<String, String> {
        let by_id: HashMap<&str, &Proc> = procs.iter().map(|p| (p.id.as_str(), p)).collect();
        let path = |p: &Proc| exes.get(&p.id).map(|e| normalise(e));
        procs
            .iter()
            .map(|p| {
                let mut cur = p;
                // bounded: malformed input cannot loop
                for _ in 0..32 {
                    let Some(parent) = cur.parent_id.as_deref().and_then(|id| by_id.get(id)).copied() else { break };
                    let reused = matches!((parent.started_ms, cur.started_ms), (Some(a), Some(b)) if a > b);
                    if reused || !joins(cur, path(cur).as_deref(), parent, path(parent).as_deref()) {
                        break;
                    }
                    cur = parent;
                }
                (p.id.clone(), path(cur).unwrap_or_else(|| cur.name.to_lowercase()))
            })
            .collect()
    }
}

fn stem(name: &str) -> String {
    let n = name.to_lowercase();
    n.strip_suffix(".exe").map_or_else(|| n.clone(), str::to_owned)
}

fn joins(child: &Proc, child_exe: Option<&str>, parent: &Proc, parent_exe: Option<&str>) -> bool {
    if child_exe.is_some() && child_exe == parent_exe {
        return true;
    }
    if NEVER_ABSORB.contains(&stem(&parent.name).as_str()) {
        return false;
    }
    if stem(&child.name) == "msedgewebview2" {
        return true;
    }
    let (Some(c), Some(p)) = (child_exe, parent_exe) else { return false };
    let Some((folder, _)) = p.rsplit_once('/') else { return false };
    let last = folder.rsplit('/').next().unwrap_or("");
    let system = folder.ends_with("/windows") || folder.contains("/windows/");
    // a drive root ("c:") has no separator left
    !system && folder.contains('/') && !SHARED_FOLDERS.contains(&last) && c.starts_with(&format!("{folder}/"))
}

/// Lower case, `/` separators, version folders removed.
fn normalise(path: &str) -> String {
    let p = path.to_lowercase().replace('\\', "/");
    let (dirs, file) = p.rsplit_once('/').map_or(("", p.as_str()), |(d, f)| (d, f));
    if dirs.is_empty() {
        return p.clone();
    }
    let mut out: Vec<String> = dirs.split('/').filter(|s| !is_version(s.strip_prefix("app-").unwrap_or(s))).map(unversioned_package).collect();
    out.push(file.to_owned());
    out.join("/")
}

/// "1.2.3" or "149.0.3179.54"
fn is_version(s: &str) -> bool {
    s.split('.').count() >= 3 && s.split('.').all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Store packages: "name_1.2.3.0_x64__publisher" -> "name__publisher"
fn unversioned_package(segment: &str) -> String {
    let parts: Vec<&str> = segment.split('_').collect();
    match parts.as_slice() {
        [name, version, _, _, publisher] if is_version(version) => format!("{name}__{publisher}"),
        _ => segment.to_owned(),
    }
}
