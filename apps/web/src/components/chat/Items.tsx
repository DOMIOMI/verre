import {
  BotIcon,
  BrainIcon,
  CheckIcon,
  CircleAlertIcon,
  CircleCheckIcon,
  CircleDashedIcon,
  CircleDotIcon,
  CopyIcon,
  FileIcon,
  FilePenIcon,
  FileTextIcon,
  FolderInputIcon,
  GitForkIcon,
  GlobeIcon,
  HistoryIcon,
  InfoIcon,
  ListTodoIcon,
  PencilIcon,
  PlugIcon,
  SearchIcon,
  ShieldOffIcon,
  ShieldQuestionIcon,
  SquareTerminalIcon,
  Trash2Icon,
  TriangleAlertIcon,
  WrenchIcon,
  XIcon,
} from "lucide-react";
import { memo, useContext, useDeferredValue, useEffect, useLayoutEffect, useMemo, useRef, useState, type MouseEvent } from "react";
import { flushSync } from "react-dom";
import type { ConfigOption, Item, ItemOf, ToolContent, ToolKind } from "~/api/types";
import { htmlLangTag, type MessageKey, type Translate, useLang, useT } from "~/i18n";
import { en } from "~/i18n/en";
import { digitOf } from "~/lib/digit";
import { clockTime, formatBytes, formatCountdown, formatDuration, formatTokens, linkMarkdown, requestHeading, startTime, threadLabel } from "~/lib/format";
import { revealHidden } from "~/lib/hiddenText";
import { completeMarkdown } from "~/lib/unfinishedMarkdown";
import { cn, copyText } from "~/lib/utils";
import { hostNow } from "~/state/hostClock";
import { actions, useStore } from "~/state/store";
import { useCanAutoAllow } from "../AutoAllow";
import { AgentIcon } from "../AgentIcon";
import { Button } from "../ui/button";
import { Popover, PopoverPopup, PopoverTrigger, Tip } from "../ui/overlay";
import { Kbd, Spinner } from "../ui/primitives";
import { ChildOutcome, exitCodeOf } from "./ChildOutcome";
import { Markdown } from "./Markdown";
import { recordedLabel } from "./optionChoices";
import { QuestionCard, useQuestionTitle } from "./QuestionCard";
import { ThreadIdContext, useUnobservedBefore } from "./threadContext";
import { includesMatch, useFindReveal } from "./threadFind";
import { ThreadFileMenu } from "../FileMenu";
import { diffStats } from "./diffLines";
import { DiffBlock, JsonBlock, TerminalBlock, TextBlock } from "./ToolDetails";
import { WorkLogDetails, WorkLogRow } from "./WorkLog";
import { bodyOf, omittedBody, subagentActivity, subagentItems, summed } from "./subagent";
import { ToolBodyLoader } from "./toolBody";
import type { TurnMeta } from "./turnMeta";

const toolIcons: Record<ToolKind, typeof WrenchIcon> = {
  read: FileTextIcon,
  edit: FilePenIcon,
  delete: Trash2Icon,
  move: FolderInputIcon,
  search: SearchIcon,
  execute: SquareTerminalIcon,
  think: BrainIcon,
  fetch: GlobeIcon,
  agent: BotIcon,
  mcp: PlugIcon,
  other: WrenchIcon,
};

function Timestamp({ ts }: { ts: number | null }) {
  const lang = useLang();
  if (!ts) return null;
  return (
    <span className="hidden shrink-0 text-2xs tabular-nums text-muted-foreground/70 opacity-0 transition-opacity group-hover/timeline-row:opacity-100 sm:inline">
      {clockTime(ts, false, htmlLangTag(lang))}
    </span>
  );
}

const COLLAPSE_HEIGHT_PX = 176;

