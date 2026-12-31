import { ChevronsUpDownIcon } from "lucide-react";
import { useMemo, useState } from "react";
import type { JsonValue, ToolContent } from "~/api/types";
import { useT } from "~/i18n";
import { cn } from "~/lib/utils";
import { relativeToCwd } from "~/lib/format";
import { revealHidden } from "~/lib/hiddenText";
import { type TerminalColor, terminalSpans } from "~/lib/terminalText";
import { ThreadFileMenu } from "../FileMenu";
import { OpenFileButton } from "../OpenFileButton";
import { LazyRows } from "../ui/LazyRows";
import { type DiffLine, diffLines, diffRows, diffStats } from "./diffLines";
import { useHighlighter } from "./highlight";
import { useThreadCwd } from "./threadContext";

const panel = "min-w-0 overflow-hidden rounded-lg border bg-muted/60 dark:bg-white/[0.02]";
const mono = "font-mono text-xs leading-relaxed";

const TERMINAL_COLOR: Record<TerminalColor, string> = {
  red: "text-error-foreground",
  green: "text-success-foreground",
  yellow: "text-warning-foreground",
  blue: "text-info-foreground",
  magenta: "text-primary",
  gray: "text-muted-foreground",
};

/** Printed text with its colours in those of the theme. */
function TerminalText({ text }: { text: string }) {
  const spans = useMemo(() => terminalSpans(text), [text]);
  return spans.map((span, index) =>
    span.color || span.bold ? (
      <span key={index} className={cn(span.color && TERMINAL_COLOR[span.color], span.bold && "font-bold")}>
        {span.text}
      </span>
    ) : (
      span.text
    ),
  );
}

export function TerminalBlock({ command, output, exitCode, running }: { command: string | null; output: string; exitCode: number | null; running?: boolean }) {
  const t = useT();
  return (
    <div className={panel}>
      {command ? (
        <div className={cn(mono, "flex items-start gap-2 border-b px-3 py-1.5 text-foreground")}>
          <span className="select-none text-muted-foreground">$</span>
          <span data-find-text className="min-w-0 flex-1 whitespace-pre-wrap break-all">{revealHidden(command)}</span>
          {exitCode !== null ? (
            <span className={cn("shrink-0 text-2xs", exitCode === 0 ? "text-muted-foreground" : "text-error-foreground")}>
              {t("item.exitCode", { code: exitCode })}
            </span>
          ) : null}
        </div>
      ) : null}
      {output || running ? (
        <pre className={cn(mono, "max-h-72 overflow-auto whitespace-pre-wrap break-words px-3 py-2 text-secondary-label")}>
          <TerminalText text={output} />
          {running ? <span className="inline-block h-3 w-1.5 translate-y-0.5 animate-pulse bg-muted-foreground/60" /> : null}
        </pre>
      ) : null}
    </div>
  );
}

function languageOf(path: string) {
  return path.split(".").at(-1);
}

const LINE_CLASS: Record<DiffLine["kind"], string> = {
  add: "bg-diff-addition",
  del: "bg-diff-deletion",
  hunk: "my-0.5 bg-info/6 text-info-foreground",
  ctx: "",
  end: "text-muted-foreground",
};

/** The longest line, which keeps the box as wide as all of them while only some are drawn. */
function widest(lines: DiffLine[]) {
  return lines.reduce((longest, line) => (line.text.length > longest.length ? line.text : longest), "");
}

