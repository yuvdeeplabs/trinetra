//! Name rules: exclusions, sensitive names, and which folders may be watched.

use std::path::{Path, PathBuf};

/// The exclusions a new configuration starts with.
///
/// An entry without a path separator is a folder or file name (`*` matches any run of
/// characters), matched against every component *below* the watched folder. An entry with a
/// separator is a path prefix, absolute or relative to the watched folder.
#[must_use]
pub fn default_excluded() -> Vec<String> {
    [
        ".git",
        ".hg",
        ".svn",
        "node_modules",
        "target",
        "__pycache__",
        ".venv",
        "venv",
        "AppData",
        ".cache",
        "Cache",
        "Caches",
        "CachedData",
        "Code Cache",
        "GPUCache",
        ".npm",
        ".cargo",
        ".rustup",
        ".gradle",
        // browser profiles
        "User Data",
        ".mozilla",
        "google-chrome",
        "chromium",
        "BraveSoftware",
        "$RECYCLE.BIN",
        "System Volume Information",
        // temporary and housekeeping files
        "*.tmp",
        "*.temp",
        "*.swp",
        "*.swx",
        "*~",
        "~$*",
        ".goutputstream-*",
        "*.sqlite-wal",
        "*.sqlite-shm",
        "*.sqlite-journal",
        "*.db-wal",
        "*.db-shm",
        "*.db-journal",
        "Thumbs.db",
        "desktop.ini",
        ".DS_Store",
    ]
    .map(String::from)
    .to_vec()
}

const SENSITIVE: &[&str] = &[
    ".ssh",
    ".gnupg",
    ".aws",
    ".azure",
    ".kube",
    "*.pem",
    "*.key",
    "*.pfx",
    "*.p12",
    "*.ppk",
    "*.keystore",
    "*.jks",
    ".env*",
    "*.env",
    "id_rsa*",
    "id_dsa*",
    "id_ecdsa*",
    "id_ed25519*",
    "*password*",
    "*passwd*",
    "*secret*",
    "credentials*",
    ".git-credentials",
    ".netrc",
    ".npmrc",
    "*wallet*",
    "*.kdbx",
    "*.kdb",
];

/// Folder names that give away something by themselves (unlike `.ssh`, which only says where).
const TELLING: &[&str] = &["*password*", "*passwd*", "*secret*", "credentials*"];

const HIDDEN: &str = "[hidden]";

