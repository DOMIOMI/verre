import { AtSignIcon, ChevronRightIcon, ChevronsDownUpIcon, ChevronsUpDownIcon, CopyIcon, FileDiffIcon, GitBranchIcon, RefreshCwIcon } from "lucide-react";
import { memo, useCallback, useEffect, useMemo, useState } from "react";
import { client } from "~/api/client";
import type { GitDiffResult, GitFileChange, GitInside, GitStatusResult, Item, ToolContent } from "~/api/types";
import { type MessageKey, useT } from "~/i18n";
import { cn, copyText } from "~/lib/utils";
import { actions, useStore } from "~/state/store";
import { errorMessage, toast } from "~/state/toast";
import { mentionComposerPath } from "../chat/Composer";
import { ThreadCwdContext } from "../chat/threadContext";
import { diffStats } from "../chat/diffLines";
import { DiffBlock } from "../chat/ToolDetails";
import { bodyOf, omittedBody } from "../chat/subagent";
import { ToolBodyLoader } from "../chat/toolBody";
import { OpenFileButton } from "../OpenFileButton";
import { Button } from "../ui/button";
import { LazyRows } from "../ui/LazyRows";
import { Tip } from "../ui/overlay";
import { Spinner } from "../ui/primitives";
import { DrawerCloseButton, DrawerHeader } from "./DrawerHeader";
import { splitName } from "./splitName";

const MAX_DIFF_CONCURRENCY = 4;
const SLOW_MS = 5000;

/** Converts a repo-root-relative path into a path relative to the thread's working directory. */
function relativePathForCwd(repoRoot: string | null | undefined, threadCwd: string | null, repoRelPath: string): string {
  if (!repoRoot || !threadCwd) return repoRelPath;
  const isWin = /^(?:[a-z]:[\\/]|\\\\)/i.test(repoRoot);
  const sep = (s: string) => (isWin ? s.replace(/^\\\\\?\\/, "").replace(/\\/g, "/") : s).replace(/\/+$/, "");
  const cleanRoot = sep(repoRoot);
  const cleanCwd = sep(threadCwd);
  const rel = (isWin ? repoRelPath.replace(/\\/g, "/") : repoRelPath).replace(/^\/+/, "");
  const norm = (s: string) => (isWin ? s.toLowerCase() : s);
  if (norm(cleanRoot) === norm(cleanCwd)) return rel;
  if (!norm(cleanCwd).startsWith(`${norm(cleanRoot)}/`)) return rel;
  const cwdSub = cleanCwd.slice(cleanRoot.length + 1).split("/").filter(Boolean);
  const targetParts = rel.split("/").filter(Boolean);
  let common = 0;
  while (common < cwdSub.length && common < targetParts.length && norm(cwdSub[common]!) === norm(targetParts[common]!)) {
    common += 1;
  }
  const ups = Array.from({ length: cwdSub.length - common }, () => "..");
  return [...ups, ...targetParts.slice(common)].join("/") || ".";
}

type DiffContent = Extract<ToolContent, { type: "diff" }>;

export interface EditedFile {
  path: string;
  additions: number;
  deletions: number;
  blocks: DiffContent[];
  /** Edits whose text still has to be read, or read again. */
  omitted: string[];
}

const EDIT_KINDS = new Set(["edit", "delete", "move"]);

type BlockStats = { path: string; block: DiffContent | null; additions: number; deletions: number };
/** Items keep their identity until they change, so diff stats are computed once per item. */
const statsCache = new WeakMap<Item, BlockStats[]>();

function blockStats(item: Extract<Item, { type: "tool_call" }>) {
  let cached = statsCache.get(item);
  if (!cached) {
    const diffs = bodyOf(item).filter((block) => block.type === "diff");
    cached =
      omittedBody(item)?.files.map((file, index) => ({ ...file, block: diffs[index]?.path === file.path ? diffs[index]! : null })) ??
      diffs.map((block) => ({ path: block.path, block, ...diffStats([block]) }));
    statsCache.set(item, cached);
  }
  return cached;
}

/** Files this thread's own tool calls changed, for folders that are not Git repositories. */
export function editedFiles(items: Item[]): EditedFile[] {
  const files = new Map<string, EditedFile>();
  for (const item of items) {
    if (item.type !== "tool_call" || !EDIT_KINDS.has(item.kind) || item.status === "failed") continue;
    for (const { path, block, additions, deletions } of blockStats(item)) {
      const entry = files.get(path) ?? { path, additions: 0, deletions: 0, blocks: [], omitted: [] };
      entry.additions += additions;
      entry.deletions += deletions;
      if (block) entry.blocks.push(block);
      if (omittedBody(item) && !entry.omitted.includes(item.id)) entry.omitted.push(item.id);
      files.set(path, entry);
    }
  }
  return [...files.values()];
}