function CollapsibleUserText({ itemId, text }: { itemId: string; text: string }) {
  const t = useT();
  const innerRef = useRef<HTMLDivElement>(null);
  const [overflowing, setOverflowing] = useState(false);
  const [expanded, setExpanded] = useState(false);
  useFindReveal((id) => id === itemId, () => setExpanded(true));

  /** Collapsing pulls the later conversation up, so the button stays where the reader clicked it. */
  const toggle = (event: MouseEvent<HTMLElement>) => {
    const button = event.currentTarget;
    const scroller = button.closest<HTMLElement>("[data-timeline-scroller]");
    const top = button.getBoundingClientRect().top;
    flushSync(() => setExpanded(!expanded));
    if (scroller && expanded) scroller.scrollTop += button.getBoundingClientRect().top - top;
  };

  useLayoutEffect(() => {
    const el = innerRef.current;
    if (!el) return;
    const measure = () => setOverflowing(el.scrollHeight > COLLAPSE_HEIGHT_PX + 12);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, [text]);

  return (
    <>
      <div
        className={cn(
          overflowing &&
            !expanded &&
            // Clip, not hidden: nothing can scroll a clipped box to show its middle.
            "max-h-44 overflow-clip [mask-image:linear-gradient(to_bottom,black_calc(100%-1.75rem),transparent)]",
        )}
      >
        <div ref={innerRef} data-find-text className="chat-prose whitespace-pre-wrap break-words text-sm leading-relaxed">
          {text}
        </div>
      </div>
      {overflowing ? (
        <Button
          size="xs"
          variant="ghost-muted"
          aria-expanded={expanded}
          className="mt-1 -ms-1.5 h-6 text-xs"
          onClick={toggle}
        >
          {expanded ? t("item.showLess") : t("item.showFull")}
        </Button>
      ) : null}
    </>
  );
}

/** Who wrote a message, for screen readers; everyone else sees it from the layout. */
function Speaker({ user }: { user?: boolean }) {
  const t = useT();
  const threadId = useContext(ThreadIdContext);
  const summary = useStore((s) => (threadId ? (s.open[threadId]?.summary ?? s.threads[threadId]) : undefined));
  const agent = useStore((s) => s.agents.find((info) => info.id === summary?.agentId)?.name) ?? summary?.agentId;
  // What a subagent was asked came from an agent, not from the user.
  const who = user ? (summary?.parent ? null : t("item.you")) : agent;
  return who ? <h2 className="sr-only select-none">{who}</h2> : null;
}

export const UserMessage = memo(function UserMessage({
  item,
  onEdit,
  editLabel,
  onRewindFiles,
}: {
  item: ItemOf<"user_message">;
  onEdit?: () => void;
  editLabel?: string;
  onRewindFiles?: () => void;
}) {
  const t = useT();
  const [copied, setCopied] = useState(false);
  const editText = editLabel ?? t("history.rollback");
  const text = item.content.flatMap((block) => (block.type === "text" ? [block.text] : [])).join("\n");
  const images = item.content.filter((block) => block.type === "image");
  const files = item.content.filter((block) => block.type === "file");
  return (
    <div className="group relative flex flex-col items-end gap-1">
      <Speaker user />
      {images.length > 0 ? (
        <div className="flex max-w-[80%] flex-wrap justify-end gap-1.5">
          {images.map((image, index) => {
            if (image.type !== "image") return null;
            const uri = image.uri && /^(?:https?:|blob:|data:image\/)/i.test(image.uri) ? image.uri : undefined;
            const src = image.data ? `data:${image.mimeType};base64,${image.data}` : uri;
            if (!src) return null;
            return (
              <button
                key={index}
                type="button"
                aria-label={t("image.expand")}
                onClick={() => actions.openLightbox({ src, alt: t("item.image") })}
                className="cursor-zoom-in rounded-xl outline-none focus-visible:ring-2 focus-visible:ring-ring"
              >
                <img alt={t("item.image")} src={src} className="max-h-40 max-w-56 rounded-xl border object-cover" />
              </button>
            );
          })}
        </div>
      ) : null}
      {text ? (
        <div className="min-w-0 max-w-[80%] rounded-2xl bg-message px-4 py-2.5 text-message-foreground">
          <CollapsibleUserText itemId={item.id} text={text} />
          {files.length > 0 ? (
            <div className="mt-2 flex flex-wrap gap-1.5">
              {files.map((file, index) =>
                file.type === "file" ? (
                  <span key={index} className="inline-flex max-w-full items-center gap-1 rounded-md bg-background/60 px-1.5 py-0.5 font-mono text-xs text-muted-foreground">
                    <FileIcon className="size-3 shrink-0" />
                    <span className="truncate">{file.path}</span>
                  </span>
                ) : null,
              )}
            </div>
          ) : null}
        </div>
      ) : null}
      <div className="flex items-center gap-1.5 pe-1 text-xs tabular-nums text-muted-foreground opacity-0 transition-opacity focus-within:opacity-100 group-hover:opacity-100 pointer-coarse:opacity-100">
        <span>{clockTime(item.ts)}</span>
        <Button
          size="icon-xs"
          variant="ghost-muted"
          className="size-5"
          aria-label={t("common.copy")}
          onClick={() => {
            void copyText(text).then(() => {
              setCopied(true);
              setTimeout(() => setCopied(false), 1200);
            });
          }}
        >
          {copied ? <CheckIcon className="size-3" /> : <CopyIcon className="size-3" />}
        </Button>
        {onRewindFiles ? (
          <Tip label={t("history.rewindFiles")}>
            <Button size="icon-xs" variant="ghost-muted" className="size-5" aria-label={t("history.rewindFiles")} onClick={onRewindFiles}>
              <HistoryIcon className="size-3" />
            </Button>
          </Tip>
        ) : null}
        {onEdit ? (
          <Tip label={editText}>
            <Button size="icon-xs" variant="ghost-muted" className="size-5" aria-label={editText} onClick={onEdit}>
              <PencilIcon className="size-3" />
            </Button>
          </Tip>
        ) : null}
      </div>
    </div>
  );
});

export const AgentMessage = memo(function AgentMessage({ item, muted }: { item: ItemOf<"agent_message">; muted?: boolean }) {
  // A streaming reply is parsed again on each delta; deferring lets React skip stale text when busy.
  const text = useDeferredValue(item.text);
  const streaming = item.streaming || text !== item.text;
  return (
    <div className="relative min-w-0">
      <Speaker />
      <div data-find-text data-quote-source className={cn("min-w-0 px-0.5 text-sm leading-relaxed", muted ? "text-muted-foreground" : "text-foreground")}>
        {text ? <Markdown text={streaming ? completeMarkdown(text) : text} agentMessage streaming={streaming} className={item.streaming ? "streaming" : undefined} /> : null}
        {item.streaming && !item.text ? <span className="inline-block h-3.5 w-1.5 animate-pulse rounded-[1px] bg-foreground/55" /> : null}
      </div>
    </div>
  );
});

/** While thinking streams, the newest heading (or sentence) shows progress; afterwards the start. */
function reasoningPreview(text: string, streaming: boolean) {
  const flat = (value: string) => value.replace(/\*\*/g, "").replace(/\s+/g, " ").trim();
  if (!streaming) return flat(text);
  const heading = [...text.matchAll(/^[ \t]*\*\*(.+?)\*\*[ \t]*$/gm)].at(-1)?.[1];
  if (heading) return flat(heading);
  const paragraph = text.split(/\n\s*\n/).map(flat).filter(Boolean).at(-1) ?? "";
  let start = 0;
  let previous = 0;
  for (let index = 0; index < paragraph.length - 1; index += 1) {
    const char = paragraph[index]!;
    if ("。！？".includes(char) || (".!?".includes(char) && paragraph[index + 1] === " ")) {
      previous = start;
      start = index + 1;
    }
  }
  const last = paragraph.slice(start).trim();
  return start > 0 && last.length < 12 ? paragraph.slice(previous).trim() : last;
}

export const Reasoning = memo(function Reasoning({ item }: { item: ItemOf<"reasoning"> }) {
  const t = useT();
  // Until the reader chooses, thinking shows while it streams and folds to its preview line after.
  const [chosen, setChosen] = useState<boolean | null>(null);
  const open = chosen ?? item.streaming;
  const detailsRef = useRef<HTMLDivElement>(null);
  const following = useRef(true);
  const preview = reasoningPreview(item.text, item.streaming);
  useLayoutEffect(() => {
    const details = detailsRef.current;
    if (!details) return;
    if (item.streaming && following.current) details.scrollTop = details.scrollHeight;
    details.toggleAttribute("data-scrolled", item.streaming && details.scrollTop > 0);
  }, [item.text, item.streaming, open]);
  return (
    <WorkLogRow
      icon={<BrainIcon className="size-4" />}
      expanded={open && !!preview}
      onToggle={
        preview
          ? () => {
              following.current = true;
              setChosen(!open);
            }
          : undefined
      }
      label={
        <span className="flex min-w-0 items-baseline gap-1.5">
          <span className={cn("shrink-0 text-foreground/80", item.streaming && "live-tool-shine")}>
            {item.streaming ? t("item.thinking") : t("item.thought")}
          </span>
          {!open && preview ? <span className="min-w-0 truncate text-muted-foreground">{preview}</span> : null}
        </span>
      }
      trailing={<Timestamp ts={item.ts} />}
    >
      {open && preview ? (
        <WorkLogDetails
          ref={detailsRef}
          onScroll={(event) => {
            const details = event.currentTarget;
            following.current = details.scrollHeight - details.scrollTop - details.clientHeight < 24;
            details.toggleAttribute("data-scrolled", item.streaming && details.scrollTop > 0);
          }}
          className={cn(
            "overflow-auto text-sm leading-relaxed text-muted-foreground data-scrolled:[mask-image:linear-gradient(to_bottom,transparent,black_1.5rem)]",
            item.streaming ? "h-[5lh]" : "max-h-96",
          )}
        >
          <Markdown text={item.text} />
        </WorkLogDetails>
      ) : null}
    </WorkLogRow>
  );
});

const SHELL_WRAPPER =
  /^"?(?:[^"]*[\\/])?(?:pwsh|powershell|bash|sh|zsh|cmd)(?:\.exe)?"?\s+(?:-(?:NoProfile|NoLogo|NonInteractive)\s+)*(?:-Command|-c|-lc|\/c)\s+([\s\S]+)$/i;