/// `*` matches any run of characters; both sides must already be case-folded as wanted.
fn glob(pattern: &str, text: &str) -> bool {
    let (p, t) = (pattern.as_bytes(), text.as_bytes());
    let (mut i, mut j, mut star, mut mark) = (0, 0, None, 0);
    while j < t.len() {
        if i < p.len() && p[i] == b'*' {
            star = Some(i);
            mark = j;
            i += 1;
        } else if i < p.len() && p[i] == t[j] {
            i += 1;
            j += 1;
        } else if let Some(s) = star {
            i = s + 1;
            mark += 1;
            j = mark;
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == b'*')
}

fn any(patterns: &[&str], name: &str) -> bool {
    let name = name.to_lowercase();
    patterns.iter().any(|p| glob(p, &name))
}

fn is_sep(c: char) -> bool {
    c == '/' || (cfg!(windows) && c == '\\')
}

/// Case folding used to compare paths: Windows file names are case-insensitive.
pub(crate) fn fold(path: &str) -> String {
    if cfg!(windows) {
        path.to_lowercase().replace('/', "\\")
    } else {
        path.to_string()
    }
}

/// Whether a name on this path suggests keys, passwords or other secrets.
#[must_use]
pub fn sensitive(path: &str) -> bool {
    path.split(['/', '\\']).any(|c| any(SENSITIVE, c))
}

fn hide_name(name: &str) -> String {
    // a long or odd "extension" may be part of the secret
    match Path::new(name).extension().and_then(|e| e.to_str()) {
        Some(e) if e.len() <= 8 && e.chars().all(|c| c.is_ascii_alphanumeric()) => {
            format!("{HIDDEN}.{e}")
        }
        _ => HIDDEN.to_string(),
    }
}

/// Replaces the file name with `[hidden]`, keeping the extension and the folders (except
/// folders whose own name mentions a password, secret or credentials).
#[must_use]
pub fn redact(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut rest = path;
    while let Some(i) = rest.find(['/', '\\']) {
        let part = &rest[..i];
        out.push_str(if any(TELLING, part) { HIDDEN } else { part });
        out.push_str(&rest[i..=i]);
        rest = &rest[i + 1..];
    }
    out.push_str(&hide_name(rest));
    out
}

/// What leaves the crate for `path`, found under the watched folder `root`.
pub(crate) fn publish(root: &str, path: String) -> String {
    if !sensitive(&path) {
        return path;
    }
    match path.get(root.len()..) {
        Some(rest) if !rest.is_empty() => {
            let below = rest.trim_start_matches(is_sep);
            format!("{}{}", &path[..path.len() - below.len()], redact(below))
        }
        _ => redact(&path),
    }
}

/// The compiled exclusion list.
pub(crate) struct Excluded {
    names: Vec<String>,
    prefixes: Vec<String>,
}

impl Excluded {
    pub(crate) fn new(entries: &[String]) -> Self {
        let (mut names, mut prefixes) = (Vec::new(), Vec::new());
        for e in entries {
            let e = fold(e.trim());
            let e = e.trim_end_matches(is_sep);
            if e.is_empty() {
            } else if e.contains(is_sep) {
                prefixes.push(e.to_string());
            } else {
                names.push(e.to_string());
            }
        }
        Self { names, prefixes }
    }

    fn name(&self, name: &str) -> bool {
        self.names.iter().any(|p| glob(p, name))
    }

    fn prefix(&self, full: &str, relative: &str) -> bool {
        self.prefixes.iter().any(|p| {
            let text = if Path::new(p).has_root() || Path::new(p).is_absolute() {
                full
            } else {
                relative
            };
            text.match_indices(is_sep)
                .map(|(i, _)| i)
                .chain([text.len()])
                .any(|i| glob(p, &text[..i]))
        })
    }

    /// `full` and `root` are folded; `full` lies under `root`.
    pub(crate) fn matches(&self, root: &str, full: &str) -> bool {
        let rel = full
            .get(root.len()..)
            .unwrap_or("")
            .trim_start_matches(is_sep);
        rel.split(is_sep).any(|c| self.name(c)) || self.prefix(full, rel)
    }

    /// Only the folders above the last component: cheap to drop before coalescing, while
    /// excluded file names must still take part in rename pairing.
    pub(crate) fn inside(&self, root: &str, full: &str) -> bool {
        let rel = full
            .get(root.len()..)
            .unwrap_or("")
            .trim_start_matches(is_sep);
        match rel.rfind(is_sep) {
            Some(i) => {
                let parents = &rel[..i];
                let full = &full[..full.len() - (rel.len() - i)];
                parents.split(is_sep).any(|c| self.name(c)) || self.prefix(full, parents)
            }
            None => false,
        }
    }
}

/// `\\?\C:\x` becomes `C:\x`, `\\?\UNC\server\share` becomes `\\server\share`.
pub(crate) fn plain(path: &Path) -> PathBuf {
    let Some(s) = path.to_str() else {
        return path.to_path_buf();
    };
    if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{unc}"))
    } else {
        PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(s))
    }
}

/// Folders too busy to watch, as (folder, what it is, whether everything inside is refused too).
fn busy() -> Vec<(PathBuf, &'static str, bool)> {
    let env = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let mut out = Vec::new();
    if cfg!(windows) {
        for v in ["SystemRoot", "windir"] {
            out.extend(env(v).map(|p| (p, "the Windows folder", true)));
        }
        for v in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
            out.extend(env(v).map(|p| (p, "Program Files", true)));
        }
        out.extend(env("USERPROFILE").map(|p| (p, "your whole user profile", false)));
    } else {
        for p in ["/proc", "/sys", "/dev", "/usr", "/System"] {
            out.push((PathBuf::from(p), "a system folder", true));
        }
        out.extend(env("HOME").map(|p| (p, "your whole home folder", false)));
    }
    out
}

