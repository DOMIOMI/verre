use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    fs,
    io::{self, BufRead as _, Read, Seek, SeekFrom},
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use futures_util::{stream, StreamExt as _};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt as _};
use verre_agent_api::{AgentError, Result};
use verre_proto::rpc::{
    ErrorCode, FilePreviewContent, GitDiffResult, GitFileChange, GitInside, GitStatusResult,
    OpenExternalParams, OpenTarget, PreviewProblem, WorkspaceFileResult, WorktreeInfo,
    WorktreesResult,
};

use crate::{bad_request, files, internal};

#[cfg(target_os = "linux")]
mod system_open;
mod text;
#[cfg(not(target_os = "linux"))]
use open::that_detached as open_in_system;
#[cfg(target_os = "linux")]
use system_open::open_in_system;

const TEXT_LIMIT: usize = 256 * 1024;
const IMAGE_LIMIT: usize = 20 * 1024 * 1024;
pub(crate) const PDF_LIMIT: usize = 16 * 1024 * 1024;
/// Long enough for a large repository on a slow or remote disk; the clients say it is still busy.
const GIT_TIMEOUT: Duration = Duration::from_secs(60);
/// Entries listed at once.
const MAX_CHANGES: usize = 500;
/// A new folder with more files than this is listed as one entry.
const MAX_FOLDER: usize = 50;
/// How far into a file the preview looks for a line.
const SCAN_LIMIT: u64 = 512 * 1024 * 1024;
/// What the preview shows before a line it had to look for.
const LEAD: u64 = 64 * 1024;

pub(crate) struct Repository {
    root: PathBuf,
    config: Vec<String>,
    filters: HashSet<String>,
}

impl Repository {
    pub(crate) async fn discover(cwd: &Path) -> Result<Option<Self>> {
        if !cwd.is_dir() {
            return Ok(None);
        }
        let repo = Self {
            root: cwd.to_owned(),
            config: Vec::new(),
            filters: HashSet::new(),
        };
        let Some(output) = repo
            .run(&["rev-parse", "--show-toplevel"], usize::MAX)
            .await?
        else {
            return Ok(None);
        };
        let root = files::directory(Path::new(output.line()))?;
        if !files::normalize(cwd).starts_with(&root) {
            return Err(bad_request("Git work tree does not contain the workspace"));
        }
        Ok(Some(Self {
            root,
            config: Vec::new(),
            filters: HashSet::new(),
        }))
    }

    pub(crate) async fn discover_worktrees(cwd: &Path) -> Result<Option<Self>> {
        let repo = Self::discover(cwd).await?;
        if repo.is_some() || !cwd.is_dir() {
            return Ok(repo);
        }
        let mut bare = Self {
            root: cwd.to_owned(),
            config: Vec::new(),
            filters: HashSet::new(),
        };
        let Some(output) = bare
            .run(
                &["rev-parse", "--is-bare-repository", "--absolute-git-dir"],
                usize::MAX,
            )
            .await?
        else {
            return Ok(None);
        };
        let Some(root) = output.line().strip_prefix("true\n") else {
            return Ok(None);
        };
        bare.root = files::directory(Path::new(root))?;
        if !files::normalize(cwd).starts_with(&bare.root) {
            return Err(bad_request("Git directory does not contain the workspace"));
        }
        Ok(Some(bare))
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    async fn run(&self, args: &[&str], limit: usize) -> Result<Option<Capture>> {
        self.run_with(args, None, limit).await
    }

    async fn run_with(
        &self,
        args: &[&str],
        input: Option<Vec<u8>>,
        limit: usize,
    ) -> Result<Option<Capture>> {
        let mut cmd = tokio::process::Command::new("git");
        cmd.current_dir(&self.root)
            .args([
                "-c",
                "core.fsmonitor=false",
                "--no-optional-locks",
                "--literal-pathspecs",
            ])
            .args(&self.config)
            .args(args)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_COMMON_DIR")
            .env_remove("GIT_INDEX_FILE")
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        #[cfg(target_os = "linux")]
        verre_agent_api::process::remove_appimage_environment(cmd.as_std_mut());
        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(internal(error)),
        };
        let stdout = child.stdout.take().expect("piped git stdout");
        let stdin = child.stdin.take();
        let feed = async {
            if let (Some(mut stdin), Some(input)) = (stdin, input) {
                // Git may stop reading early; its exit status says whether that was a failure.
                let _ = stdin.write_all(&input).await;
            }
            Ok(())
        };
        let (status, data, ()) = tokio::time::timeout(GIT_TIMEOUT, async {
            tokio::try_join!(child.wait(), capture_async(stdout, limit), feed)
        })
        .await
        .map_err(|_| internal("Git command timed out"))?
        .map_err(internal)?;
        Ok(status.success().then_some(data))
    }

    /// Filters are programs the repository names, so none runs just to look at it. The names of
    /// those switched off are kept: what Git says about their files is then not to be trusted.
    async fn disable_filters(&mut self) -> Result<()> {
        let Some(keys) = self
            .run(
                &[
                    "config",
                    "--null",
                    "--name-only",
                    "--get-regexp",
                    r"^filter\..*\.(clean|process|required)$",
                ],
                usize::MAX,
            )
            .await?
        else {
            return Ok(());
        };
        for key in fields(&keys.data) {
            let key = std::str::from_utf8(key).map_err(internal)?;
            let required = key.ends_with(".required");
            let value = if required { "false" } else { "" };
            self.config.extend(["-c".into(), format!("{key}={value}")]);
            let name = key.strip_prefix("filter.").and_then(|key| {
                key.strip_suffix(".clean")
                    .or_else(|| key.strip_suffix(".process"))
            });
            self.filters.extend(name.map(str::to_owned));
        }
        Ok(())
    }