function DiffLines({ lines, lang }: { lines: DiffLine[]; lang: string | undefined }) {
  const t = useT();
  const highlight = useHighlighter();
  const [folds, setFolds] = useState<{ of: DiffLine[]; opened: ReadonlySet<number> }>({ of: lines, opened: new Set() });
  const opened = folds.of === lines ? folds.opened : null;
  const rows = useMemo(() => diffRows(lines, opened ?? new Set()), [lines, opened]);
  const longest = useMemo(() => widest(lines), [lines]);
  const digits = useMemo(() => lines.reduce((most, line) => Math.max(most, line.number ?? 0), 0), [lines]);
  const gutter = digits > 0 ? `${String(digits).length + 1}ch` : null;
  return (
    <div className="max-h-96 overflow-auto py-1 font-mono text-[length:var(--chat-code-size,0.78rem)] leading-relaxed">
      <div aria-hidden className="code-wrap-block h-0 min-w-max overflow-hidden whitespace-pre ps-12 pe-4">
        {longest}
      </div>
      <LazyRows count={rows.length} rowHeight="1lh">
        {(index) => {
          const { at, hidden } = rows[index]!;
          if (hidden > 0)
            return (
              <button
                key={at}
                type="button"
                onClick={() => setFolds({ of: lines, opened: new Set(opened).add(at) })}
                className="sticky left-0 flex w-full items-center gap-1.5 bg-muted/60 px-1.5 py-0.5 text-start text-xs text-muted-foreground outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
              >
                <ChevronsUpDownIcon className="size-3 shrink-0" />
                {t("diff.showHidden", { n: hidden })}
              </button>
            );
          const line = lines[at]!;
          const text = line.kind === "end" ? t("diff.noEnding") : revealHidden(line.text);
          const html = line.kind === "hunk" || line.kind === "end" || !highlight ? null : highlight(text, lang);
          return (
            <div key={at} className={cn("code-wrap-block flex min-w-max", LINE_CLASS[line.kind])}>
              {gutter ? (
                <span style={{ minWidth: gutter }} className="shrink-0 select-none ps-1 text-right tabular-nums text-muted-foreground/60 box-content">
                  {line.number}
                </span>
              ) : null}
              <span
                className={cn(
                  "w-6 shrink-0 select-none text-center",
                  line.kind === "add" ? "text-diff-addition-foreground" : line.kind === "del" ? "text-diff-deletion-foreground" : "text-muted-foreground/50",
                )}
              >
                {line.kind === "add" ? "+" : line.kind === "del" ? "−" : ""}
              </span>
              {html ? (
                <span className="code-wrap-line min-w-0 whitespace-pre pe-4" dangerouslySetInnerHTML={{ __html: html || " " }} />
              ) : (
                <span className="code-wrap-line min-w-0 whitespace-pre pe-4">{text || " "}</span>
              )}
            </div>
          );
        }}
      </LazyRows>
    </div>
  );
}

export function DiffBlock({ block, bare }: { block: Extract<ToolContent, { type: "diff" }>; bare?: boolean }) {
  const t = useT();
  const cwd = useThreadCwd();
  const lines = useMemo(() => diffLines(block), [block]);
  const { additions, deletions } = diffStats([block]);
  return (
    <div className={bare ? "min-w-0 overflow-hidden" : panel}>
      {bare ? null : (
      <ThreadFileMenu file={{ path: block.path }}>
      <div className="group/diff-header flex items-center gap-2 border-b px-3 py-1.5 text-xs">
        <span data-find-text className="min-w-0 flex-1 truncate font-mono text-foreground" title={block.path}>
          {revealHidden(relativeToCwd(block.path, cwd))}
        </span>
        <OpenFileButton cwd={cwd} path={block.path} className="opacity-0 group-hover/diff-header:opacity-100 focus-visible:opacity-100 pointer-coarse:opacity-100" />
        {block.oldText === null && !block.unified ? <span className="text-muted-foreground">{t("item.newFile")}</span> : null}
        <span className="shrink-0 font-mono tabular-nums">
          <span className="text-diff-addition-foreground">+{additions}</span>{" "}
          <span className="text-diff-deletion-foreground">−{deletions}</span>
        </span>
      </div>
      </ThreadFileMenu>
      )}
      {lines.length > 0 ? (
        <DiffLines lines={lines} lang={languageOf(block.path)} />
      ) : (
        <p className="px-3 py-2 text-xs text-muted-foreground">{t("changes.noText")}</p>
      )}
    </div>
  );
}

export function JsonBlock({ label, value }: { label: string; value: JsonValue }) {
  const text = typeof value === "string" ? value : JSON.stringify(value, null, 2);
  const highlight = useHighlighter();
  const html = useMemo(() => (typeof value === "string" || !highlight ? null : highlight(text, "json")), [highlight, text, value]);
  return (
    <div className={panel}>
      <div className="border-b px-3 py-1 text-2xs font-medium uppercase tracking-wide text-muted-foreground">{label}</div>
      {html ? (
        <pre className={cn(mono, "max-h-64 overflow-auto px-3 py-2")} dangerouslySetInnerHTML={{ __html: html }} />
      ) : (
        <pre className={cn(mono, "max-h-64 overflow-auto whitespace-pre-wrap break-words px-3 py-2 text-secondary-label")}>{text}</pre>
      )}
    </div>
  );
}

export function TextBlock({ text }: { text: string }) {
  return <pre className={cn(mono, "max-h-64 overflow-auto whitespace-pre-wrap break-words text-secondary-label")}><TerminalText text={text} /></pre>;
}