export function useEditedFiles(threadId: string) {
  const items = useStore((s) => s.open[threadId]?.items);
  return useMemo(() => editedFiles(items ?? []), [items]);
}

/** How many files changed, counting those a folder entry stands for or the list leaves out. */
export function changedCount(status: GitStatusResult) {
  return status.total ?? status.files.reduce((sum, file) => sum + (file.files ?? 1), 0);
}

const STATUS_LETTER: Record<string, string> = {
  conflicted: "!", modified: "M", added: "A", deleted: "D", renamed: "R", untracked: "U", submodule: "S",
};
const STATUS_CLASS: Record<string, string> = {
  modified: "text-warning-foreground",
  added: "text-success-foreground",
  untracked: "text-success-foreground",
  deleted: "text-destructive-foreground",
  renamed: "text-info-foreground",
  submodule: "text-info-foreground",
  conflicted: "text-destructive-foreground",
};

function StatusLetter({ status }: { status: string }) {
  const t = useT();
  return (
    <span
      className={cn("w-3 shrink-0 text-center font-mono text-[11px] font-semibold", STATUS_CLASS[status] ?? "text-muted-foreground")}
      title={t(`changes.status.${STATUS_LETTER[status] ? status : "other"}` as MessageKey)}
    >
      {STATUS_LETTER[status] ?? "?"}
    </span>
  );
}

/** A path whose folder gives way entirely before the name does. */
function PathLabel({ path, oldPath }: { path: string; oldPath?: string }) {
  const folder = path.endsWith("/");
  const { dir, name } = splitPath(folder ? path.slice(0, -1) : path);
  const { stem, tail } = splitName(name);
  return (
    <span className="flex min-w-0 flex-1 items-center font-mono text-xs">
      <span className="shrink-[9999] overflow-hidden text-ellipsis whitespace-pre text-muted-foreground">
        {oldPath ? `${oldPath} → ` : null}
        {dir}
      </span>
      <span className="flex min-w-0 whitespace-pre text-foreground">
        <span className="min-w-0 overflow-hidden text-ellipsis">{stem}</span>
        <span className="shrink-0">
          {tail}
          {folder ? "/" : null}
        </span>
      </span>
    </span>
  );
}

function splitPath(path: string) {
  const index = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  return index < 0 ? { dir: "", name: path } : { dir: path.slice(0, index + 1), name: path.slice(index + 1) };
}

function Counts({ additions, deletions }: { additions: number | null; deletions: number | null }) {
  if (!additions && !deletions) return null;
  return (
    <span className="shrink-0 font-mono text-xs tabular-nums">
      {additions ? <span className="text-diff-addition-foreground">+{additions}</span> : null}
      {additions && deletions ? " " : null}
      {deletions ? <span className="text-diff-deletion-foreground">−{deletions}</span> : null}
    </span>
  );
}

function FileRow({
  path,
  file,
  additions,
  deletions,
  open,
  onToggle,
  openCwd,
  onMention,
}: {
  path: string;
  file?: GitFileChange;
  additions: number | null;
  deletions: number | null;
  open: boolean;
  onToggle: () => void;
  openCwd: string | null;
  onMention?: () => void;
}) {
  const t = useT();
  return (
    <div
      role="button"
      tabIndex={0}
      aria-expanded={open}
      onClick={onToggle}
      onKeyDown={(event) => {
        if (event.target === event.currentTarget && (event.key === "Enter" || event.key === " ")) {
          event.preventDefault();
          onToggle();
        }
      }}
      title={file?.oldPath ? `${file.oldPath} → ${path}` : path}
      className="group/file flex h-8 cursor-pointer select-none items-center gap-2 rounded-md px-2 text-sm outline-none hover:bg-accent/60 focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
    >
      <ChevronRightIcon className={cn("size-3.5 shrink-0 text-muted-foreground transition-transform", open && "rotate-90")} />
      {file ? <StatusLetter status={file.status} /> : null}
      <PathLabel path={path} oldPath={file?.oldPath} />
      {file?.files ? <span className="shrink-0 text-xs text-muted-foreground">{t("changes.folderFiles", { n: file.files })}</span> : null}
      <Counts additions={additions} deletions={deletions} />
      <div
        className="flex shrink-0 items-center gap-0.5 opacity-0 transition-opacity group-hover/file:opacity-100 focus-within:opacity-100 pointer-coarse:opacity-100"
        onClick={(event) => event.stopPropagation()}
      >
        {onMention ? (
          <Tip label={t("changes.mentionFile")}>
            <Button size="icon-xs" variant="ghost-muted" className="size-6" aria-label={t("changes.mentionFile")} onClick={onMention}>
              <AtSignIcon className="size-3.5" />
            </Button>
          </Tip>
        ) : null}
        <Tip label={t("open.copyFilePath")}>
          <Button
            size="icon-xs"
            variant="ghost-muted"
            className="size-6"
            aria-label={t("open.copyFilePath")}
            onClick={() => void copyText(path).then((ok) => ok && toast.success(t("common.copied")))}
          >
            <CopyIcon className="size-3.5" />
          </Button>
        </Tip>
        <OpenFileButton cwd={openCwd} path={path} />
      </div>
    </div>
  );
}