    /// The switched-off filter of each of `paths` that has one.
    async fn filtered<'a>(
        &self,
        paths: impl Iterator<Item = &'a str>,
    ) -> Result<HashMap<String, String>> {
        let mut input = Vec::new();
        for path in paths {
            input.extend_from_slice(path.as_bytes());
            input.push(0);
        }
        if self.filters.is_empty() || input.is_empty() {
            return Ok(HashMap::new());
        }
        let output = self
            .run_with(
                &["check-attr", "-z", "--stdin", "filter"],
                Some(input),
                usize::MAX,
            )
            .await?
            .ok_or_else(|| internal("Could not read Git attributes"))?;
        let fields: Vec<_> = fields(&output.data).map(String::from_utf8_lossy).collect();
        Ok(fields
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|entry| self.filters.contains(entry[2].as_ref()))
            .map(|entry| (entry[0].clone().into_owned(), entry[2].clone().into_owned()))
            .collect())
    }

    async fn head(&self) -> Result<Option<Capture>> {
        self.run(&["rev-parse", "--verify", "HEAD"], 128).await
    }

    async fn empty_tree(&self) -> Result<Capture> {
        self.run(&["hash-object", "-t", "tree", "--stdin"], 128)
            .await?
            .ok_or_else(|| internal("Could not resolve Git's empty tree"))
    }

    /// What the work tree is compared with: the last commit, or nothing before the first one.
    async fn base(&self) -> Result<Capture> {
        match self.head().await? {
            Some(head) => Ok(head),
            None => self.empty_tree().await,
        }
    }

    pub(crate) async fn status(mut self) -> Result<GitStatusResult> {
        let branch = match self.run(&["symbolic-ref", "--short", "HEAD"], 1024).await? {
            Some(branch) => Some(branch),
            None => self.run(&["rev-parse", "--short", "HEAD"], 128).await?,
        }
        .map(|branch| branch.line().to_owned());
        let GitInside { files, total } = self.changes().await?;
        let listed: u32 = files.iter().map(|file| file.files.unwrap_or(1)).sum();
        Ok(GitStatusResult {
            is_repo: true,
            root: Some(self.root.to_string_lossy().into_owned()),
            branch,
            dirty: !files.is_empty(),
            files,
            total: (listed < total).then_some(total),
        })
    }

    /// Every change against the last commit: conflicts first, then tracked files, then new ones.
    async fn changes(&mut self) -> Result<GitInside> {
        self.disable_filters().await?;
        let status = self
            .run(
                &[
                    "status",
                    "--porcelain=v2",
                    "-z",
                    "-unormal",
                    "--ignore-submodules=dirty",
                ],
                usize::MAX,
            )
            .await?
            .ok_or_else(|| internal("Could not read Git status"))?;
        let mut files = status_files(&status.data);
        self.add_dirty_submodules(&mut files).await?;
        let filtered = self
            .filtered(
                files
                    .iter()
                    .filter(|file| file.status != "untracked")
                    .map(|file| file.path.as_str()),
            )
            .await?;
        for file in &mut files {
            file.filter = filtered.get(&file.path).cloned();
        }
        self.open_new_folders(&mut files).await?;
        files.sort_by_key(|file| match file.status.as_str() {
            "conflicted" => 0,
            "untracked" => 2,
            _ => 1,
        });
        let total = files.iter().map(|file| file.files.unwrap_or(1)).sum();
        files.truncate(MAX_CHANGES);
        if files.iter().any(|file| file.status != "untracked") {
            let base = self.base().await?;
            let stats = self
                .run(
                    &[
                        "diff",
                        "--no-ext-diff",
                        "--no-textconv",
                        "--ignore-submodules=all",
                        "--numstat",
                        "-z",
                        "--find-renames",
                        base.line(),
                        "--",
                    ],
                    usize::MAX,
                )
                .await?
                .ok_or_else(|| internal("Could not read Git change counts"))?;
            apply_stats(&mut files, &stats.data);
        }
        Ok(GitInside { files, total })
    }

    /// Git would run the filters a submodule names to compare its files, so Verre asks about each
    /// submodule by itself, with those switched off.
    async fn add_dirty_submodules(&self, files: &mut Vec<GitFileChange>) -> Result<()> {
        if !self.root.join(".gitmodules").is_file() {
            return Ok(());
        }
        let Some(paths) = self
            .run(
                &[
                    "config",
                    "--null",
                    "--file",
                    ".gitmodules",
                    "--get-regexp",
                    r"^submodule\..*\.path$",
                ],
                usize::MAX,
            )
            .await?
        else {
            return Ok(());
        };
        let paths: Vec<String> = fields(&paths.data)
            .filter_map(|entry| {
                let value = entry.splitn(2, |byte| *byte == b'\n').nth(1)?;
                Some(String::from_utf8_lossy(value).into_owned())
            })
            .filter(|path| !files.iter().any(|file| file.path == *path))
            .collect();
        let dirty: Vec<Result<Option<String>>> = stream::iter(paths)
            .map(|path| async move {
                let Some(mut inner) = self.submodule(&path).await? else {
                    return Ok(None);
                };
                let changes = Box::pin(inner.changes()).await?;
                // What a filter manages may well be unchanged.
                let changed = changes.files.iter().any(|file| file.filter.is_none());
                Ok(changed.then_some(path))
            })
            .buffered(4)
            .collect()
            .await;
        for path in dirty {
            if let Some(path) = path? {
                files.push(GitFileChange {
                    path,
                    status: "submodule".into(),
                    ..Default::default()
                });
            }
        }
        Ok(())
    }

    /// The checked-out repository of the submodule at `path`.
    async fn submodule(&self, path: &str) -> Result<Option<Self>> {
        let Ok(root) = relative_path(path).and_then(|path| contained_path(&self.root, &path))
        else {
            return Ok(None);
        };
        // A link back to this repository would be read inside itself without end.
        if root == self.root {
            return Ok(None);
        }
        let inner = Self::discover(&root).await?;
        Ok(inner.filter(|inner| inner.root == root))
    }

    async fn new_files(&self, folder: Option<&str>) -> Result<Vec<String>> {
        let mut args = vec!["ls-files", "-z", "--others", "--exclude-standard", "--"];
        args.extend(folder);
        let output = self
            .run(&args, usize::MAX)
            .await?
            .ok_or_else(|| internal("Could not list untracked files"))?;
        Ok(fields(&output.data)
            .map(|path| String::from_utf8_lossy(path).into_owned())
            .collect())
    }

    /// Lists the files of new folders one by one, except where there are too many to read.
    async fn open_new_folders(&self, files: &mut Vec<GitFileChange>) -> Result<()> {
        if !files.iter().any(|file| file.path.ends_with('/')) {
            return Ok(());
        }
        let paths = self.new_files(None).await?;
        let new = |path: String, files: Option<u32>| GitFileChange {
            path,
            status: "untracked".into(),
            files,
            ..Default::default()
        };
        let mut opened = Vec::with_capacity(files.len());
        for file in files.drain(..) {
            if !file.path.ends_with('/') {
                opened.push(file);
                continue;
            }
            let from = paths.partition_point(|path| path.as_str() < file.path.as_str());
            let inside: Vec<&String> = paths[from..]
                .iter()
                .take_while(|path| path.starts_with(&file.path))
                .collect();
            if inside.len() > MAX_FOLDER {
                opened.push(new(file.path, Some(inside.len() as u32)));
            } else {
                opened.extend(inside.into_iter().map(|path| new(path.clone(), None)));
            }
        }
        *files = opened;
        Ok(())
    }

    /// The commit recorded for `path` where it is a submodule.
    async fn link(&self, args: &[&str]) -> Result<Option<String>> {
        let entry = self.run(args, 4096).await?.unwrap_or_default();
        Ok(entry
            .line()
            .strip_prefix("160000 ")
            .and_then(|rest| rest.split_whitespace().find(|word| word.len() >= 40))
            .map(str::to_owned))
    }

    /// The change of something that is not a file: a submodule or a folder of new files.
    async fn folder_diff(
        &self,
        path: &str,
        head: Option<&Capture>,
    ) -> Result<Option<GitDiffResult>> {
        let old = match head {
            Some(head) => self.link(&["ls-tree", head.line(), "--", path]).await?,
            None => None,
        };
        let staged = self.link(&["ls-files", "--stage", "--", path]).await?;
        if old.is_some() || staged.is_some() {
            let mut result = GitDiffResult {
                path: path.to_owned(),
                ..Default::default()
            };
            let mut new = staged;
            if let Some(mut inner) = self.submodule(path).await? {
                new = inner.head().await?.map(|head| head.line().to_owned());
                result.inside = Some(inner.changes().await?);
            }
            result.commits = (old != new).then_some((old, new));
            return Ok(Some(result));
        }
        if !self.root.join(path).is_dir() {
            return Ok(None);
        }
        let mut files = self.new_files(Some(path)).await?;
        let total = files.len() as u32;
        files.truncate(MAX_CHANGES);
        Ok(Some(GitDiffResult {
            path: path.to_owned(),
            inside: Some(GitInside {
                files: files
                    .into_iter()
                    .map(|path| GitFileChange {
                        path,
                        status: "untracked".into(),
                        ..Default::default()
                    })
                    .collect(),
                total,
            }),
            ..Default::default()
        }))
    }

    pub(crate) async fn diff(
        mut self,
        rel_path: &str,
        old_path: Option<&str>,
    ) -> Result<GitDiffResult> {
        let path = relative_path(rel_path)?;
        let full_path = contained_path(&self.root, &path)?;
        if full_path
            .strip_prefix(&self.root)
            .is_ok_and(has_git_component)
        {
            return Err(bad_request("Git metadata is outside the work tree files"));
        }
        let path = preview_relative(&path);
        let old_path = old_path
            .map(|path| relative_path(path).map(|path| preview_relative(&path)))
            .transpose()?;
        self.disable_filters().await?;
        let head = self.head().await?;
        if !full_path.is_file() {
            if let Some(result) = self.folder_diff(&path, head.as_ref()).await? {
                return Ok(result);
            }
        }
        let mut result = GitDiffResult {
            path: path.clone(),
            ..Default::default()
        };
        result.filter = self
            .filtered([path.as_str()].into_iter())
            .await?
            .remove(&path);
        if result.filter.is_some() {
            return Ok(result);
        }
        let old = match &head {
            Some(head) => {
                let before = old_path.as_deref().unwrap_or(&path);
                self.run(
                    &[
                        "show",
                        "--no-textconv",
                        &format!("{}:{before}", head.line()),
                    ],
                    TEXT_LIMIT,
                )
                .await?
            }
            None => None,
        };
        let new = tokio::task::spawn_blocking(move || read_diff_file(&full_path))
            .await
            .map_err(internal)??;
        result.truncated = old.iter().chain(&new).any(|data| data.truncated);
        let decoded = |side: Option<Capture>| {
            side.map(|data| {
                if data.binary && !data.wide() {
                    return Err(text::Undecodable::Binary);
                }
                text::decode(&data.data, data.truncated)
            })
            .transpose()
        };
        let (Ok(old), Ok(new)) = (decoded(old), decoded(new)) else {
            result.binary = true;
            return Ok(result);
        };
        let base = match head {
            Some(head) => head,
            None => self.empty_tree().await?,
        };
        let mut args = vec![
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--ignore-submodules=dirty",
            "--find-renames",
            base.line(),
            "--",
        ];
        args.extend(old_path.as_deref());
        args.push(&path);
        let diff = self
            .run(&args, TEXT_LIMIT)
            .await?
            .ok_or_else(|| internal("Could not read Git diff"))?;
        result.encoding = [&new, &old]
            .into_iter()
            .flatten()
            .find_map(|side| side.name());
        // Git's own text only makes sense when both sides are written the same way.
        let shared = match (&old, &new) {
            (Some(a), Some(b)) => (a.encoding == b.encoding && a.ascii()).then_some(a.encoding),
            (Some(a), None) | (None, Some(a)) => a.ascii().then_some(a.encoding),
            _ => None,
        };
        if let Some(encoding) = shared {
            let shown = match encoding {
                Some(encoding) => {
                    result.truncated |= diff.truncated;
                    text::decode_as(encoding, &diff.data)
                }
                None => diff.text(&mut result.truncated),
            };
            result.mode = changed_mode(&shown);
            result.diff = shown
                .lines()
                .any(|line| line.starts_with("@@ "))
                .then_some(shown);
        }
        result.old_text = old.map(|side| capped(side.text, &mut result.truncated));
        result.new_text = new.map(|side| capped(side.text, &mut result.truncated));
        Ok(result)
    }

    pub(crate) async fn worktrees(&self) -> Result<WorktreesResult> {
        let output = self
            .run(&["worktree", "list", "--porcelain", "-z"], usize::MAX)
            .await?
            .ok_or_else(|| internal("Could not list Git worktrees"))?;
        Ok(parse_worktrees(&output.data, &self.root))
    }
}

pub async fn git_status(cwd: &Path) -> Result<GitStatusResult> {
    match Repository::discover(cwd).await? {
        Some(repo) => repo.status().await,
        None => Ok(GitStatusResult::default()),
    }
}

pub async fn git_diff(cwd: &Path, rel_path: &str, old_path: Option<&str>) -> Result<GitDiffResult> {
    relative_path(rel_path)?;
    Repository::discover(cwd)
        .await?
        .ok_or_else(|| bad_request("Workspace is not inside a Git work tree"))?
        .diff(rel_path, old_path)
        .await
}

fn parse_worktrees(data: &[u8], root: &Path) -> WorktreesResult {
    let mut result = WorktreesResult {
        is_repo: true,
        ..Default::default()
    };
    let mut fields = data.split(|byte| *byte == 0);
    while let Some(path) = fields.find_map(|field| field.strip_prefix(b"worktree ")) {
        let path = files::normalize(Path::new(String::from_utf8_lossy(path).as_ref()));
        let is_main = result.main_root.is_none();
        let mut worktree = WorktreeInfo {
            path: path.to_string_lossy().into_owned(),
            is_main,
            is_current: path == root,
            branch: None,
            head: None,
            detached: false,
            exists: path.is_dir(),
        };
        if is_main {
            result.main_root = Some(worktree.path.clone());
        }
        let mut bare = false;
        for field in fields.by_ref().take_while(|field| !field.is_empty()) {
            if let Some(head) = field.strip_prefix(b"HEAD ") {
                worktree.head = Some(String::from_utf8_lossy(head).into_owned());
            } else if let Some(branch) = field.strip_prefix(b"branch refs/heads/") {
                worktree.branch = Some(String::from_utf8_lossy(branch).into_owned());
            } else if field == b"detached" {
                worktree.detached = true;
            } else if field == b"bare" {
                bare = true;
            }
        }
        if !bare {
            result.worktrees.push(worktree);
        }
    }
    result
}