/// The canonical form of a folder that may be watched, or why it may not.
pub(crate) fn check_folder(folder: &Path) -> Result<PathBuf, String> {
    if !folder.is_absolute() {
        return Err("not a full path".into());
    }
    let real = plain(
        &folder
            .canonicalize()
            .map_err(|e| format!("not found or not accessible ({})", e.kind()))?,
    );
    if !real.is_dir() {
        return Err("not a folder".into());
    }
    if real.parent().is_none() {
        return Err("a whole drive produces too much activity; choose a folder in it".into());
    }
    let key = |p: &Path| PathBuf::from(fold(&p.to_string_lossy()));
    let here = key(&real);
    for (path, what, inside) in busy() {
        let other = key(&path.canonicalize().map_or(path, |p| plain(&p)));
        // a folder that contains a busy one is at least as busy
        if other.starts_with(&here) || (inside && here.starts_with(&other)) {
            return Err(format!(
                "{what} produces too much activity; choose a folder of your own files"
            ));
        }
    }
    Ok(real)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn p(s: &str) -> String {
        fold(&s.replace('/', std::path::MAIN_SEPARATOR_STR))
    }

    #[test]
    fn globs() {
        assert!(glob("*.tmp", "a.tmp") && glob("~$*", "~$doc") && glob("*a*b*", "xxaxxbxx"));
        assert!(!glob("*.tmp", "a.tmpx") && !glob("target", "targets"));
    }

    #[test]
    fn exclusions_apply_below_the_watched_folder() {
        let e = Excluded::new(&default_excluded());
        let root = p("/u/AppData/proj");
        assert!(!e.matches(&root, &p("/u/AppData/proj/a.txt")));
        assert!(e.matches(&root, &p("/u/AppData/proj/node_modules/x.js")));
        assert!(e.inside(&root, &p("/u/AppData/proj/.git/index")));
        assert!(e.matches(&root, &p("/u/AppData/proj/a.sqlite-wal")));
        assert!(!e.inside(&root, &p("/u/AppData/proj/a.tmp")));
    }

    #[test]
    fn path_prefixes() {
        let e = Excluded::new(&[p("/w/out"), p("sub/gen*")]);
        let root = p("/w");
        assert!(e.matches(&root, &p("/w/out/a")) && e.matches(&root, &p("/w/sub/generated/a")));
        assert!(!e.matches(&root, &p("/w/output/a")) && !e.matches(&root, &p("/w/sub/a")));
    }

    #[test]
    fn sensitive_names() {
        for s in [
            "/h/.ssh/config",
            "/h/a.PEM",
            "/h/.env.local",
            "/h/id_rsa.pub",
            "/h/My Passwords.xlsx",
            "/h/client_secret.json",
            "C:\\x\\credentials",
            "/h/wallet.dat",
            "/h/db.kdbx",
        ] {
            assert!(sensitive(s), "{s}");
        }
        assert!(!sensitive("/h/report.docx") && !sensitive("/h/environment.md"));
    }

    #[test]
    fn redaction_keeps_folder_and_extension() {
        assert_eq!(redact("/h/w/passwords.txt"), "/h/w/[hidden].txt");
        assert_eq!(redact("/h/secrets/a.json"), "/h/[hidden]/[hidden].json");
        assert_eq!(redact("/h/.env"), "/h/[hidden]");
        assert_eq!(redact("password.hunter2hunter2"), "[hidden]");
        // the watched folder stays, even when its own name is telling
        assert_eq!(
            publish("/h/secrets", "/h/secrets/a.txt".into()),
            "/h/secrets/[hidden].txt"
        );
        assert_eq!(publish("/h/w", "/h/w/a.txt".into()), "/h/w/a.txt");
    }

    #[test]
    fn refused_folders() {
        assert!(check_folder(Path::new("relative/x")).is_err());
        let root = if cfg!(windows) { "C:\\" } else { "/" };
        assert!(check_folder(Path::new(root)).unwrap_err().contains("drive"));
        let home = std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap();
        assert!(
            check_folder(Path::new(&home))
                .unwrap_err()
                .contains("too much")
        );
        if cfg!(windows) {
            for f in ["C:\\Windows\\System32", "C:\\Program Files", "C:\\Users"] {
                assert!(check_folder(Path::new(f)).is_err(), "{f}");
            }
        }
        assert!(check_folder(&std::env::temp_dir()).is_ok());
    }

    #[test]
    fn verbatim_prefix_is_stripped() {
        assert_eq!(plain(Path::new(r"\\?\C:\a")), PathBuf::from(r"C:\a"));
        assert_eq!(plain(Path::new(r"\\?\UNC\s\h")), PathBuf::from(r"\\s\h"));
    }
}