/** Agents often run commands through a shell wrapper; show the command the user cares about. */
export function unwrapShell(command: string) {
  const match = SHELL_WRAPPER.exec(command.trim());
  if (!match) return command;
  const inner = match[1]!.trim();
  const quote = inner[0];
  return (quote === '"' || quote === "'") && inner.endsWith(quote) && inner.length > 1 ? inner.slice(1, -1) : inner;
}

/** How much of a step's title is sure to be in view in its one line. */
const TITLE_IN_VIEW = 60;

function toolTitle(item: ItemOf<"tool_call">) {
  if (item.kind === "execute") {
    const lines = unwrapShell(item.title).split("\n").filter((line) => line.trim());
    return lines.length > 1 ? `${lines[0]} …` : (lines[0] ?? item.title);
  }
  const paths = summed(item.content).flatMap((block) =>
    block.type === "diff" ? [block.path] : block.type === "omitted" ? block.files.map((file) => file.path) : [],
  );
  if (item.kind === "edit" && paths.length > 0 && !/[./\\]/.test(item.title)) {
    const names = paths.map((path) => path.split(/[\\/]/).at(-1) ?? path);
    return `${item.title} · ${names.slice(0, 3).join(", ")}${names.length > 3 ? ` +${names.length - 3}` : ""}`;
  }
  return item.title;
}