pub(crate) fn read_file(
    cwd: Option<&Path>,
    raw: &str,
    line: Option<u32>,
    workspace_only: bool,
) -> Result<WorkspaceFileResult> {
    let relative = if workspace_only {
        Some(relative_path(raw)?)
    } else {
        None
    };
    let path = match &relative {
        Some(path) => path.clone(),
        None => files::expand_tilde(raw)?,
    };
    if !valid_preview_path(&path) {
        return Err(bad_request("Invalid file preview path"));
    }
    let target = match cwd {
        Some(cwd) => {
            let joined = cwd.join(path);
            if workspace_only {
                files::reject_links_under(cwd, &joined)?
            } else {
                joined
            }
        }
        None if !workspace_only && path.is_absolute() => path,
        None => return Err(bad_request("File preview requires a workspace directory")),
    };
    #[cfg(windows)]
    if cwd.is_some_and(|cwd| on_another_server(&target, cwd)) {
        return Err(bad_request("Path is outside the workspace"));
    }
    let canonical = fs::canonicalize(&target)
        .map(files::display_path)
        .map_err(|error| files::cannot_read(&target, &error, false))?;
    check_preview_target(&canonical, cwd)?;
    if canonical.is_dir() {
        let (path, resolved_path) = match (cwd, relative) {
            (Some(cwd), Some(relative)) => (
                preview_relative(&relative),
                preview_relative(canonical.strip_prefix(cwd).map_err(internal)?),
            ),
            _ => (raw.into(), canonical.to_string_lossy().into_owned()),
        };
        return Ok(WorkspaceFileResult {
            path,
            resolved_path,
            size_bytes: 0,
            content: FilePreviewContent::Directory {},
        });
    }
    if !canonical.is_file() {
        return Err(bad_request("Expected a regular file"));
    }

    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY);
    }
    let file = options.open(&canonical).map_err(internal)?;
    let metadata = file.metadata().map_err(internal)?;
    if !metadata.is_file() {
        return Err(bad_request("Expected a regular file"));
    }
    let resolved = files::display_path(opened_file_path(&file).map_err(internal)?);
    check_preview_target(&resolved, cwd)?;

    let extension = target
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let image = match extension.as_str() {
        "png" => Some(("image/png", b"\x89PNG\r\n\x1a\n".as_slice())),
        "jpg" | "jpeg" => Some(("image/jpeg", b"\xff\xd8\xff".as_slice())),
        "webp" => Some(("image/webp", b"RIFF".as_slice())),
        "gif" => Some(("image/gif", b"GIF".as_slice())),
        _ => None,
    };
    let is_pdf = extension == "pdf";
    let limit = if is_pdf {
        5
    } else if image.is_some() {
        IMAGE_LIMIT
    } else {
        TEXT_LIMIT
    };
    let mut data = Vec::new();
    (&file)
        .take(limit as u64 + 1)
        .read_to_end(&mut data)
        .map_err(internal)?;
    let size_bytes = metadata.len().max(data.len() as u64);
    let content = if is_pdf {
        if size_bytes > PDF_LIMIT as u64 {
            unsupported(
                PreviewProblem::PdfTooLarge,
                "PDF exceeds 16 MB preview limit",
            )
        } else if data.starts_with(b"%PDF-") {
            FilePreviewContent::Pdf {}
        } else {
            unsupported(PreviewProblem::Binary, "Binary file cannot be previewed")
        }
    } else if let Some((mime_type, magic)) = image {
        if size_bytes > IMAGE_LIMIT as u64 {
            unsupported(
                PreviewProblem::ImageTooLarge,
                "Image exceeds 20 MB preview limit",
            )
        } else if data.starts_with(magic)
            && match extension.as_str() {
                "webp" => data.get(8..12) == Some(b"WEBP"),
                "gif" => data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a"),
                _ => true,
            }
        {
            FilePreviewContent::Image {
                mime_type: mime_type.into(),
                base64: STANDARD.encode(data),
            }
        } else {
            unsupported(PreviewProblem::Binary, "Binary file cannot be previewed")
        }
    } else {
        let around = match line {
            Some(line) if data.len() > TEXT_LIMIT => {
                read_around(&file, &data[..TEXT_LIMIT], line).map_err(internal)?
            }
            _ => None,
        };
        match around {
            Some((first, data)) => text_preview(&data, &extension, Some(first)),
            None => text_preview(&data, &extension, None),
        }
    };
    let (path, resolved_path) = match (cwd, relative) {
        (Some(cwd), Some(relative)) => (
            preview_relative(&relative),
            preview_relative(resolved.strip_prefix(cwd).map_err(internal)?),
        ),
        _ => (raw.into(), resolved.to_string_lossy().into_owned()),
    };
    Ok(WorkspaceFileResult {
        path,
        resolved_path,
        size_bytes,
        content,
    })
}

pub(crate) fn open_pdf(
    cwd: Option<&Path>,
    raw: &str,
    remote: bool,
) -> Result<(fs::File, u64, String)> {
    let relative = if remote {
        Some(relative_path(raw)?)
    } else {
        None
    };
    let path = match &relative {
        Some(path) => path.clone(),
        None => files::expand_tilde(raw)?,
    };
    if !valid_preview_path(&path) {
        return Err(bad_request("Invalid file preview path"));
    }
    let target = match cwd {
        Some(cwd) => {
            let joined = cwd.join(path);
            if remote {
                files::reject_links_under(cwd, &joined)?
            } else {
                joined
            }
        }
        None if !remote && path.is_absolute() => path,
        None => return Err(bad_request("File preview requires a workspace directory")),
    };
    let extension = target
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if extension != "pdf" {
        return Err(bad_request("Only PDF files can be streamed here"));
    }
    let canonical = fs::canonicalize(&target)
        .map(files::display_path)
        .map_err(|error| files::cannot_read(&target, &error, false))?;
    check_preview_target(&canonical, cwd)?;
    if !canonical.is_file() {
        return Err(bad_request("Expected a regular file"));
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY);
    }
    let mut file = options.open(&canonical).map_err(internal)?;
    let metadata = file.metadata().map_err(internal)?;
    if !metadata.is_file() {
        return Err(bad_request("Expected a regular file"));
    }
    let resolved = files::display_path(opened_file_path(&file).map_err(internal)?);
    check_preview_target(&resolved, cwd)?;
    let size = metadata.len();
    if size > PDF_LIMIT as u64 {
        return Err(bad_request("PDF exceeds 16 MB preview limit"));
    }
    let mut header = [0u8; 5];
    let mut read = 0;
    while read < header.len() {
        let n = file.read(&mut header[read..]).map_err(internal)?;
        if n == 0 {
            break;
        }
        read += n;
    }
    if read < 5 || &header != b"%PDF-" {
        return Err(bad_request("File is not a valid PDF"));
    }
    file.seek(SeekFrom::Start(0)).map_err(internal)?;
    let name = resolved
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("document.pdf")
        .to_owned();
    Ok((file, size, name))
}

fn preview_relative(path: &Path) -> String {
    path.iter()
        .map(|part| part.to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn valid_preview_path(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && !has_git_component(path)
        && path.components().all(|part| match part {
            Component::ParentDir => false,
            Component::Normal(name) => valid_preview_name(&name.to_string_lossy()),
            #[cfg(windows)]
            Component::Prefix(prefix) => {
                matches!(
                    prefix.kind(),
                    std::path::Prefix::Disk(_) | std::path::Prefix::UNC(_, _)
                ) && !prefix.as_os_str().to_string_lossy().contains('\0')
            }
            _ => true,
        })
        && (!matches!(
            path.components().next(),
            Some(Component::Prefix(_)) | Some(Component::RootDir)
        ) || path.is_absolute())
}

#[cfg(not(windows))]
fn valid_preview_name(name: &str) -> bool {
    !name.contains('\0')
}

#[cfg(windows)]
fn valid_preview_name(name: &str) -> bool {
    if name.ends_with(['.', ' ']) || name.contains(['\0', ':', '<', '>', '"', '|', '?', '*']) {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or(name)
        .trim_end()
        .to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) && !stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|suffix| {
            matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

/// Windows signs in to a server as soon as a path on it is looked at, so a document must not get
/// one looked at by naming it.
#[cfg(windows)]
fn on_another_server(path: &Path, cwd: &Path) -> bool {
    let share = |path: &Path| match path.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_) => None,
            _ => Some(prefix.as_os_str().to_string_lossy().to_lowercase()),
        },
        _ => None,
    };
    share(path).is_some_and(|path| Some(path) != share(cwd))
}

fn check_preview_target(path: &Path, cwd: Option<&Path>) -> Result<()> {
    if !path.is_absolute() || !valid_preview_path(path) {
        return Err(bad_request("Invalid file preview path"));
    }
    if cwd.is_some_and(|cwd| !path.starts_with(cwd)) {
        return Err(bad_request("Path is outside the workspace"));
    }
    Ok(())
}

#[cfg(windows)]
fn opened_file_path(file: &fs::File) -> io::Result<PathBuf> {
    use std::{
        ffi::OsString,
        os::windows::{ffi::OsStringExt, io::AsRawHandle},
    };
    use windows_sys::Win32::Storage::FileSystem::GetFinalPathNameByHandleW;

    let handle = file.as_raw_handle();
    let len = unsafe { GetFinalPathNameByHandleW(handle, std::ptr::null_mut(), 0, 0) };
    if len == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut path = vec![0; len as usize];
    let count = unsafe { GetFinalPathNameByHandleW(handle, path.as_mut_ptr(), len, 0) };
    if count == 0 {
        return Err(io::Error::last_os_error());
    }
    if count >= len {
        return Err(io::Error::other("File path changed while opening"));
    }
    Ok(PathBuf::from(OsString::from_wide(&path[..count as usize])))
}

#[cfg(target_os = "linux")]
fn opened_file_path(file: &fs::File) -> io::Result<PathBuf> {
    use std::os::fd::AsRawFd;

    fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

#[cfg(target_os = "macos")]
fn opened_file_path(file: &fs::File) -> io::Result<PathBuf> {
    use std::{
        ffi::CStr,
        os::{fd::AsRawFd, unix::ffi::OsStrExt},
    };

    let mut path = [0 as libc::c_char; libc::MAXPATHLEN as usize];
    let result = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETPATH, path.as_mut_ptr()) };
    if result == -1 {
        return Err(io::Error::last_os_error());
    }
    let bytes = unsafe { CStr::from_ptr(path.as_ptr()) }.to_bytes();
    Ok(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn opened_file_path(_file: &fs::File) -> io::Result<PathBuf> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "File preview is unavailable on this platform",
    ))
}

/// The part of a large file around `line`, which `head` ends before, and the number of the first
/// line in it. `None` when the file has no such line.
fn read_around(mut file: &fs::File, head: &[u8], line: u32) -> io::Result<Option<(u32, Vec<u8>)>> {
    let breaks = |data: &[u8]| data.iter().filter(|byte| **byte == b'\n').count();
    let mut wanted = line.saturating_sub(1) as usize;
    if breaks(head) > wanted || head.starts_with(b"\xff\xfe") || head.starts_with(b"\xfe\xff") {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(0))?;
    let mut reader = io::BufReader::with_capacity(64 * 1024, file.take(SCAN_LIMIT));
    let mut target = 0;
    while wanted > 0 {
        let chunk = reader.fill_buf()?;
        if chunk.is_empty() {
            return Ok(None);
        }
        let mut used = chunk.len();
        for (at, _) in chunk.iter().enumerate().filter(|(_, byte)| **byte == b'\n') {
            wanted -= 1;
            if wanted == 0 {
                used = at + 1;
                break;
            }
        }
        reader.consume(used);
        target += used as u64;
    }
    let from = target.saturating_sub(LEAD);
    file.seek(SeekFrom::Start(from))?;
    let mut data = Vec::new();
    file.take(TEXT_LIMIT as u64).read_to_end(&mut data)?;
    let lead = ((target - from) as usize).min(data.len());
    if lead == data.len() {
        return Ok(None);
    }
    let skip = data[..lead]
        .iter()
        .position(|byte| *byte == b'\n')
        .map_or(0, |at| at + 1);
    let first = line - breaks(&data[skip..lead]) as u32;
    if let Some(end) = data[lead..].iter().rposition(|byte| *byte == b'\n') {
        data.truncate(lead + end + 1);
    }
    data.drain(..skip);
    Ok(Some((first, data)))
}

