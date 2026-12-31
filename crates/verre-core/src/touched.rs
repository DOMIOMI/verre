//! Which file a relative path in a reply means. Agents often work in another folder than the one
//! their session started in, such as a worktree, and name files from there.

use std::path::{Path, PathBuf};

use verre_proto::{Item, ItemKind, ToolKind, ToolStatus};

/// A file an agent read or changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Touched {
    path: PathBuf,
    edited: bool,
}

/// The names of a relative path, without the steps up it starts with. `None` for any other path.
fn names(path: &str) -> Option<Vec<&str>> {
    if path.starts_with(['/', '\\', '~']) || path.as_bytes().get(1) == Some(&b':') {
        return None;
    }
    let names: Vec<_> = path
        .split(['/', '\\'])
        .skip_while(|name| matches!(*name, "." | ".."))
        .filter(|name| !matches!(*name, "" | "."))
        .collect();
    (!names.is_empty() && !names.contains(&"..")).then_some(names)
}

fn same_name(a: &str, b: &str) -> bool {
    if cfg!(any(windows, target_os = "macos")) {
        a.to_lowercase() == b.to_lowercase()
    } else {
        a == b
    }
}

/// The files the calls in `items` touched whose path ends in `path`, the latest first.
pub(crate) fn matching(items: &[Item], cwd: Option<&str>, path: &str) -> Vec<Touched> {
    let Some(names) = names(path) else {
        return Vec::new();
    };
    let mut found: Vec<Touched> = Vec::new();
    for item in items.iter().rev() {
        let ItemKind::ToolCall(call) = &item.kind else {
            continue;
        };
        if matches!(call.status, ToolStatus::Failed | ToolStatus::Cancelled) {
            continue;
        }
        let edited = matches!(call.kind, ToolKind::Edit | ToolKind::Move);
        for location in &call.locations {
            // Looking at a path on a server signs in to it on Windows.
            if location.path.starts_with(['/', '\\']) && location.path[1..].starts_with(['/', '\\'])
            {
                continue;
            }
            let mut ends = location.path.rsplit(['/', '\\']);
            if !names
                .iter()
                .rev()
                .all(|name| ends.next().is_some_and(|end| same_name(name, end)))
            {
                continue;
            }
            let path = Path::new(cwd.unwrap_or_default()).join(&location.path);
            if !path.is_absolute() {
                continue;
            }
            match found.iter_mut().find(|known| known.path == path) {
                Some(known) => known.edited |= edited,
                None => found.push(Touched { path, edited }),
            }
        }
    }
    found
}

/// Whether `file` is the copy of `names` in another checkout than the one at `cwd`, rather than a
/// file of a package inside it that has the same names.
fn in_other_checkout(file: &Path, names: &[&str], cwd: Option<&Path>) -> bool {
    let Some(root) = file.ancestors().nth(names.len()) else {
        return false;
    };
    cwd.is_none_or(|cwd| !root.starts_with(cwd)) || root.join(".git").exists()
}

/// The touched file `path` means, or `None` when it is the one in `cwd`. A file that is there
/// gives way only to the copy the agent changed in another checkout, and a bare name never does:
/// every folder may have a README.
pub(crate) fn meant(cwd: Option<&Path>, path: &str, touched: &[Touched]) -> Option<PathBuf> {
    let names = names(path)?;
    let real = |path: &Path| {
        let path = std::fs::canonicalize(path).ok()?;
        path.is_file().then(|| crate::files::display_path(path))
    };
    let files: Vec<_> = touched
        .iter()
        .filter_map(|file| Some((real(&file.path)?, file.edited)))
        .collect();
    let named = cwd.and_then(|cwd| real(&cwd.join(path)));
    let mut edited = files.iter().filter(|(_, edited)| *edited);
    let chosen = match &named {
        None => edited.next().or(files.first()),
        Some(named) if names.len() < 2 || files.contains(&(named.clone(), true)) => None,
        Some(_) => edited.find(|(file, _)| in_other_checkout(file, &names, cwd)),
    };
    chosen.map(|(path, _)| path.clone())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use serde_json::json;

    use super::*;

    fn call(id: u32, kind: &str, status: &str, path: &Path) -> Item {
        serde_json::from_value(json!({
            "id": id.to_string(), "ordinal": id, "ts": null, "turnId": null, "type": "tool_call",
            "callId": id.to_string(), "kind": kind, "name": null, "title": "Tool", "status": status,
            "input": null, "output": null, "content": [], "childThreadIds": [],
            "locations": [{"path": path, "line": null}],
        }))
        .unwrap()
    }

    #[test]
    fn a_relative_path_is_the_file_the_agent_worked_on() {
        let root = tempfile::tempdir().unwrap();
        let root = crate::files::display_path(root.path().canonicalize().unwrap());
        let (main, tree) = (root.join("main"), root.join("tree"));
        for file in ["src/a.rs", "src/b.rs", "README.md"] {
            for base in [&main, &tree] {
                fs::create_dir_all(base.join("src")).unwrap();
                fs::write(base.join(file), "").unwrap();
            }
        }
        fs::write(tree.join("src/new.rs"), "").unwrap();
        let find = |items: &[Item], path: &str| {
            let cwd = main.to_str().unwrap();
            meant(Some(&main), path, &matching(items, Some(cwd), path))
        };
        let edit = [call(1, "edit", "completed", &tree.join("src/a.rs"))];
        assert_eq!(find(&edit, "src/a.rs"), Some(tree.join("src/a.rs")));
        assert_eq!(find(&edit, "./src/a.rs"), Some(tree.join("src/a.rs")));
        assert_eq!(find(&edit, "src/b.rs"), None);
        assert_eq!(find(&edit, "c/a.rs"), None);
        assert_eq!(find(&edit, "/src/a.rs"), None);
        assert_eq!(find(&edit, "src/../a.rs"), None);

        // A copy only read does not replace the one in the thread's folder, but serves for a
        // file that is not there.
        let read = [
            call(1, "read", "completed", &tree.join("src/a.rs")),
            call(2, "read", "completed", &tree.join("src/new.rs")),
        ];
        assert_eq!(find(&read, "src/a.rs"), None);
        assert_eq!(find(&read, "src/new.rs"), Some(tree.join("src/new.rs")));
        assert_eq!(find(&read, "new.rs"), Some(tree.join("src/new.rs")));

        let both = [
            call(1, "edit", "completed", &main.join("src/a.rs")),
            call(2, "edit", "completed", &tree.join("src/a.rs")),
        ];
        assert_eq!(find(&both, "src/a.rs"), None);

        // A package in the project has the same names inside; a checkout in it is another copy.
        for (folder, checkout) in [("packages/app", false), (".agent/worktrees/x", true)] {
            let copy = main.join(folder);
            fs::create_dir_all(copy.join("src")).unwrap();
            fs::write(copy.join("src/a.rs"), "").unwrap();
            if checkout {
                fs::write(copy.join(".git"), "gitdir: x").unwrap();
            }
            let inner = [call(1, "edit", "completed", &copy.join("src/a.rs"))];
            assert_eq!(
                find(&inner, "src/a.rs"),
                checkout.then(|| copy.join("src/a.rs"))
            );
        }

        let readme = [call(1, "edit", "completed", &tree.join("README.md"))];
        assert_eq!(find(&readme, "README.md"), None);
        let failed = [call(1, "edit", "failed", &tree.join("src/a.rs"))];
        assert_eq!(find(&failed, "src/a.rs"), None);
        let gone = [call(1, "edit", "completed", &tree.join("src/gone.rs"))];
        assert_eq!(find(&gone, "src/gone.rs"), None);
    }
}