function toolSummary(item: ItemOf<"tool_call">) {
  const stats = diffStats(item.content);
  if (stats.additions + stats.deletions === 0) return null;
  return (
    <span className="shrink-0 font-mono text-xs tabular-nums">
      <span className="text-diff-addition-foreground">+{stats.additions}</span>{" "}
      <span className="text-diff-deletion-foreground">−{stats.deletions}</span>
    </span>
  );
}

/** A picture, a link, or a line on something Verre has no view for. */
function Media({ block }: { block: ToolContent }) {
  const t = useT();
  if (block.type === "image") {
    const src = `data:${block.mimeType};base64,${block.data}`;
    return (
      <button
        type="button"
        aria-label={t("image.expand")}
        onClick={() => actions.openLightbox({ src, alt: t("item.image") })}
        className="self-start cursor-zoom-in rounded-lg outline-none focus-visible:ring-2 focus-visible:ring-ring"
      >
        <img alt="" src={src} className="max-h-64 max-w-full rounded-lg border" />
      </button>
    );
  }
  if (block.type === "link") {
    return (
      <div className="min-w-0 text-sm">
        <Markdown text={linkMarkdown(block)} />
      </div>
    );
  }
  if (block.type !== "unsupported") return null;
  const what = [block.kind, block.mimeType, block.bytes === null ? null : formatBytes(block.bytes)].filter(Boolean).join(" · ");
  return <p className="text-xs text-muted-foreground">{t("item.unsupported", { what })}</p>;
}

/** What an agent put in its reply besides text. */
export const AgentContent = memo(function AgentContent({ item }: { item: ItemOf<"agent_content"> }) {
  return (
    <div className="flex min-w-0 flex-col gap-2 px-0.5">
      {item.content.map((block, index) => (block.type === "text" ? <TextBlock key={index} text={block.text} /> : <Media key={index} block={block} />))}
    </div>
  );
});

export const ToolCallRow = memo(function ToolCallRow({ item, threadId }: { item: ItemOf<"tool_call">; threadId: string }) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const [showRaw, setShowRaw] = useState(false);
  const Icon = toolIcons[item.kind] ?? WrenchIcon;
  const unobservedBefore = useUnobservedBefore();
  const running = item.status === "in_progress" && item.ordinal > unobservedBefore;
  const failed = item.status === "failed";
  const exitCode = failed ? exitCodeOf(item) : null;
  const steps = useMemo(() => subagentItems(item), [item]);
  const activity = steps && !open && running ? subagentActivity(item, steps) : "";
  const omitted = !!omittedBody(item);
  const expandable = item.content.length > 0 || item.input !== null || item.output !== null;
  const title = toolTitle(item);
  useFindReveal(
    (id) => id === item.id,
    (query) => {
      if (!includesMatch(title.slice(0, TITLE_IN_VIEW), query)) setOpen(true);
    },
  );
  // The one file a step is about has the menu its links have.
  const file = item.locations.length && new Set(item.locations.map((place) => place.path)).size === 1 ? item.locations[0]!.path : null;
  const label = (
    <span title={revealHidden(item.title)} className={cn(failed ? "text-destructive-foreground" : "text-secondary-label", running && "live-tool-shine")}>
      {steps ? <span className="me-1.5 font-medium text-foreground/80">{t("item.subagent")}</span> : null}
      <span data-find-text>{revealHidden(title)}</span>
      {activity ? <span className="ms-1.5 text-muted-foreground">{activity}</span> : null}
    </span>
  );
  return (
    <div>
      <WorkLogRow
        icon={running ? <Spinner className="size-3.5" /> : <Icon className={cn("size-4", failed && "text-error")} />}
        expanded={open}
        onToggle={expandable ? () => setOpen(!open) : undefined}
        label={file ? <ThreadFileMenu file={{ path: file }}>{label}</ThreadFileMenu> : label}
        trailing={
          <>
            {toolSummary(item)}
            {item.status === "pending" ? <span className="shrink-0 text-xs text-warning-foreground">{t("item.pending")}</span> : null}
            {item.status === "cancelled" ? <span className="shrink-0 text-xs text-muted-foreground">{t("item.stop.cancelled")}</span> : null}
            {exitCode !== null ? <span className="shrink-0 text-xs tabular-nums text-error-foreground">{t("item.exitCode", { code: exitCode })}</span> : null}
            {failed ? <XIcon className="size-3 shrink-0 text-error" aria-label={t("item.failed")} /> : null}
            <Timestamp ts={item.ts} />
          </>
        }
      >
        {open ? (
          <WorkLogDetails>
            {omitted ? <ToolBodyLoader threadId={threadId} itemIds={[item.id]} state={running ? item : item.status} quiet={running && (!!steps?.length || bodyOf(item).length > 0)} /> : null}
            {steps?.length ? <SubagentSteps steps={steps} threadId={threadId} /> : null}
            {(steps?.length && !failed ? [] : bodyOf(item)).map((block, index) => {
              switch (block.type) {
                case "terminal":
                  return <TerminalBlock key={index} command={block.command && unwrapShell(block.command)} output={block.output} exitCode={block.exitCode} running={running} />;
                case "diff":
                  return <DiffBlock key={index} block={block} />;
                case "text":
                  return <TextBlock key={index} text={block.text} />;
                default:
                  return <Media key={index} block={block} />;
              }
            })}
            {item.input !== null || item.output !== null ? (
              showRaw ? (
                <>
                  {item.input !== null ? <JsonBlock label={`${t("item.input")}${item.name ? ` · ${item.name}` : ""}`} value={item.input} /> : null}
                  {item.output !== null ? <JsonBlock label={t("item.output")} value={item.output} /> : null}
                </>
              ) : (
                <button type="button" onClick={() => setShowRaw(true)} className="self-start text-xs text-muted-foreground hover:text-foreground hover:underline">
                  {t("item.raw")} ({item.name ?? item.kind})
                </button>
              )
            ) : null}
          </WorkLogDetails>
        ) : null}
      </WorkLogRow>
      {item.childThreadIds.map((childId) => (
        <ChildSessionCapsule key={childId} threadId={childId} call={item} callRunning={running} />
      ))}
    </div>
  );
});