fn text_preview(data: &[u8], extension: &str, first_line: Option<u32>) -> FilePreviewContent {
    let truncated = first_line.is_some() || data.len() > TEXT_LIMIT;
    let binary = || unsupported(PreviewProblem::Binary, "Binary file cannot be previewed");
    let wide = data.starts_with(b"\xff\xfe") || data.starts_with(b"\xfe\xff");
    if !wide
        && data
            .iter()
            .any(|byte| *byte < b' ' && !matches!(byte, b'\n' | b'\r' | b'\t' | 0x0c))
    {
        return binary();
    }
    let decoded = match text::decode(&data[..data.len().min(TEXT_LIMIT)], truncated) {
        Ok(decoded) => decoded,
        Err(text::Undecodable::Binary) => return binary(),
        Err(text::Undecodable::Unknown) => {
            return unsupported(PreviewProblem::Encoding, "The text is not UTF-8")
        }
    };
    let language = match extension {
        "rs" => Some("rust"),
        "ts" | "tsx" | "mts" | "cts" => Some("typescript"),
        "js" | "jsx" | "mjs" | "cjs" => Some("javascript"),
        "json" | "jsonl" => Some("json"),
        "md" | "markdown" => Some("markdown"),
        "toml" => Some("toml"),
        "yml" | "yaml" => Some("yaml"),
        "py" => Some("python"),
        "css" => Some("css"),
        "html" | "htm" | "xml" | "svg" => Some("xml"),
        "sh" | "bash" | "zsh" => Some("bash"),
        "ps1" | "psm1" => Some("powershell"),
        "sql" => Some("sql"),
        "go" => Some("go"),
        "java" => Some("java"),
        "c" | "h" => Some("c"),
        "cc" | "cpp" | "hpp" => Some("cpp"),
        _ => None,
    };
    FilePreviewContent::Text {
        encoding: decoded.name(),
        text: decoded.text,
        language: language.map(str::to_owned),
        truncated,
        first_line,
    }
}

fn unsupported(problem: PreviewProblem, reason: &str) -> FilePreviewContent {
    FilePreviewContent::Unsupported {
        reason: reason.into(),
        problem: Some(problem),
    }
}

#[derive(Default)]
struct Capture {
    data: Vec<u8>,
    binary: bool,
    truncated: bool,
}

impl Capture {
    fn append(&mut self, bytes: &[u8], limit: usize) {
        let available = limit.saturating_sub(self.data.len()).min(bytes.len());
        self.data.extend_from_slice(&bytes[..available]);
        self.binary |= bytes.contains(&0);
        self.truncated |= available < bytes.len();
    }

    fn line(&self) -> &str {
        std::str::from_utf8(&self.data)
            .unwrap_or_default()
            .trim_end_matches(['\n', '\r'])
    }

    fn text(self, truncated: &mut bool) -> String {
        *truncated |= self.truncated;
        capped(String::from_utf8_lossy(&self.data).into_owned(), truncated)
    }

    /// UTF-16, whose zero bytes do not make it binary.
    fn wide(&self) -> bool {
        self.data.starts_with(b"\xff\xfe") || self.data.starts_with(b"\xfe\xff")
    }
}

fn capped(mut text: String, truncated: &mut bool) -> String {
    if text.len() > TEXT_LIMIT {
        *truncated = true;
        let mut end = TEXT_LIMIT;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

/// The parts of Git's `-z` output.
fn fields(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    data.split(|byte| *byte == 0)
        .filter(|field| !field.is_empty())
}

/// The file mode before and after, from the lines above a diff's first hunk.
fn changed_mode(diff: &str) -> Option<(String, String)> {
    let mut header = diff.lines().take_while(|line| !line.starts_with("@@ "));
    let old = header.find_map(|line| line.strip_prefix("old mode "))?;
    let new = header.find_map(|line| line.strip_prefix("new mode "))?;
    Some((old.into(), new.into()))
}

async fn capture_async(mut reader: impl AsyncRead + Unpin, limit: usize) -> io::Result<Capture> {
    let mut result = Capture::default();
    let mut chunk = [0; 8192];
    loop {
        let count = reader.read(&mut chunk).await?;
        if count == 0 {
            return Ok(result);
        }
        result.append(&chunk[..count], limit);
    }
}

fn read_diff_file(path: &Path) -> Result<Option<Capture>> {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(internal(error)),
    };
    if !metadata.is_file() {
        return Err(bad_request("Expected a regular file"));
    }
    let mut file = fs::File::open(path).map_err(internal)?;
    let mut data = Capture::default();
    let mut chunk = [0; 8192];
    loop {
        let count = file.read(&mut chunk).map_err(internal)?;
        if count == 0 {
            return Ok(Some(data));
        }
        data.append(&chunk[..count], TEXT_LIMIT);
    }
}

/// Reads `git status --porcelain=v2 -z`.
fn status_files(data: &[u8]) -> Vec<GitFileChange> {
    let mut records = data.split(|byte| *byte == 0);
    let mut files = Vec::new();
    while let Some(record) = records.next() {
        // Fields before the path, which may itself hold spaces.
        let before = match record.first() {
            Some(b'1') => 8,
            Some(b'2') => 9,
            Some(b'u') => 10,
            Some(b'?') => 1,
            _ => continue,
        };
        let mut parts = record.splitn(before + 1, |byte| *byte == b' ');
        let head: Vec<&[u8]> = parts.by_ref().take(before).collect();
        let Some(path) = parts.next() else { continue };
        let code = head.get(1).copied().unwrap_or_default();
        let mut old_path = None;
        let status = match head[0] {
            b"?" => "untracked",
            b"u" => "conflicted",
            kind => {
                if kind == b"2" {
                    old_path = records
                        .next()
                        .map(|path| String::from_utf8_lossy(path).into_owned());
                }
                if head[3..6].contains(&b"160000".as_slice()) {
                    "submodule"
                } else if kind == b"2" {
                    "renamed"
                } else if code.contains(&b'D') {
                    "deleted"
                } else if code.contains(&b'A') {
                    "added"
                } else if code.contains(&b'M') {
                    "modified"
                } else {
                    "other"
                }
            }
        };
        files.push(GitFileChange {
            path: String::from_utf8_lossy(path).into_owned(),
            status: status.into(),
            old_path,
            ..Default::default()
        });
    }
    files
}

fn apply_stats(files: &mut [GitFileChange], data: &[u8]) {
    let mut by_path = files
        .iter_mut()
        .filter(|file| file.filter.is_none())
        .map(|file| (file.path.clone(), file))
        .collect::<std::collections::HashMap<_, _>>();
    let mut records = data.split(|byte| *byte == 0);
    while let Some(record) = records.next() {
        let mut fields = record.splitn(3, |byte| *byte == b'\t');
        let (Some(added), Some(deleted), Some(mut path)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        if path.is_empty() {
            records.next();
            let Some(destination) = records.next() else {
                break;
            };
            path = destination;
        }
        if let Some(file) = by_path.get_mut(String::from_utf8_lossy(path).as_ref()) {
            file.additions = std::str::from_utf8(added)
                .ok()
                .and_then(|count| count.parse().ok());
            file.deletions = std::str::from_utf8(deleted)
                .ok()
                .and_then(|count| count.parse().ok());
        }
    }
}

fn has_git_component(path: &Path) -> bool {
    path.iter().any(|part| part.eq_ignore_ascii_case(".git"))
}

fn relative_path(path: &str) -> Result<PathBuf> {
    let path_buf = Path::new(path);
    if !path_buf
        .components()
        .any(|part| matches!(part, Component::Normal(_)))
        || path_buf
            .components()
            .any(|part| !matches!(part, Component::Normal(_) | Component::CurDir))
        || path.contains('\0')
        || (cfg!(windows) && path.contains(':'))
        || has_git_component(path_buf)
    {
        return Err(bad_request(
            "Expected a file path relative to the repository root",
        ));
    }
    Ok(path_buf
        .components()
        .filter(|part| matches!(part, Component::Normal(_)))
        .collect())
}

fn contained_path(root: &Path, path: &Path) -> Result<PathBuf> {
    let target = root.join(path);
    let mut existing = target.as_path();
    loop {
        match fs::canonicalize(existing) {
            Ok(canonical) => {
                let canonical = files::display_path(canonical);
                if !canonical.starts_with(root) {
                    return Err(bad_request("Path is outside the workspace"));
                }
                let suffix = target.strip_prefix(existing).map_err(internal)?;
                return if suffix.as_os_str().is_empty() {
                    Ok(canonical)
                } else {
                    Ok(canonical.join(suffix))
                };
            }
            Err(error)
                if error.kind() == io::ErrorKind::NotFound
                    && fs::symlink_metadata(existing).is_err() =>
            {
                existing = existing
                    .parent()
                    .ok_or_else(|| bad_request("Invalid workspace path"))?;
            }
            Err(_) => return Err(bad_request("Invalid workspace path")),
        }
    }
}

pub(crate) fn open_external(params: OpenExternalParams, editor: Option<&str>) -> Result<()> {
    let raw_cwd = params.cwd.trim();
    let (cwd, path) = if raw_cwd.is_empty() {
        let raw_path = params
            .path
            .as_deref()
            .map(str::trim)
            .filter(|path| !path.is_empty())
            .ok_or_else(|| bad_request("Expected a workspace directory or absolute path"))?;
        let expanded = files::expand_tilde(raw_path)?;
        if !expanded.is_absolute() {
            return Err(bad_request("Relative path requires a workspace directory"));
        }
        let resolved = fs::canonicalize(&expanded)
            .map(files::display_path)
            .map_err(|error| files::cannot_read(&expanded, &error, false))?;
        let base = if resolved.is_dir() {
            resolved.clone()
        } else {
            resolved
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| resolved.clone())
        };
        (base, Some(resolved))
    } else {
        let cwd = files::directory(Path::new(raw_cwd))?;
        let path = params
            .path
            .as_deref()
            .map(|raw| {
                let path = files::expand_tilde(raw)?;
                if !path.is_absolute()
                    && (path.has_root()
                        || matches!(path.components().next(), Some(Component::Prefix(_))))
                {
                    return Err(bad_request("Invalid workspace path"));
                }
                let resolved = fs::canonicalize(cwd.join(&path))
                    .map(files::display_path)
                    .map_err(|error| files::cannot_read(&path, &error, false))?;
                if !resolved.starts_with(&cwd) {
                    return Err(bad_request("Path is outside the workspace"));
                }
                Ok(resolved)
            })
            .transpose()?;
        (cwd, path)
    };
    match params.target {
        OpenTarget::Folder => match path.as_deref() {
            // A folder such as a macOS app would start instead of showing what is in it.
            Some(target)
                if target.is_file() || verre_proto::files::runs(&target.to_string_lossy()) =>
            {
                reveal_file(target, &cwd).map_err(no_opener)
            }
            Some(target) if target.is_dir() => open_folder(target).map_err(no_opener),
            _ => open_folder(&cwd).map_err(no_opener),
        },
        OpenTarget::Terminal => open_terminal(&cwd).map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => AgentError::new(ErrorCode::NoTerminal, error.to_string()),
            _ => no_opener(error),
        }),
        OpenTarget::Default => {
            let target = path
                .as_deref()
                .ok_or_else(|| bad_request("Expected a file to open"))?;
            if is_executable_file(target) {
                return Err(bad_request("The system would run this file, not open it"));
            }
            if target.is_dir() {
                return open_folder(target).map_err(no_opener);
            }
            open_in_system(target).map_err(no_opener)
        }
        OpenTarget::Editor => {
            let target = path.as_deref().unwrap_or(&cwd);
            let editors: &[&str] = match editor.unwrap_or("auto") {
                "auto" => &["cursor", "code", "zed"],
                "cursor" => &["cursor"],
                "code" => &["code"],
                "zed" => &["zed"],
                "system" => &[],
                command => {
                    let (program, args) =
                        editor_command(command, target, path.as_ref().and(params.line))
                            .ok_or_else(|| bad_request("The external editor command is empty"))?;
                    let program = find_program(&program)
                        .ok_or_else(|| no_opener("Configured external editor was not found"))?;
                    return launch(&program, &args, &cwd).map_err(no_opener);
                }
            };
            if let Some((name, program)) = editors
                .iter()
                .find_map(|name| editor_program(name).map(|program| (*name, program)))
            {
                let mut args = Vec::new();
                let mut location = target.as_os_str().to_owned();
                if path.is_some() {
                    if name != "zed" {
                        args.push("-g".into());
                    }
                    if let Some(line) = params.line {
                        location.push(format!(":{line}"));
                    }
                }
                args.push(location);
                return launch(&program, &args, &cwd).map_err(no_opener);
            }
            if !editors.is_empty() && editor.is_some_and(|name| name != "auto") {
                return Err(no_opener("Configured external editor was not found"));
            }
            // Desktops on Linux show these as text; elsewhere they may run.
            let shown = cfg!(target_os = "linux")
                && target
                    .extension()
                    .is_some_and(|ext| ["py", "pyw", "rb", "pl"].iter().any(|text| ext == *text));
            if path.is_some() && !shown && is_executable_file(target) {
                return Err(AgentError::new(
                    ErrorCode::NoEditor,
                    "No editor was found, and the system would run this file instead of opening it",
                ));
            }
            open_in_system(target).map_err(no_opener)
        }
    }
}