type DiffState = { result: GitDiffResult; error: null } | { result: null; error: string };

/** Reads that wait for one of the few running to end. */
const waiting: (() => void)[] = [];
let running = 0;

async function readDiff(params: { cwd: string; path: string; oldPath?: string }, wanted: () => boolean): Promise<DiffState | null> {
  if (running >= MAX_DIFF_CONCURRENCY) await new Promise<void>((resolve) => waiting.push(resolve));
  running += 1;
  try {
    if (!wanted()) return null;
    return { result: await client().request("workspace.gitDiff", params), error: null };
  } catch (error) {
    return { result: null, error: errorMessage(error) };
  } finally {
    running -= 1;
    waiting.shift()?.();
  }
}

/** The diff of one file, read again with every newer `status`. Until then the older one stays. */
function GitDiff({ cwd, file, status }: { cwd: string; file: GitFileChange; status: GitStatusResult }) {
  const t = useT();
  const [state, setState] = useState<DiffState | null>(null);
  const { path, oldPath } = file;
  useEffect(() => {
    let current = true;
    void readDiff({ cwd, path, ...(oldPath ? { oldPath } : {}) }, () => current).then((next) => {
      if (!current || !next) return;
      setState((last) => (last && JSON.stringify(last) === JSON.stringify(next) ? last : next));
    });
    return () => {
      current = false;
    };
  }, [cwd, path, oldPath, status]);
  const result = state?.result;
  const block = useMemo<DiffContent | null>(
    () => (result ? { type: "diff", path, oldText: result.oldText, newText: result.newText, unified: result.diff } : null),
    [result, path],
  );
  if (!state)
    return (
      <div className="flex justify-center py-3">
        <Spinner className="size-3.5 text-muted-foreground" />
      </div>
    );
  if (!result || !block) return <p className="px-3 py-2 text-xs text-destructive-foreground">{state.error}</p>;
  const [from, to] = (result.commits ?? []).map((commit) => commit?.slice(0, 10) ?? "—");
  const notes = [
    result.filter ? t("changes.filter", { name: result.filter }) : null,
    result.mode ? t("changes.mode", { from: result.mode[0], to: result.mode[1] }) : null,
    result.encoding ? t("changes.encoding", { name: result.encoding }) : null,
    result.commits ? t("changes.submoduleCommit", { from: from!, to: to! }) : null,
    file.status === "submodule" && result.inside?.files.length ? t("changes.submoduleDirty") : null,
    result.binary ? t("changes.binary") : null,
  ].filter((note) => note !== null);
  const text = !result.binary && !result.filter && !result.commits && !result.inside && !(result.mode && !result.diff);
  return (
    <>
      {notes.map((note) => (
        <p key={note} className="px-3 py-1.5 text-xs wrap-anywhere text-muted-foreground">{note}</p>
      ))}
      {result.inside ? <Inside {...result.inside} /> : null}
      {text ? <DiffBlock block={block} bare /> : null}
      {result.truncated && !result.binary ? <p className="border-t px-3 py-1.5 text-xs text-muted-foreground">{t("changes.truncated")}</p> : null}
    </>
  );
}