function SubagentSteps({ steps: latest, threadId }: { steps: Item[]; threadId: string }) {
  const steps = useDeferredValue(latest);
  const ref = useRef<HTMLDivElement>(null);
  const following = useRef(true);
  useLayoutEffect(() => {
    if (following.current && ref.current) ref.current.scrollTop = ref.current.scrollHeight;
  }, [steps]);
  return (
    <div
      ref={ref}
      onScroll={(event) => {
        const { scrollHeight, scrollTop, clientHeight } = event.currentTarget;
        following.current = scrollHeight - scrollTop - clientHeight < 24;
      }}
      className="max-h-96 overflow-auto border-s ps-2"
    >
      {steps.map((step) => {
        switch (step.type) {
          case "agent_message":
            return (
              <div key={step.id} className="px-0.5 py-1 text-sm">
                <Markdown text={step.text} />
              </div>
            );
          case "agent_content":
            return <AgentContent key={step.id} item={step} />;
          case "reasoning":
            return <Reasoning key={step.id} item={step} />;
          case "tool_call":
            return <ToolCallRow key={step.id} item={step} threadId={threadId} />;
          case "notice":
            return <NoticeRow key={step.id} item={step} />;
          default:
            return null;
        }
      })}
    </div>
  );
}

function ChildSessionCapsule({ threadId, call, callRunning }: { threadId: string; call: ItemOf<"tool_call">; callRunning: boolean }) {
  const t = useT();
  const summary = useStore((s) => s.threads[threadId] ?? s.open[threadId]?.summary);
  const agentId = summary?.agentId ?? threadId.split(":")[0]!;
  const agent = useStore((s) => s.agents.find((a) => a.id === agentId));
  const active = useStore((s) => s.rightDrawer?.kind === "child" && s.rightDrawer.threadId === threadId);
  return (
    <button
      type="button"
      data-child-capsule={threadId}
      aria-pressed={active}
      onClick={() => actions.openChildDrawer(threadId)}
      className={cn(
        "group/capsule my-1 ms-7 flex w-[calc(100%-1.75rem)] min-w-0 cursor-pointer items-center gap-2 rounded-lg border bg-card/60 px-2.5 py-1.5 text-left text-sm transition-colors hover:bg-accent/60 dark:bg-white/[0.015]",
        active && "border-ring/50 bg-accent/70 ring-1 ring-ring/25",
      )}
    >
      <AgentIcon agentId={agentId} className="size-4 shrink-0" />
      <span className="shrink-0 font-medium">{t("item.delegatedTo", { agent: agent?.name ?? agentId })}</span>
      <span className="min-w-0 flex-1 truncate text-muted-foreground">{summary ? threadLabel(summary) : null}</span>
      <ChildOutcome child={summary} call={call} callRunning={callRunning} />
      <span className="shrink-0 text-xs text-muted-foreground group-hover/capsule:text-foreground">{t("item.inspect")}</span>
    </button>
  );
}