fn no_opener(error: impl std::fmt::Display) -> AgentError {
    AgentError::new(ErrorCode::NoOpener, error.to_string())
}

/// Whether the system would run the file rather than show it.
fn is_executable_file(path: &Path) -> bool {
    // A program without an extension runs in a terminal of its own there.
    #[cfg(target_os = "macos")]
    if path.extension().is_none() && is_program(path) {
        return true;
    }
    verre_proto::files::runs(&path.to_string_lossy())
}

/// A command as someone would write it in a terminal, split at spaces outside quotes. No shell
/// reads it, so nothing in a file name is ever run.
fn split_command(command: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    for c in command.chars() {
        match quote {
            Some(open) if c == open => quote = None,
            Some(_) => word.get_or_insert_default().push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            None if c.is_whitespace() => words.extend(word.take()),
            None => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    words
}

/// The program and arguments of a command the user wrote for their editor. `{file}` is what to
/// open, added at the end when the command does not say where it goes, and `{line}` its line.
/// Without a line, `{file}:{line}` is the file alone.
fn editor_command(
    command: &str,
    target: &Path,
    line: Option<u32>,
) -> Option<(String, Vec<OsString>)> {
    let mut words = split_command(command).into_iter();
    let program = words.next().filter(|program| !program.is_empty())?;
    let mut placed = false;
    let mut args: Vec<OsString> = words
        .map(|word| {
            let word = match line {
                Some(line) => word.replace("{line}", &line.to_string()),
                None => word
                    .replace("{file}:{line}", "{file}")
                    .replace("{line}", "1"),
            };
            let mut parts = word.split("{file}");
            let mut arg = OsString::from(parts.next().unwrap_or_default());
            for part in parts {
                placed = true;
                arg.push(target);
                arg.push(part);
            }
            arg
        })
        .collect();
    if !placed {
        args.push(target.into());
    }
    Some((program, args))
}

/// The file `name` runs: itself when it is a path, or the first of that name on `PATH`.
fn find_program(name: &str) -> Option<PathBuf> {
    let path = files::expand_tilde(name).ok()?;
    let dirs = if path.is_absolute() {
        vec![PathBuf::new()]
    } else if path.components().count() == 1 {
        std::env::split_paths(&std::env::var_os("PATH")?)
            .filter(|dir| dir.is_absolute())
            .collect()
    } else {
        return None;
    };
    dirs.iter().find_map(|dir| {
        let file = dir.join(&path);
        #[cfg(windows)]
        {
            let typed = path.extension().is_some().then(|| file.clone());
            typed
                .into_iter()
                .chain(["exe", "cmd", "bat"].map(|ext| {
                    let mut name = file.clone().into_os_string();
                    name.push(".");
                    name.push(ext);
                    PathBuf::from(name)
                }))
                .find(|file| file.is_file())
        }
        #[cfg(unix)]
        {
            is_program(&file).then_some(file)
        }
    })
}

#[cfg(unix)]
fn is_program(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;

    path.metadata()
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

fn editor_program(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths)
        .filter(|dir| dir.is_absolute())
        .find_map(|dir| {
            #[cfg(windows)]
            {
                let executable = dir.join(format!("{name}.exe"));
                if executable.is_file() {
                    return Some(executable);
                }
                let shim = dir.join(format!("{name}.cmd"));
                let bundled = dir.parent()?.join(match name {
                    "code" => "Code.exe",
                    "cursor" => "Cursor.exe",
                    _ => "zed.exe",
                });
                (shim.is_file() && bundled.is_file()).then_some(bundled)
            }
            #[cfg(unix)]
            {
                let executable = dir.join(name);
                is_program(&executable).then_some(executable)
            }
        })
}

fn open_folder(cwd: &Path) -> io::Result<()> {
    #[cfg(windows)]
    let program = "explorer.exe";
    #[cfg(target_os = "macos")]
    let program = "open";
    #[cfg(all(unix, not(target_os = "macos")))]
    let program = "xdg-open";
    launch(Path::new(program), &[cwd.as_os_str().to_owned()], cwd)
}

fn reveal_file(file: &Path, fallback_dir: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;

        let mut arg = OsString::from("/select,\"");
        arg.push(file.as_os_str());
        arg.push("\"");
        let child = Command::new("explorer.exe")
            .raw_arg(arg)
            .current_dir(fallback_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        drop(child);
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        launch(
            Path::new("open"),
            &[OsString::from("-R"), file.as_os_str().to_owned()],
            fallback_dir,
        )
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        open_folder(file.parent().unwrap_or(fallback_dir))
    }
}

#[cfg(windows)]
fn open_terminal(cwd: &Path) -> io::Result<()> {
    use std::os::windows::process::CommandExt;

    launch(
        Path::new("wt.exe"),
        &["-d".into(), cwd.as_os_str().into()],
        cwd,
    )
    .or_else(|_| {
        for program in ["powershell.exe", "pwsh.exe"] {
            match Command::new(program)
                .current_dir(cwd)
                .creation_flags(0x00000010)
                .spawn()
            {
                Ok(_) => return Ok(()),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            "No terminal application found",
        ))
    })
}

#[cfg(target_os = "macos")]
fn open_terminal(cwd: &Path) -> io::Result<()> {
    launch(
        Path::new("open"),
        &["-a".into(), "Terminal".into(), cwd.as_os_str().into()],
        cwd,
    )
}

#[cfg(all(unix, not(target_os = "macos")))]
fn open_terminal(cwd: &Path) -> io::Result<()> {
    // Those that hand the window to a running copy of themselves need to be told the folder.
    const TERMINALS: [(&str, &[&str]); 22] = [
        // The user's choice, on desktops that keep one.
        ("xdg-terminal-exec", &[]),
        ("x-terminal-emulator", &[]),
        ("gnome-terminal", &["--working-directory"]),
        ("ptyxis", &["--new-window", "--working-directory"]),
        ("kgx", &["--working-directory"]),
        ("konsole", &["--workdir"]),
        ("xfce4-terminal", &["--working-directory"]),
        ("mate-terminal", &["--working-directory"]),
        ("cosmic-term", &[]),
        ("deepin-terminal", &["--work-directory"]),
        ("lxterminal", &["--working-directory"]),
        ("qterminal", &["--workdir"]),
        ("tilix", &["--working-directory"]),
        ("terminator", &["--working-directory"]),
        ("ghostty", &[]),
        ("wezterm", &["start", "--cwd"]),
        ("alacritty", &["--working-directory"]),
        ("kitty", &["--directory"]),
        ("foot", &["--working-directory"]),
        ("rio", &["--working-dir"]),
        ("urxvt", &["-cd"]),
        ("xterm", &[]),
    ];
    let mut failed = None;
    let mut open = |program: &Path, args: &[OsString]| match launch(program, args, cwd) {
        Ok(()) => true,
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                failed = Some(error);
            }
            false
        }
    };
    let wanted = std::env::var("TERMINAL").unwrap_or_default();
    if let Some((program, args)) = split_command(&wanted).split_first() {
        let args: Vec<_> = args.iter().map(OsString::from).collect();
        if open(Path::new(program), &args) {
            return Ok(());
        }
    }
    for (program, flags) in TERMINALS {
        let mut args: Vec<_> = flags.iter().map(OsString::from).collect();
        if !flags.is_empty() {
            args.push(cwd.into());
        }
        if open(Path::new(program), &args) {
            return Ok(());
        }
    }
    Err(failed.unwrap_or_else(|| {
        io::Error::new(io::ErrorKind::NotFound, "No terminal application found")
    }))
}