/** What a folder of new files or a submodule holds, by name. */
function Inside({ files, total }: GitInside) {
  const t = useT();
  if (files.length === 0) return null;
  return (
    <>
      <div className="max-h-96 overflow-y-auto py-1">
        <LazyRows count={files.length} rowHeight="1.5rem">
          {(index) => {
            const file = files[index]!;
            return (
              <div key={file.path} title={file.path} className="flex h-6 items-center gap-2 px-3 text-sm">
                <StatusLetter status={file.status} />
                <PathLabel path={file.path} oldPath={file.oldPath} />
                <Counts additions={file.additions} deletions={file.deletions} />
              </div>
            );
          }}
        </LazyRows>
      </div>
      {files.length < total ? (
        <p className="border-t px-3 py-1.5 text-xs text-muted-foreground">{t("changes.insideMore", { shown: files.length, n: total })}</p>
      ) : null}
    </>
  );
}

function Expanded({ children }: { children: React.ReactNode }) {
  return <div className="mx-2 mt-0.5 mb-2 overflow-hidden rounded-lg border bg-muted/60 dark:bg-white/[0.02]">{children}</div>;
}

const GitFile = memo(function GitFile({ threadId, cwd, file, status, open, canMention, onToggle }: {
  threadId: string;
  cwd: string;
  file: GitFileChange;
  status: GitStatusResult;
  open: boolean;
  canMention: boolean;
  onToggle: (path: string) => void;
}) {
  return (
    <div>
      <FileRow
        path={file.path}
        file={file}
        additions={file.additions}
        deletions={file.deletions}
        open={open}
        onToggle={() => onToggle(file.path)}
        openCwd={status.root ?? cwd}
        onMention={canMention ? () => mentionComposerPath(threadId, relativePathForCwd(status.root, cwd, file.path)) : undefined}
      />
      {open ? (
        <Expanded>
          <GitDiff cwd={cwd} file={file} status={status} />
        </Expanded>
      ) : null}
    </div>
  );
});

const Edited = memo(function Edited({ threadId, cwd, file, open, canMention, onToggle }: {
  threadId: string;
  cwd: string;
  file: EditedFile;
  open: boolean;
  canMention: boolean;
  onToggle: (path: string) => void;
}) {
  return (
    <div>
      <FileRow
        path={file.path}
        additions={file.additions}
        deletions={file.deletions}
        open={open}
        onToggle={() => onToggle(file.path)}
        openCwd={cwd}
        onMention={canMention ? () => mentionComposerPath(threadId, file.path) : undefined}
      />
      {open ? (
        <Expanded>
          {file.blocks.map((block, index) => (
            <div key={index} className={cn(index > 0 && "border-t")}>
              <DiffBlock block={block} bare />
            </div>
          ))}
          {file.omitted.length > 0 ? (
            <div className="flex justify-center px-3 py-2">
              <ToolBodyLoader threadId={threadId} itemIds={file.omitted} />
            </div>
          ) : null}
        </Expanded>
      ) : null}
    </div>
  );
});

/** True once `busy` has lasted long enough to say so. */
function useSlow(busy: boolean) {
  const [slow, setSlow] = useState(false);
  useEffect(() => {
    if (!busy) return;
    const timer = setTimeout(() => setSlow(true), SLOW_MS);
    return () => {
      clearTimeout(timer);
      setSlow(false);
    };
  }, [busy]);
  return slow;
}

/** Read-only view of what changed in the thread's folder: Git's working tree, or this thread's own
 * edits when the folder is not a repository. */