export const PlanCard = memo(function PlanCard({ item }: { item: ItemOf<"plan"> }) {
  const t = useT();
  const done = item.entries.filter((entry) => entry.status === "completed").length;
  return (
    <div className="rounded-xl border bg-card/60 px-3 py-2.5 dark:bg-white/[0.015]">
      <div className="mb-1.5 flex items-center gap-2 text-sm">
        <ListTodoIcon className="size-4 text-icon-muted" />
        <span className="font-medium">{t("item.plan")}</span>
        <span className="text-xs text-muted-foreground">{t("item.planProgress", { done, total: item.entries.length })}</span>
      </div>
      <ol className="flex flex-col gap-1">
        {item.entries.map((entry, index) => (
          <li key={index} className="flex items-start gap-2 text-sm leading-relaxed">
            {entry.status === "completed" ? (
              <CircleCheckIcon className="mt-1 size-3.5 shrink-0 text-success" />
            ) : entry.status === "in_progress" ? (
              <CircleDotIcon className="mt-1 size-3.5 shrink-0 text-info" />
            ) : (
              <CircleDashedIcon className="mt-1 size-3.5 shrink-0 text-muted-foreground" />
            )}
            <span className={cn(entry.status === "completed" ? "text-muted-foreground line-through decoration-muted-foreground/40" : entry.status === "in_progress" ? "font-medium" : "text-foreground/80")}>
              {entry.content}
            </span>
          </li>
        ))}
      </ol>
    </div>
  );
});

function resolutionLabel(item: ItemOf<"request">, t: Translate) {
  const resolution = item.resolution;
  if (item.autoAllowed && (!resolution || resolution.type === "selected")) return t("request.autoAllowed");
  if (!resolution) return null;
  if (resolution.type === "cancelled") return t("request.cancelled");
  if (resolution.type === "timed_out") return t("request.timedOut");
  if (resolution.type === "answered") {
    const answers = Object.values(resolution.answers).flat().join(", ");
    return answers ? `${t("request.answered")}: ${answers}` : t("request.answered");
  }
  const option = item.body.type === "permission" ? item.body.options.find((o) => o.id === resolution.optionId) : null;
  return t("request.chosen", { label: option?.label ?? resolution.optionId });
}

function useCountdown(expiresAt: number | null | undefined) {
  const [remainingMs, setRemainingMs] = useState<number | null>(() => (expiresAt != null ? Math.max(0, expiresAt - hostNow()) : null));
  useEffect(() => {
    if (expiresAt == null) {
      setRemainingMs(null);
      return;
    }
    const tick = () => {
      const next = Math.max(0, expiresAt - hostNow());
      setRemainingMs(next);
      return next;
    };
    if (tick() <= 0) return;
    const timer = window.setInterval(() => {
      if (tick() <= 0) window.clearInterval(timer);
    }, 1000);
    return () => window.clearInterval(timer);
  }, [expiresAt]);
  return remainingMs;
}