fn launch(program: &Path, args: &[OsString], cwd: &Path) -> io::Result<()> {
    let mut command = Command::new(program);
    #[cfg(target_os = "linux")]
    verre_agent_api::process::remove_appimage_environment(&mut command);
    // A batch file would flash a console window of its own.
    #[cfg(windows)]
    if program
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"))
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    #[cfg_attr(windows, allow(unused_mut))]
    let mut child = command
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    // Explorer answers 1 even when it worked, so only Unix openers are asked how they did.
    #[cfg(unix)]
    {
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(1000);
        while std::time::Instant::now() < deadline {
            match child.try_wait()? {
                Some(status) if status.success() => return Ok(()),
                Some(status) => {
                    return Err(io::Error::other(format!("{}: {status}", program.display())))
                }
                None => std::thread::sleep(std::time::Duration::from_millis(20)),
            }
        }
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
    #[cfg(windows)]
    drop(child);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(cwd: &Path, args: &[&str]) {
        let output = Command::new("git")
            .current_dir(cwd)
            .args([
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.autocrlf=false",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn previews_utf8_source_images_and_unsupported_files() {
        let temp = tempfile::tempdir().unwrap();
        let cwd = files::normalize(temp.path());
        let mut source = "x".repeat(TEXT_LIMIT - 1);
        source.push_str("🙂\n");
        fs::write(cwd.join("source.rs"), &source).unwrap();
        let result = read_file(Some(&cwd), "./source.rs", None, true).unwrap();
        assert_eq!(result.path, "source.rs");
        assert_eq!(result.resolved_path, "source.rs");
        assert_eq!(result.size_bytes, source.len() as u64);
        assert_eq!(
            result.content,
            FilePreviewContent::Text {
                text: "x".repeat(TEXT_LIMIT - 1),
                language: Some("rust".into()),
                truncated: true,
                first_line: None,
                encoding: None,
            }
        );
        let svg = "<svg><script>example()</script></svg>";
        fs::write(cwd.join("sample.svg"), svg).unwrap();
        fs::create_dir(cwd.join("looks.js")).unwrap();
        let folder = read_file(Some(&cwd), "looks.js", None, true).unwrap();
        assert_eq!(folder.content, FilePreviewContent::Directory {});
        assert_eq!(folder.resolved_path, "looks.js");
        fs::write(cwd.join("Makefile"), "all:\n").unwrap();
        assert!(matches!(
            read_file(Some(&cwd), "Makefile", None, false)
                .unwrap()
                .content,
            FilePreviewContent::Text { .. }
        ));
        assert_eq!(
            read_file(Some(&cwd), "sample.svg", None, false)
                .unwrap()
                .content,
            FilePreviewContent::Text {
                text: svg.into(),
                language: Some("xml".into()),
                truncated: false,
                first_line: None,
                encoding: None,
            }
        );
        let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+a1X8AAAAASUVORK5CYII=";
        fs::write(cwd.join("image.png"), STANDARD.decode(png).unwrap()).unwrap();
        assert_eq!(
            read_file(Some(&cwd), "image.png", None, true)
                .unwrap()
                .content,
            FilePreviewContent::Image {
                mime_type: "image/png".into(),
                base64: png.into()
            }
        );
        for (name, data) in [
            ("invalid.png", b"text in a PNG file".as_slice()),
            ("binary.bin", b"text\0with NUL".as_slice()),
        ] {
            fs::write(cwd.join(name), data).unwrap();
            assert_eq!(
                read_file(Some(&cwd), name, None, true).unwrap().content,
                unsupported(PreviewProblem::Binary, "Binary file cannot be previewed"),
            );
        }
        fs::write(cwd.join("invalid.txt"), b"invalid \x81 \x8d").unwrap();
        assert_eq!(
            read_file(Some(&cwd), "invalid.txt", None, true)
                .unwrap()
                .content,
            unsupported(PreviewProblem::Encoding, "The text is not UTF-8"),
        );
        let image = fs::OpenOptions::new()
            .write(true)
            .open(cwd.join("image.png"))
            .unwrap();
        image.set_len(IMAGE_LIMIT as u64 + 1).unwrap();
        drop(image);
        assert_eq!(
            read_file(Some(&cwd), "image.png", None, true)
                .unwrap()
                .content,
            unsupported(
                PreviewProblem::ImageTooLarge,
                "Image exceeds 20 MB preview limit",
            ),
        );

        let pdf_bytes = b"%PDF-1.4\n1 0 obj\n<<>>\nendobj\n%%EOF\n";
        fs::write(cwd.join("doc.pdf"), pdf_bytes).unwrap();
        assert_eq!(
            read_file(Some(&cwd), "doc.pdf", None, true)
                .unwrap()
                .content,
            FilePreviewContent::Pdf {}
        );
        let (mut file, size, name) = open_pdf(Some(&cwd), "doc.pdf", true).unwrap();
        let mut streamed = Vec::new();
        file.read_to_end(&mut streamed).unwrap();
        assert_eq!(streamed, pdf_bytes);
        assert_eq!(size, pdf_bytes.len() as u64);
        assert_eq!(name, "doc.pdf");

        fs::write(cwd.join("fake.pdf"), b"not a pdf").unwrap();
        assert_eq!(
            read_file(Some(&cwd), "fake.pdf", None, true)
                .unwrap()
                .content,
            unsupported(PreviewProblem::Binary, "Binary file cannot be previewed")
        );
        assert!(open_pdf(Some(&cwd), "fake.pdf", true).is_err());

        let big_pdf = fs::OpenOptions::new()
            .write(true)
            .open(cwd.join("doc.pdf"))
            .unwrap();
        big_pdf.set_len(PDF_LIMIT as u64 + 1).unwrap();
        drop(big_pdf);
        assert_eq!(
            read_file(Some(&cwd), "doc.pdf", None, true)
                .unwrap()
                .content,
            unsupported(
                PreviewProblem::PdfTooLarge,
                "PDF exceeds 16 MB preview limit",
            )
        );
        assert!(open_pdf(Some(&cwd), "doc.pdf", true).is_err());
    }

    #[test]
    fn a_large_text_is_read_around_the_line_wanted() {
        let temp = tempfile::tempdir().unwrap();
        let cwd = files::normalize(temp.path());
        let log: String = (1..=12_000)
            .map(|n| format!("line {n} {}\n", "x".repeat(50)))
            .collect();
        fs::write(cwd.join("big.log"), &log).unwrap();
        let read = |line| match read_file(Some(&cwd), "big.log", line, true)
            .unwrap()
            .content
        {
            FilePreviewContent::Text {
                text,
                first_line,
                truncated: true,
                ..
            } => (text, first_line),
            other => panic!("{other:?}"),
        };
        let (text, first) = read(Some(9000));
        let first = first.unwrap() as usize;
        assert!(first > 1 && first < 9000 && text.len() <= TEXT_LIMIT);
        assert!(text.starts_with(&format!("line {first} ")) && text.ends_with('\n'));
        assert!(text
            .lines()
            .nth(9000 - first)
            .unwrap()
            .starts_with("line 9000 "));
        let (text, first) = read(Some(12_000));
        assert!(text.lines().last().unwrap().starts_with("line 12000 "));
        assert_eq!(
            text.lines().count(),
            12_000 - first.unwrap() as usize + 1,
            "the last line of the file ends the part"
        );
        for line in [None, Some(1), Some(100), Some(12_001), Some(99_999)] {
            let (text, first) = read(line);
            assert!(first.is_none() && text.starts_with("line 1 "), "{line:?}");
        }
        fs::write(cwd.join("small.txt"), "one\ntwo\n").unwrap();
        assert!(matches!(
            read_file(Some(&cwd), "small.txt", Some(2), true)
                .unwrap()
                .content,
            FilePreviewContent::Text {
                first_line: None,
                truncated: false,
                ..
            }
        ));
    }

    #[test]
    fn preview_requires_an_allowed_regular_file() {
        let temp = tempfile::tempdir().unwrap();
        let root = files::normalize(temp.path());
        let cwd = root.join("project");
        fs::create_dir_all(cwd.join(".git")).unwrap();
        fs::write(cwd.join(".git/config"), "metadata").unwrap();
        fs::write(cwd.join("sample.txt"), "workspace").unwrap();
        let outside = root.join("outside.txt");
        fs::write(&outside, "outside").unwrap();
        for path in [
            ".git/config",
            ".GIT/config",
            "../outside.txt",
            "any/../sample.txt",
        ] {
            for remote in [false, true] {
                assert_eq!(
                    read_file(Some(&cwd), path, None, remote).unwrap_err().code,
                    ErrorCode::BadRequest
                );
                let missing = read_file(Some(&cwd), "missing", None, remote);
                assert_eq!(missing.unwrap_err().code, ErrorCode::FileMissing);
            }
        }
        let absolute = cwd.join("sample.txt");
        let absolute = absolute.to_str().unwrap();
        assert_eq!(
            read_file(Some(&cwd), absolute, None, true)
                .unwrap_err()
                .code,
            ErrorCode::BadRequest
        );
        assert_eq!(
            read_file(Some(&cwd), absolute, None, false)
                .unwrap()
                .resolved_path,
            absolute
        );
        assert_eq!(
            read_file(None, outside.to_str().unwrap(), None, false)
                .unwrap()
                .size_bytes,
            7
        );
        assert_eq!(
            read_file(None, cwd.join(".git/config").to_str().unwrap(), None, false)
                .unwrap_err()
                .code,
            ErrorCode::BadRequest
        );
        assert_eq!(
            read_file(None, "sample.txt", None, true).unwrap_err().code,
            ErrorCode::BadRequest
        );

        #[cfg(windows)]
        for path in [
            "sample.txt:stream",
            "NUL.txt",
            r"\\.\NUL",
            r"\\?\C:\file.txt",
            "C:file.txt",
            ".git./config",
        ] {
            assert_eq!(
                read_file(Some(&cwd), path, None, false).unwrap_err().code,
                ErrorCode::BadRequest
            );
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;

            symlink(&outside, cwd.join("escape")).unwrap();
            symlink(cwd.join(".git/config"), cwd.join("metadata")).unwrap();
            symlink(cwd.join("sample.txt"), cwd.join("alias")).unwrap();
            for path in ["escape", "metadata"] {
                assert_eq!(
                    read_file(Some(&cwd), path, None, true).unwrap_err().code,
                    ErrorCode::BadRequest
                );
            }
            assert_eq!(
                read_file(Some(&cwd), "alias", None, true)
                    .unwrap()
                    .resolved_path,
                "sample.txt"
            );
        }
    }

    #[tokio::test]
    async fn worktree_list_identifies_main_linked_and_detached_checkouts() {
        let temp = tempfile::tempdir().unwrap();
        assert!(Repository::discover_worktrees(temp.path())
            .await
            .unwrap()
            .is_none());
        let main = temp.path().join("main repo");
        fs::create_dir(&main).unwrap();
        git(&main, &["init", "--initial-branch=verre-main"]);
        git(
            &main,
            &[
                "-c",
                "user.name=Verre Test",
                "-c",
                "user.email=verre-test@example.invalid",
                "commit",
                "--allow-empty",
                "-m",
                "Initial",
            ],
        );
        git(
            &main,
            &[
                "worktree",
                "add",
                "-b",
                "verre-linked",
                "../linked checkout",
            ],
        );
        git(&main, &["worktree", "add", "--detach", "../detached"]);
        let linked = files::normalize(&temp.path().join("linked checkout"));
        fs::create_dir(linked.join("nested")).unwrap();
        let index = fs::read(main.join(".git/index")).unwrap();
        let worktrees = Repository::discover(&linked.join("nested"))
            .await
            .unwrap()
            .unwrap()
            .worktrees()
            .await
            .unwrap();
        assert!(worktrees.is_repo);
        assert_eq!(worktrees.worktrees.len(), 3);
        let first = &worktrees.worktrees[0];
        assert_eq!(worktrees.main_root.as_deref(), Some(first.path.as_str()));
        assert_eq!(
            files::normalize(Path::new(&first.path)),
            files::normalize(&main)
        );
        assert!(first.is_main && !first.is_current && !first.detached);
        assert_eq!(first.branch.as_deref(), Some("verre-main"));
        assert!(first.head.is_some());
        let current = worktrees
            .worktrees
            .iter()
            .find(|entry| entry.is_current)
            .unwrap();
        assert_eq!(files::normalize(Path::new(&current.path)), linked);
        assert_eq!(current.branch.as_deref(), Some("verre-linked"));
        assert_eq!(current.head, first.head);
        assert!(!current.is_main && !current.detached);
        let detached = worktrees
            .worktrees
            .iter()
            .find(|entry| entry.detached)
            .unwrap();
        assert_eq!(detached.branch, None);
        assert_eq!(detached.head, first.head);
        assert!(worktrees.worktrees.iter().all(|entry| entry.exists));

        fs::remove_dir_all(&detached.path).unwrap();
        let after = Repository::discover(&main)
            .await
            .unwrap()
            .unwrap()
            .worktrees()
            .await
            .unwrap();
        let gone: Vec<_> = after
            .worktrees
            .iter()
            .filter(|entry| !entry.exists)
            .collect();
        assert_eq!(after.worktrees.len(), 3, "Git still lists it");
        assert_eq!(gone.len(), 1);
        assert_eq!(gone[0].path, detached.path);
        assert_eq!(fs::read(main.join(".git/index")).unwrap(), index);
        assert!(!main.join(".git/index.lock").exists());

        let bare = temp.path().join("bare.git");
        fs::create_dir(&bare).unwrap();
        git(&bare, &["init", "--bare"]);
        let worktrees = Repository::discover_worktrees(&bare)
            .await
            .unwrap()
            .unwrap()
            .worktrees()
            .await
            .unwrap();
        assert_eq!(
            worktrees,
            WorktreesResult {
                is_repo: true,
                main_root: Some(files::normalize(&bare).to_string_lossy().into_owned()),
                worktrees: Vec::new(),
            }
        );
    }

    #[tokio::test]
    async fn status_and_diff_cover_unborn_staged_and_unstaged_changes() {
        let root = tempfile::tempdir().unwrap();
        let cwd = root.path();
        assert_eq!(git_status(cwd).await.unwrap(), GitStatusResult::default());
        git(cwd, &["init", "--initial-branch=verre-test"]);
        git(cwd, &["config", "core.autocrlf", "false"]);
        git(cwd, &["config", "user.name", "Verre Test"]);
        git(cwd, &["config", "user.email", "verre-test@example.invalid"]);
        fs::write(cwd.join("tracked.txt"), "first\n").unwrap();
        git(cwd, &["add", "--", "tracked.txt"]);
        let unborn = git_status(cwd).await.unwrap();
        assert_eq!(unborn.branch.as_deref(), Some("verre-test"));
        assert_eq!(unborn.files[0].status, "added");
        assert_eq!(unborn.files[0].additions, Some(1));
        assert_eq!(
            git_diff(cwd, "tracked.txt", None).await.unwrap().old_text,
            None
        );

        git(cwd, &["commit", "-m", "Initial"]);
        fs::write(cwd.join("tracked.txt"), "first\nstaged\n").unwrap();
        git(cwd, &["add", "--", "tracked.txt"]);
        let index_before = fs::read(cwd.join(".git/index")).unwrap();
        fs::write(cwd.join("tracked.txt"), "first\nstaged\nunstaged\n").unwrap();
        fs::write(cwd.join("untracked.txt"), "untracked\n").unwrap();
        fs::create_dir(cwd.join("nested")).unwrap();
        let status = git_status(&cwd.join("nested")).await.unwrap();
        assert!(status.is_repo && status.dirty);
        assert_eq!(
            Path::new(status.root.as_deref().unwrap()),
            files::normalize(cwd)
        );
        assert_eq!(status.files[0].path, "tracked.txt");
        assert_eq!(status.files[0].additions, Some(2));
        assert_eq!(status.files[0].deletions, Some(0));
        assert_eq!(status.files[1].status, "untracked");
        let changed = git_diff(cwd, "tracked.txt", None).await.unwrap();
        assert_eq!(changed.old_text.as_deref(), Some("first\n"));
        assert_eq!(
            changed.new_text.as_deref(),
            Some("first\nstaged\nunstaged\n")
        );
        assert!(changed.diff.unwrap().contains("+unstaged"));
        assert_eq!(
            git_diff(cwd, "untracked.txt", None)
                .await
                .unwrap()
                .new_text
                .as_deref(),
            Some("untracked\n")
        );
        assert_eq!(fs::read(cwd.join(".git/index")).unwrap(), index_before);
        assert!(!cwd.join(".git/index.lock").exists());
        for path in ["../escape", "nested/../tracked.txt", ".git/config"] {
            assert_eq!(
                git_diff(cwd, path, None).await.unwrap_err().code,
                ErrorCode::BadRequest
            );
        }
    }

    fn commit(cwd: &Path) {
        git(cwd, &["add", "-A"]);
        git(
            cwd,
            &[
                "-c",
                "user.name=Verre",
                "-c",
                "user.email=verre@example.invalid",
                "commit",
                "-qm",
                "change",
            ],
        );
    }

    #[tokio::test]
    async fn renames_modes_and_conflicts_are_told_apart() {
        let temp = tempfile::tempdir().unwrap();
        let cwd = temp.path();
        git(cwd, &["init", "-q", "-b", "main"]);
        let lines: String = (0..20).map(|n| format!("line {n}\n")).collect();
        fs::write(cwd.join("old name.txt"), &lines).unwrap();
        fs::write(cwd.join("run.sh"), "echo\n").unwrap();
        fs::write(cwd.join("merge.txt"), "base\n").unwrap();
        commit(cwd);
        git(cwd, &["checkout", "-q", "-b", "other"]);
        fs::write(cwd.join("merge.txt"), "theirs\n").unwrap();
        commit(cwd);
        git(cwd, &["checkout", "-q", "main"]);
        fs::write(cwd.join("merge.txt"), "ours\n").unwrap();
        commit(cwd);
        let merge = Command::new("git")
            .current_dir(cwd)
            .args(["-c", "user.name=V", "-c", "user.email=v@example.invalid"])
            .args(["merge", "-q", "other"])
            .output()
            .unwrap();
        assert!(!merge.status.success());
        git(cwd, &["mv", "old name.txt", "new name.txt"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(cwd.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
        }
        let status = git_status(cwd).await.unwrap();
        assert_eq!(status.files[0].path, "merge.txt");
        assert_eq!(status.files[0].status, "conflicted");
        let conflict = git_diff(cwd, "merge.txt", None).await.unwrap();
        assert!(conflict.diff.unwrap().contains("<<<<<<<"));
        let renamed = status.files.iter().find(|f| f.status == "renamed").unwrap();
        assert_eq!(renamed.path, "new name.txt");
        assert_eq!(renamed.old_path.as_deref(), Some("old name.txt"));
        let diff = git_diff(cwd, "new name.txt", Some("old name.txt"))
            .await
            .unwrap();
        assert_eq!((diff.diff, diff.mode), (None, None));
        assert_eq!(diff.old_text, diff.new_text);
        #[cfg(unix)]
        {
            let diff = git_diff(cwd, "run.sh", None).await.unwrap();
            assert_eq!(diff.diff, None);
            assert_eq!(diff.mode, Some(("100644".into(), "100755".into())));
        }
        fs::write(
            cwd.join("new name.txt"),
            lines.replace("line 7\n", "seven\n"),
        )
        .unwrap();
        let diff = git_diff(cwd, "new name.txt", Some("old name.txt"))
            .await
            .unwrap()
            .diff
            .unwrap();
        assert!(diff.contains("-line 7\n+seven\n") && !diff.contains("+line 1\n"));
    }

    #[tokio::test]
    async fn new_folders_fold_and_the_true_total_is_kept() {
        let temp = tempfile::tempdir().unwrap();
        let cwd = temp.path();
        git(cwd, &["init", "-q"]);
        for (folder, count) in [("node_modules/pkg", 600), ("src/feature", 3)] {
            fs::create_dir_all(cwd.join(folder)).unwrap();
            for n in 0..count {
                fs::write(cwd.join(folder).join(format!("{n}.ts")), "x\n").unwrap();
            }
        }
        fs::write(cwd.join("zz-new-feature.ts"), "x\n").unwrap();
        let status = git_status(cwd).await.unwrap();
        let paths: Vec<_> = status
            .files
            .iter()
            .map(|file| (file.path.as_str(), file.files))
            .collect();
        assert_eq!(
            paths,
            [
                ("node_modules/", Some(600)),
                ("src/feature/0.ts", None),
                ("src/feature/1.ts", None),
                ("src/feature/2.ts", None),
                ("zz-new-feature.ts", None),
            ]
        );
        assert_eq!(status.total, None);
        let inside = git_diff(cwd, "node_modules/", None)
            .await
            .unwrap()
            .inside
            .unwrap();
        assert_eq!((inside.files.len(), inside.total), (MAX_CHANGES, 600));
        assert!(inside.files[0].path.starts_with("node_modules/pkg/"));

        for n in 0..601 {
            fs::write(cwd.join(format!("top-{n}.txt")), "x\n").unwrap();
        }
        let status = git_status(cwd).await.unwrap();
        assert_eq!(status.files.len(), MAX_CHANGES);
        assert_eq!(status.total, Some(600 + 3 + 1 + 601));
    }

    #[tokio::test]
    async fn a_file_behind_a_filter_is_not_shown_as_rewritten() {
        let temp = tempfile::tempdir().unwrap();
        let cwd = temp.path();
        git(cwd, &["init", "-q"]);
        let ran = cwd.join("ran");
        git(
            cwd,
            &["config", "filter.pointer.clean", "sh -c 'echo pointer'"],
        );
        fs::write(cwd.join(".gitattributes"), "*.csv filter=pointer\n").unwrap();
        fs::write(cwd.join("data.csv"), "1\n2\n").unwrap();
        fs::write(cwd.join("plain.txt"), "1\n").unwrap();
        commit(cwd);
        git(
            cwd,
            &[
                "config",
                "filter.pointer.clean",
                &format!("touch '{}'", ran.display()),
            ],
        );
        fs::write(cwd.join("data.csv"), "1\n2\n3\n").unwrap();
        fs::write(cwd.join("plain.txt"), "2\n").unwrap();
        let status = git_status(cwd).await.unwrap();
        let data = &status.files[0];
        assert_eq!(data.path, "data.csv");
        assert_eq!(data.filter.as_deref(), Some("pointer"));
        assert_eq!((data.additions, data.deletions), (None, None));
        assert_eq!(status.files[1].filter, None);
        assert_eq!(status.files[1].additions, Some(1));
        let diff = git_diff(cwd, "data.csv", None).await.unwrap();
        assert_eq!(diff.filter.as_deref(), Some("pointer"));
        assert!(diff.old_text.is_none() && diff.new_text.is_none() && diff.diff.is_none());
        assert!(!ran.exists(), "looking at changes runs no filter");
    }

    #[cfg(windows)]
    #[test]
    fn a_path_on_another_server_is_refused_unread() {
        let refused = |path: &str, cwd: &str| on_another_server(Path::new(path), Path::new(cwd));
        assert!(refused("//evil/share/a.png", r"C:\work"));
        assert!(refused(r"\\evil\share\a.png", r"\\wsl$\Ubuntu\work"));
        assert!(!refused(r"\\WSL$\Ubuntu\work\a.png", r"\\wsl$\Ubuntu\work"));
        assert!(!refused(r"D:\a.png", r"C:\work"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_submodule_linked_to_its_own_repository_is_not_read_forever() {
        let temp = tempfile::tempdir().unwrap();
        let cwd = temp.path();
        git(cwd, &["init", "-q"]);
        std::os::unix::fs::symlink(".", cwd.join("sub")).unwrap();
        fs::write(
            cwd.join(".gitmodules"),
            "[submodule \"sub\"]\n\tpath = sub\n\turl = ./sub\n",
        )
        .unwrap();
        commit(cwd);
        assert!(!git_status(cwd).await.unwrap().dirty);
    }

    #[tokio::test]
    async fn changes_inside_a_submodule_are_listed() {
        let temp = tempfile::tempdir().unwrap();
        let (library, cwd) = (temp.path().join("library"), temp.path().join("app"));
        for repo in [&library, &cwd] {
            fs::create_dir(repo).unwrap();
            git(repo, &["init", "-q"]);
        }
        fs::write(library.join("lib.rs"), "one\n").unwrap();
        commit(&library);
        git(
            &cwd,
            &[
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "--quiet",
                "add",
                library.to_str().unwrap(),
                "libs/core",
            ],
        );
        commit(&cwd);
        assert!(!git_status(&cwd).await.unwrap().dirty);

        let inner = cwd.join("libs/core");
        let ran = temp.path().join("ran");
        git(
            &inner,
            &[
                "config",
                "filter.evil.clean",
                &format!("touch '{}'", ran.display()),
            ],
        );
        fs::write(inner.join(".gitattributes"), "*.rs filter=evil\n").unwrap();
        fs::write(inner.join("lib.rs"), "two\n").unwrap();
        fs::write(inner.join("new.txt"), "x\n").unwrap();
        let status = git_status(&cwd).await.unwrap();
        assert_eq!(status.files.len(), 1);
        assert_eq!(status.files[0].path, "libs/core");
        assert_eq!(status.files[0].status, "submodule");
        let diff = git_diff(&cwd, "libs/core", None).await.unwrap();
        assert_eq!(diff.commits, None);
        let inside: Vec<_> = diff.inside.unwrap().files;
        assert_eq!(
            inside.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
            ["lib.rs", ".gitattributes", "new.txt"]
        );
        assert!(!ran.exists(), "a submodule's filters do not run either");

        git(&inner, &["config", "--unset", "filter.evil.clean"]);
        commit(&inner);
        let status = git_status(&cwd).await.unwrap();
        assert_eq!(status.files[0].status, "submodule");
        assert_eq!(status.files[0].additions, None);
        let diff = git_diff(&cwd, "libs/core", None).await.unwrap();
        let (old, new) = diff.commits.unwrap();
        assert!(old.is_some() && new.is_some() && old != new);
        assert!(diff.inside.unwrap().files.is_empty());
    }

    #[tokio::test]
    async fn diffs_of_other_encodings_show_the_words_that_changed() {
        let temp = tempfile::tempdir().unwrap();
        let cwd = temp.path();
        git(cwd, &["init", "-q"]);
        let gbk = |text: &str| encoding_rs::GB18030.encode(text).0.into_owned();
        let wide = |text: &str| -> Vec<u8> {
            [0xff, 0xfe]
                .into_iter()
                .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
                .collect()
        };
        fs::write(cwd.join("gbk.txt"), gbk("客户:张伟\n地址:北京\n")).unwrap();
        fs::write(cwd.join("wide.csv"), wide("名称,1\n")).unwrap();
        commit(cwd);
        fs::write(cwd.join("gbk.txt"), gbk("客户:李娜\n地址:北京\n")).unwrap();
        fs::write(cwd.join("wide.csv"), wide("名称,2\n")).unwrap();
        let diff = git_diff(cwd, "gbk.txt", None).await.unwrap();
        assert_eq!(diff.encoding.as_deref(), Some("gb18030"));
        assert!(diff
            .diff
            .unwrap()
            .contains("-客户:张伟\n+客户:李娜\n 地址:北京"));
        let diff = git_diff(cwd, "wide.csv", None).await.unwrap();
        assert_eq!(diff.encoding.as_deref(), Some("UTF-16LE"));
        assert!(!diff.binary && diff.diff.is_none());
        assert_eq!(diff.old_text.as_deref(), Some("名称,1\n"));
        assert_eq!(diff.new_text.as_deref(), Some("名称,2\n"));
    }

    #[tokio::test]
    async fn diff_caps_text_and_omits_binary_content() {
        let root = tempfile::tempdir().unwrap();
        let cwd = root.path();
        git(cwd, &["init"]);
        git(cwd, &["config", "core.autocrlf", "false"]);
        fs::write(cwd.join("large.txt"), "line\n".repeat(TEXT_LIMIT / 2)).unwrap();
        git(cwd, &["add", "large.txt"]);
        git(
            cwd,
            &[
                "-c",
                "user.name=Verre Test",
                "-c",
                "user.email=verre-test@example.invalid",
                "commit",
                "-m",
                "Initial",
            ],
        );
        fs::write(cwd.join("large.txt"), "changed\n".repeat(TEXT_LIMIT / 2)).unwrap();
        let large = git_diff(cwd, "large.txt", None).await.unwrap();
        assert!(large.truncated && !large.binary);
        for text in [large.old_text, large.new_text, large.diff] {
            assert_eq!(text.unwrap().len(), TEXT_LIMIT);
        }
        let mut binary = vec![b'x'; TEXT_LIMIT + 1];
        binary.push(0);
        fs::write(cwd.join("binary.bin"), binary).unwrap();
        let binary = git_diff(cwd, "binary.bin", None).await.unwrap();
        assert!(binary.binary && binary.truncated);
        assert!(binary.old_text.is_none() && binary.new_text.is_none() && binary.diff.is_none());
    }

    #[test]
    fn external_opener_rejects_traversal_and_unknown_editor() {
        let root = tempfile::tempdir().unwrap();
        let cwd = root.path().join("workspace");
        let outside = root.path().join("outside");
        fs::create_dir(&cwd).unwrap();
        fs::write(&outside, "").unwrap();
        let mut params = OpenExternalParams {
            cwd: cwd.to_string_lossy().into_owned(),
            target: OpenTarget::Editor,
            path: Some("../outside".into()),
            line: None,
            thread_id: None,
        };
        assert_eq!(
            open_external(params.clone(), None).unwrap_err().code,
            ErrorCode::BadRequest
        );
        params.path = Some(outside.to_string_lossy().into_owned());
        assert_eq!(
            open_external(params.clone(), None).unwrap_err().code,
            ErrorCode::BadRequest
        );
        params.path = None;
        assert_eq!(
            open_external(params.clone(), Some("no-such-editor --flag"))
                .unwrap_err()
                .code,
            ErrorCode::NoOpener
        );
        assert_eq!(
            open_external(params, Some("\"\"")).unwrap_err().code,
            ErrorCode::BadRequest
        );
        let missing = OpenExternalParams {
            cwd: String::new(),
            target: OpenTarget::Folder,
            path: Some("relative/file.txt".into()),
            line: None,
            thread_id: None,
        };
        assert_eq!(
            open_external(missing, None).unwrap_err().code,
            ErrorCode::BadRequest
        );
        let gone = OpenExternalParams {
            cwd: cwd.join("gone").to_string_lossy().into_owned(),
            target: OpenTarget::Folder,
            path: None,
            line: None,
            thread_id: None,
        };
        assert_eq!(
            open_external(gone, None).unwrap_err().code,
            ErrorCode::FolderMissing
        );
        #[cfg(unix)]
        {
            let run =
                |script: &str| launch(Path::new("sh"), &["-c".into(), script.into()], &cwd).is_ok();
            assert!(run("exit 0"));
            assert!(!run("exit 3"));
        }
        let exe = root.path().join("demo.exe");
        fs::write(&exe, "").unwrap();
        let blocked_exe = OpenExternalParams {
            cwd: String::new(),
            target: OpenTarget::Editor,
            path: Some(exe.to_string_lossy().into_owned()),
            line: None,
            thread_id: None,
        };
        assert_eq!(
            open_external(blocked_exe, Some("system")).unwrap_err().code,
            ErrorCode::NoEditor
        );
    }

    #[test]
    fn an_editor_command_is_split_without_a_shell_and_filled_in() {
        let run = |command: &str, line| {
            let (program, args) = editor_command(command, Path::new("/a b/$(x).rs"), line)?;
            let args: Vec<_> = args
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            Some((program, args))
        };
        let expect = |program: &str, args: &[&str]| {
            Some((
                program.to_owned(),
                args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>(),
            ))
        };
        assert_eq!(run("subl", Some(7)), expect("subl", &["/a b/$(x).rs"]));
        assert_eq!(
            run("idea --line {line} {file}", Some(7)),
            expect("idea", &["--line", "7", "/a b/$(x).rs"])
        );
        assert_eq!(
            run("idea --line {line} {file}", None),
            expect("idea", &["--line", "1", "/a b/$(x).rs"])
        );
        assert_eq!(
            run("subl {file}:{line}", Some(7)),
            expect("subl", &["/a b/$(x).rs:7"])
        );
        assert_eq!(
            run("subl {file}:{line}", None),
            expect("subl", &["/a b/$(x).rs"])
        );
        assert_eq!(
            run(r#""C:\Program Files\Ed\ed.exe" -n '{file}'"#, None),
            expect(r"C:\Program Files\Ed\ed.exe", &["-n", "/a b/$(x).rs"])
        );
        assert_eq!(run("  ", None), None);
    }

    #[test]
    fn the_default_program_never_gets_a_file_the_system_would_run() {
        let root = tempfile::tempdir().unwrap();
        let cwd = files::normalize(root.path());
        for name in ["run.sh", "Setup.EXE", "tool.py", "page.hta"] {
            fs::write(cwd.join(name), "").unwrap();
            let params = OpenExternalParams {
                cwd: cwd.to_string_lossy().into_owned(),
                target: OpenTarget::Default,
                path: Some(name.into()),
                line: None,
                thread_id: None,
            };
            let error = open_external(params, None).unwrap_err();
            assert_eq!(error.code, ErrorCode::BadRequest, "{name}");
        }
        // A link's own name does not hide what it leads to.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(cwd.join("run.sh"), cwd.join("notes.pdf")).unwrap();
            let params = OpenExternalParams {
                cwd: String::new(),
                target: OpenTarget::Default,
                path: Some(cwd.join("notes.pdf").to_string_lossy().into_owned()),
                line: None,
                thread_id: None,
            };
            assert_eq!(
                open_external(params, None).unwrap_err().code,
                ErrorCode::BadRequest
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_custom_editor_gets_the_file_and_line() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().unwrap();
        let cwd = files::normalize(root.path());
        let (file, seen, editor) = (cwd.join("app.js"), cwd.join("seen"), cwd.join("my editor"));
        fs::write(&file, "").unwrap();
        fs::write(
            &editor,
            format!("#!/bin/sh\nprintf '%s|' \"$@\" > '{}'\n", seen.display()),
        )
        .unwrap();
        fs::set_permissions(&editor, fs::Permissions::from_mode(0o755)).unwrap();
        let params = OpenExternalParams {
            cwd: cwd.to_string_lossy().into_owned(),
            target: OpenTarget::Editor,
            path: Some("app.js".into()),
            line: Some(12),
            thread_id: None,
        };
        let command = format!("'{}' +{{line}} {{file}}", editor.display());
        open_external(params, Some(&command)).unwrap();
        assert_eq!(
            fs::read_to_string(&seen).unwrap(),
            format!("+12|{}|", file.display())
        );
    }
}