export function ChangesPanel({ threadId }: { threadId: string }) {
  const t = useT();
  const summary = useStore((s) => s.threads[threadId] ?? s.open[threadId]?.summary);
  const cwd = summary?.cwd ?? null;
  const canMention = !!summary?.resumable;
  const status = useStore((s) => (cwd ? s.gitStatus[cwd] : undefined));
  const statusError = useStore((s) => (cwd ? s.gitStatusErrors[cwd] : undefined));
  const reading = useStore((s) => !!cwd && !!s.gitReading[cwd]);
  const slow = useSlow(reading);
  const edited = useEditedFiles(threadId);
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());

  const refresh = () => {
    if (cwd) void actions.refreshGitStatus(cwd);
  };
  useEffect(() => {
    setOpen(new Set());
    refresh();
  }, [cwd]);

  const repo = status?.isRepo ? status : null;
  const files = repo?.files ?? [];
  const showEdited = edited.length > 0 && files.length === 0;
  const total = repo ? changedCount(repo) : 0;
  const listed = files.reduce((sum, file) => sum + (file.files ?? 1), 0);
  const paths = (showEdited ? edited : files).map((file) => file.path);
  const allExpanded = paths.length > 0 && paths.every((path) => open.has(path));
  const toggle = useCallback(
    (path: string) =>
      setOpen((current) => {
        const next = new Set(current);
        if (!next.delete(path)) next.add(path);
        return next;
      }),
    [],
  );

  return (
    <>
      <DrawerHeader>
        <FileDiffIcon className="size-4 shrink-0 text-muted-foreground" />
        <span className="min-w-0 truncate text-sm font-medium">{t("changes.title")}</span>
        {repo?.branch ? (
          <span className="inline-flex min-w-0 items-center gap-1 text-xs text-muted-foreground @max-[16rem]:hidden" title={repo.root ?? undefined}>
            <GitBranchIcon className="size-3 shrink-0" />
            <span className="truncate font-mono">{repo.branch}</span>
          </span>
        ) : null}
        <div className="ms-auto flex shrink-0 items-center gap-0.5">
          {paths.length > 1 ? (
            <Tip label={allExpanded ? t("changes.collapseAll") : t("changes.expandAll")}>
              <Button
                size="icon-sm"
                variant="ghost"
                aria-label={allExpanded ? t("changes.collapseAll") : t("changes.expandAll")}
                onClick={() => setOpen(new Set(allExpanded ? [] : paths))}
              >
                {allExpanded ? <ChevronsDownUpIcon /> : <ChevronsUpDownIcon />}
              </Button>
            </Tip>
          ) : null}
          <Tip label={t("changes.refresh")}>
            <Button size="icon-sm" variant="ghost" aria-label={t("changes.refresh")} disabled={!cwd || reading} onClick={refresh}>
              {reading ? <Spinner className="size-3.5" /> : <RefreshCwIcon />}
            </Button>
          </Tip>
          <DrawerCloseButton />
        </div>
      </DrawerHeader>
      <ThreadCwdContext value={repo?.root ?? cwd}>
        <div className="min-h-0 flex-1 overflow-y-auto p-2">
          {slow ? <p className="px-2 pt-1 pb-1.5 text-xs text-muted-foreground">{t("changes.slow")}</p> : null}
          {!cwd ? (
            <p className="px-2 py-6 text-center text-sm text-muted-foreground">{t("changes.noFolder")}</p>
          ) : status === undefined && !statusError ? (
            <div className="flex justify-center py-10">
              <Spinner className="text-muted-foreground" />
            </div>
          ) : (
            <>
              {statusError ? (
                <div className="flex items-start gap-2 px-2 pt-1 pb-2 text-xs">
                  <div className="min-w-0 flex-1">
                    <p className="text-destructive-foreground">{t("changes.failed")}</p>
                    <p className="wrap-anywhere text-muted-foreground">{statusError}</p>
                  </div>
                  <Button size="xs" variant="outline" disabled={reading} onClick={refresh}>
                    <RefreshCwIcon />
                    {t("common.retry")}
                  </Button>
                </div>
              ) : null}
              {repo && files.length > 0 ? (
                <>
                  <div className="mb-1 px-2 pt-1 pb-1.5 text-xs text-muted-foreground">
                    {listed < total ? t("changes.showing", { shown: listed, n: total }) : t("changes.workingTree", { n: total })}
                  </div>
                  <LazyRows count={files.length} part={20} rowHeight="2rem">
                    {(index) => {
                      const file = files[index]!;
                      return (
                        <GitFile key={file.path} threadId={threadId} cwd={cwd} file={file} status={repo} open={open.has(file.path)} canMention={canMention} onToggle={toggle} />
                      );
                    }}
                  </LazyRows>
                </>
              ) : null}
              {showEdited ? (
                <>
                  <div className="mb-1 px-2 pt-1 pb-1.5 text-xs text-muted-foreground">
                    {repo && !statusError ? t("changes.cleanEdited") : t("changes.notRepo")}
                  </div>
                  <LazyRows count={edited.length} part={20} rowHeight="2rem">
                    {(index) => {
                      const file = edited[index]!;
                      return <Edited key={file.path} threadId={threadId} cwd={cwd} file={file} open={open.has(file.path)} canMention={canMention} onToggle={toggle} />;
                    }}
                  </LazyRows>
                </>
              ) : null}
              {files.length === 0 && !showEdited && !statusError ? (
                <p className="px-2 py-6 text-center text-sm text-muted-foreground">{repo ? t("changes.clean") : t("changes.notRepoEmpty")}</p>
              ) : null}
            </>
          )}
        </div>
      </ThreadCwdContext>
    </>
  );
}