export const RequestItem = memo(function RequestItem({ item, threadId }: { item: ItemOf<"request">; threadId: string }) {
  const t = useT();
  const questionTitle = useQuestionTitle(item, threadId);
  const remainingMs = useCountdown(item.resolution ? null : item.expiresAt);
  const summary = useStore((s) => s.threads[threadId] ?? s.open[threadId]?.summary);
  const canAutoAllow = useCanAutoAllow(summary);
  const answering = useStore((s) => s.answering[item.requestId]);
  const { resolution } = item;
  if (resolution || item.autoAllowed) {
    const rejected =
      resolution?.type === "cancelled" ||
      resolution?.type === "timed_out" ||
      (resolution?.type === "selected" &&
        item.body.type === "permission" &&
        item.body.options.find((o) => o.id === resolution.optionId)?.kind.startsWith("reject"));
    return (
      <WorkLogRow
        icon={<ShieldQuestionIcon className="size-4" />}
        label={
          <span className="flex min-w-0 items-baseline gap-1.5">
            <span className="min-w-0 truncate">{item.body.type === "questions" ? questionTitle : revealHidden(item.title)}</span>
            <span className={cn("shrink-0", rejected ? "text-destructive-foreground" : "text-foreground")}>{resolutionLabel(item, t)}</span>
          </span>
        }
        trailing={<Timestamp ts={item.ts} />}
      />
    );
  }
  const body = item.body;
  if (body.type === "questions") {
    return <QuestionCard item={item} questions={body.questions} threadId={threadId} />;
  }
  const primary = body.options.findIndex((option) => option.kind === "allow_once");
  const select = (optionId: string) => {
    if (!answering) void actions.respond(threadId, item.requestId, { type: "selected", optionId });
  };
  const chosen = answering?.type === "selected" ? answering.optionId : null;
  const title = revealHidden(item.title);
  const detail = item.detail && revealHidden(item.detail);
  const heading = requestHeading(title, detail);
  const content = item.content ?? [];
  const hidden =
    title !== item.title ||
    detail !== item.detail ||
    content.some((block) => Object.values(block).some((text) => typeof text === "string" && revealHidden(text) !== text));
  return (
    <div className="flex max-h-[min(55vh,32rem)] flex-col overflow-hidden rounded-2xl border border-warning/40 bg-warning-surface/60 shadow-composer">
      <div className="flex min-h-0 items-start gap-2.5 overflow-y-auto px-3.5 pt-3">
        <ShieldQuestionIcon className="mt-0.5 size-4 shrink-0 text-warning-foreground" />
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-baseline justify-between gap-x-2 gap-y-0.5 text-xs font-medium text-warning-foreground">
            <span>{t("request.waiting")}</span>
            {remainingMs != null ? (
              <span className="font-normal tabular-nums text-warning-foreground/80">
                {t("request.autoDenyIn", { time: formatCountdown(remainingMs) })}
              </span>
            ) : summary?.autoDeny ? (
              <span className="font-normal text-warning-foreground/80">{t("request.noAutoDeny")}</span>
            ) : null}
          </div>
          {heading ? <div className="mt-0.5 text-sm font-medium whitespace-pre-wrap wrap-anywhere text-foreground">{heading}</div> : null}
          {detail ? (
            <pre className="mt-2 max-h-40 overflow-auto whitespace-pre-wrap wrap-anywhere rounded-lg border bg-background/70 px-2.5 py-1.5 font-mono text-xs text-foreground/90">
              {detail}
            </pre>
          ) : null}
          {content.map((block, index) =>
            block.type === "diff" ? (
              <div key={index} className="mt-2"><DiffBlock block={block} /></div>
            ) : block.type === "text" && block.text.trim() && block.text !== item.detail ? (
              <div key={index} className="mt-2"><TextBlock text={block.text} /></div>
            ) : null,
          )}
          {detail || content.length > 0 ? null : <div className="mt-1 text-xs text-muted-foreground">{t("request.noDetails")}</div>}
          {hidden ? <div className="mt-1.5 text-xs font-medium text-warning-foreground">{t("request.hiddenCharacters")}</div> : null}
        </div>
      </div>
      <div
        className="group/options flex shrink-0 flex-wrap gap-2 px-3.5 pt-3 pb-3 ps-10"
        onKeyDown={(event) => {
          if (event.defaultPrevented || event.repeat || event.nativeEvent.isComposing || event.keyCode === 229) return;
          if (event.metaKey || event.ctrlKey || event.altKey) return;
          const digit = digitOf(event);
          const option = digit ? body.options[digit - 1] : undefined;
          if (!option) return;
          event.preventDefault();
          event.stopPropagation();
          select(option.id);
        }}
      >
        {body.options.map((option, index) => (
          <Button
            key={option.id}
            size="sm"
            variant={index === primary ? "default" : "outline"}
            className="h-auto min-h-7 max-w-full whitespace-normal wrap-anywhere text-start"
            disabled={!!answering}
            aria-keyshortcuts={index < 9 ? String(index + 1) : undefined}
            onClick={() => select(option.id)}
          >
            {option.id === chosen ? <Spinner className="size-3.5" /> : null}
            {option.label}
            {index < 9 ? (
              <Kbd className="-me-1 hidden h-4 min-w-4 bg-current/12 px-1 text-[10px] text-current group-has-focus-visible/options:sm:inline-flex">{index + 1}</Kbd>
            ) : null}
          </Button>
        ))}
        {canAutoAllow && item.canAutoAllow && !answering ? (
          <Button size="sm" variant="ghost-muted" className="ms-auto h-auto min-h-7 max-w-full whitespace-normal text-start" onClick={() => actions.askAutoAllow(threadId)}>
            <ShieldOffIcon />
            {t("request.autoAllow")}
          </Button>
        ) : null}
      </div>
    </div>
  );
});

/** A notice Verre wrote itself is worded in the user's language; an agent's stays as it is. */
export function noticeText(item: ItemOf<"notice">, t: Translate) {
  const detail = item.detail as { verreNotice?: string; params?: Record<string, string> } | null;
  const key = `notice.${detail?.verreNotice}`;
  return key in en ? t(key as MessageKey, detail?.params) : item.text;
}

export const NoticeRow = memo(function NoticeRow({ item }: { item: ItemOf<"notice"> }) {
  const t = useT();
  const Icon = item.level === "error" ? CircleAlertIcon : item.level === "warning" ? TriangleAlertIcon : InfoIcon;
  return (
    <WorkLogRow
      wraps
      icon={<Icon className={cn("size-4", item.level === "error" ? "text-error" : item.level === "warning" ? "text-warning" : "text-info")} />}
      label={
        <span className={cn(item.level === "error" ? "text-error-foreground" : item.level === "warning" ? "text-warning-foreground" : "text-secondary-label")}>
          {noticeText(item, t)}
        </span>
      }
      trailing={<Timestamp ts={item.ts} />}
    />
  );
});

function CopyAnswerButton({ answerText }: { answerText: string }) {
  const t = useT();
  const [copied, setCopied] = useState(false);
  return (
    <Tip label={copied ? t("common.copied") : t("item.copyAnswer")}>
      <Button
        size="icon-xs"
        variant="ghost-muted"
        aria-label={t("item.copyAnswer")}
        onClick={() => {
          void copyText(answerText).then(() => {
            setCopied(true);
            setTimeout(() => setCopied(false), 1200);
          });
        }}
      >
        {copied ? <CheckIcon className="size-3.5 text-success" /> : <CopyIcon className="size-3.5" />}
      </Button>
    </Tip>
  );
}

/** Copy for an answer whose native history recorded no turn end. */
export const AnswerFooter = memo(function AnswerFooter({ answerText }: { answerText: string }) {
  return (
    <div className="group/turn-footer flex items-center gap-2 px-0.5 pt-0.5 text-[11px] text-muted-foreground/75">
      <div className="flex items-center gap-0.5 opacity-60 transition-opacity hover:opacity-100 focus-within:opacity-100 group-hover/turn-footer:opacity-100 pointer-coarse:opacity-100">
        <CopyAnswerButton answerText={answerText} />
      </div>
    </div>
  );
});

export const TurnEnd = memo(function TurnEnd({
  item,
  turn,
  options,
  answerText,
  isLast,
  onFork,
  forkLabel,
  forking,
}: {
  item: ItemOf<"turn_end">;
  turn?: TurnMeta;
  options?: ConfigOption[];
  answerText?: string;
  isLast?: boolean;
  onFork?: () => void;
  forkLabel?: string;
  forking?: "this" | "other";
}) {
  const t = useT();
  const lang = useLang();
  const forkText = forkLabel ?? t("item.forkFromHere");
  const { stopReason } = item;
  const stopLabel = stopReason === "cancelled" || stopReason === "error" ? t(`item.stop.${stopReason}`) : null;
  // A turn without the answer one would expect says so in a sentence, with what can be done.
  const stopNote =
    stopReason === "max_tokens" || stopReason === "refusal"
      ? t(`item.stopNote.${stopReason}`)
      : stopReason === "end_turn" && turn?.silent
        ? t("item.stopNote.empty")
        : null;
  const duration = item.durationMs != null ? t("item.turnEnd", { duration: formatDuration(item.durationMs, t) }) : null;
  const tokens =
    item.usage && (item.usage.input != null || item.usage.output != null)
      ? t("item.turnTokens", { input: formatTokens(item.usage.input), output: formatTokens(item.usage.output) })
      : null;
  const { model, effort, thinkingMs } = item.run ?? {};
  const setup = [
    model && recordedLabel(options?.find((option) => option.category === "model"), model, t),
    effort && recordedLabel(options?.find((option) => option.category === "thought_level"), effort, t),
  ].filter(Boolean).join(" · ");
  const started = turn?.startedAt != null ? t("item.turnStarted", { time: startTime(turn.startedAt, htmlLangTag(lang)) }) : null;
  const details = [
    [started, duration && t("item.turnTook", { duration })].filter(Boolean).join(" · "),
    thinkingMs ? t("item.turnThinking", { duration: formatDuration(Math.max(1000, thinkingMs), t) }) : "",
    tokens ?? "",
  ].filter(Boolean);
  const hasCopy = !!answerText?.trim();
  if (!stopLabel && !stopNote && !setup && !duration && !tokens && !hasCopy && !onFork) return null;

  const meta = [turn?.changed ? setup : "", duration ?? tokens ?? ""].filter(Boolean).join(" · ") || setup;
  const footer = (
    <div className="group/turn-footer flex items-center gap-2 px-0.5 pt-0.5 text-[11px] tabular-nums text-muted-foreground/75">
      {stopLabel ? (
        <span className={cn("font-medium", stopReason === "error" ? "text-error-foreground" : "text-warning-foreground")}>
          {stopLabel}
        </span>
      ) : null}
      {hasCopy || onFork ? (
        <div
          className={cn(
            "flex items-center gap-0.5 transition-opacity hover:opacity-100 focus-within:opacity-100 group-hover/turn-footer:opacity-100 pointer-coarse:opacity-100",
            isLast ? "opacity-75" : "opacity-60",
          )}
        >
          {hasCopy ? <CopyAnswerButton answerText={answerText!} /> : null}
          {onFork ? (
            <Tip label={forkText}>
              <Button size="icon-xs" variant="ghost-muted" aria-label={forkText} disabled={!!forking} onClick={onFork}>
                {forking === "this" ? <Spinner className="size-3.5" /> : <GitForkIcon className="size-3.5" />}
              </Button>
            </Tip>
          ) : null}
        </div>
      ) : null}
      {meta ? (
        <Popover>
          <PopoverTrigger
            openOnHover
            delay={200}
            aria-label={`${t("item.turnDetails")}: ${meta}`}
            className="cursor-pointer select-none rounded-sm outline-none transition-colors hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring data-popup-open:text-foreground pointer-coarse:-my-2 pointer-coarse:py-2"
          >
            {meta}
          </PopoverTrigger>
          <PopoverPopup side="top" className="gap-0.5 px-3 py-2 text-xs tabular-nums text-muted-foreground">
            {setup ? <span className="font-medium text-foreground">{setup}</span> : null}
            {details.map((line) => <span key={line}>{line}</span>)}
          </PopoverPopup>
        </Popover>
      ) : null}
    </div>
  );
  if (!stopNote) return footer;
  return (
    <div className="flex flex-col gap-1">
      <p className={cn("px-0.5 text-sm leading-relaxed", stopReason === "end_turn" ? "text-muted-foreground" : "text-warning-foreground")}>{stopNote}</p>
      {footer}
    </div>
  );
});
