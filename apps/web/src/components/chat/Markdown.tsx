import {
  CheckIcon, CopyIcon, ExternalLinkIcon, ImageIcon, InfoIcon, LightbulbIcon, type LucideIcon, MessageSquareWarningIcon,
  OctagonAlertIcon, TriangleAlertIcon, WrapTextIcon,
} from "lucide-react";
import { type Token, type Tokens } from "marked";
import { type CSSProperties, createContext, Fragment, memo, type ReactNode, use, useEffect, useMemo, useRef, useState } from "react";
import { client } from "~/api/client";
import { type MessageKey, useT } from "~/i18n";
import { type TableCopyFormat, copyTable } from "~/lib/markdownClipboard";
import { HOME_PATH, isAbsolutePath, isNetworkPath, UNC_PATH, WINDOWS_ABSOLUTE } from "~/lib/openWith";
import { cn, copyText } from "~/lib/utils";
import { usePrefs } from "~/state/prefs";
import { actions } from "~/state/store";
import { toast } from "~/state/toast";
import { FileMenu, useOpenFile } from "../FileMenu";
import { Button } from "../ui/button";
import { ContextMenu, Menu, MenuItem, MenuPopup, MenuTrigger, Tip } from "../ui/overlay";
import { useHighlighter } from "./highlight";
import { type AlertKind, answerMarkdown, type CitationToken, type FileRefToken, type FootnoteToken, isClosedFence, isMathCodeLang, lexMarkdown, type MathRenderFn, type MathToken, tokensContainMath, useMathRenderer, type VisualizationToken } from "./math";
import { MermaidBlock } from "./MermaidBlock";
import { DocumentContext, JumpContext, StreamingContext, ThreadCwdContext, ThreadIdContext, useThreadCwd } from "./threadContext";
import { Visualization } from "./Visualization";

function CodeBlock({ code, lang }: { code: string; lang?: string }) {
  const t = useT();
  const [copied, setCopied] = useState(false);
  const globalWrap = usePrefs((s) => s.codeWrap);
  const [wrapOverride, setWrapOverride] = useState<boolean | null>(null);
  const wrapped = wrapOverride ?? globalWrap;
  const highlight = useHighlighter();
  const html = useMemo(() => highlight?.(code, lang) ?? null, [highlight, code, lang]);
  return (
    <div className="chat-markdown-codeblock group/code relative" data-wrap={wrapped ? "true" : "false"}>
      <div className="chat-markdown-codeblock-header" data-find-skip>
        <span className="min-w-0 truncate font-mono text-2xs">{lang || "text"}</span>
        <div className="flex items-center gap-0.5">
          <Tip label={wrapped ? t("code.unwrap") : t("code.wrap")}>
            <Button
              size="icon-xs"
              variant={wrapped ? "secondary" : "ghost-muted"}
              aria-label={wrapped ? t("code.unwrap") : t("code.wrap")}
              aria-pressed={wrapped}
              onClick={() => setWrapOverride(!wrapped)}
            >
              <WrapTextIcon className="size-3" />
            </Button>
          </Tip>
          <Tip label={copied ? t("common.copied") : t("common.copy")}>
            <Button
              size="icon-xs"
              variant="ghost-muted"
              aria-label={t("common.copy")}
              onClick={() => {
                void copyText(code).then(() => {
                  setCopied(true);
                  setTimeout(() => setCopied(false), 1200);
                });
              }}
            >
              {copied ? <CheckIcon className="size-3" /> : <CopyIcon className="size-3" />}
            </Button>
          </Tip>
        </div>
      </div>
      <pre>{html ? <code dangerouslySetInnerHTML={{ __html: html }} /> : <code>{code}</code>}</pre>
    </div>
  );
}

function MarkdownTable({ table, renderMath }: { table: Tokens.Table; renderMath: MathRenderFn | null }) {
  const t = useT();
  const tableRef = useRef<HTMLTableElement>(null);
  const [copied, setCopied] = useState(false);

  const handleCopy = (format: TableCopyFormat) => {
    const el = tableRef.current;
    if (!el) return;
    void copyTable(el, answerMarkdown(table.raw).trim(), format).then((ok) => {
      if (!ok) return;
      setCopied(true);
      setTimeout(() => setCopied(false), 1200);
    });
  };

  return (
    <div className="group/table">
      <div className="chat-markdown-table">
        <table ref={tableRef}>
          <thead>
            <tr>
              {table.header.map((cell, cellIndex) => (
                <th key={cellIndex} style={{ textAlign: cell.align ?? undefined }}>
                  {inline(cell.tokens, renderMath)}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {table.rows.map((row, rowIndex) => (
              <tr key={rowIndex}>
                {row.map((cell, cellIndex) => (
                  <td key={cellIndex} style={{ textAlign: cell.align ?? undefined }}>
                    {inline(cell.tokens, renderMath)}
                  </td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <div className="mt-0.5 flex justify-end select-none">
        <Menu>
          <Tip label={copied ? t("common.copied") : t("table.copy")}>
            <MenuTrigger
              aria-label={t("table.copy")}
              className="inline-flex size-6 cursor-pointer items-center justify-center rounded-md text-muted-foreground opacity-60 transition-opacity hover:bg-accent hover:text-foreground hover:opacity-100 focus-visible:opacity-100 group-hover/table:opacity-100"
            >
              {copied ? <CheckIcon className="size-3" /> : <CopyIcon className="size-3" />}
            </MenuTrigger>
          </Tip>
          <MenuPopup align="end" className="w-44">
            <MenuItem onClick={() => handleCopy("markdown")}>{t("table.copyMarkdown")}</MenuItem>
            <MenuItem onClick={() => handleCopy("csv")}>{t("table.copyCsv")}</MenuItem>
            <MenuItem onClick={() => handleCopy("html")}>{t("table.copyRich")}</MenuItem>
          </MenuPopup>
        </Menu>
      </div>
    </div>
  );
}

function safeHref(href: string) {
  return /^(https?:|mailto:)/i.test(href) ? href : undefined;
}

interface FileTarget {
  path: string;
  line?: number;
}

const LINE_SUFFIX = /(?:#L(\d+)(?:C\d+)?(?:-L?\d+(?:C\d+)?)?|:(\d+)(?::\d+)?(?:-\d+)?)$/;
const UNIX_ROOTS = new Set(["Users", "home", "usr", "opt", "etc", "var", "tmp", "private", "Volumes", "mnt", "root", "srv", "Applications", "Library", "nix", "bin", "sbin"]);
const DOMAIN_LIKE = /^(?:www\.|[\w-]+\.(?:com|org|net|io|dev|ai|app|co|sh)$)/i;
const RELATIVE_SEGMENT = /^[\w@.+\-()[\]]+$/;
function splitLine(value: string): FileTarget {
  const match = LINE_SUFFIX.exec(value);
  if (!match || match.index === 0) return { path: value };
  const line = Number(match[1] ?? match[2]);
  const path = value.slice(0, match.index);
  return line > 0 ? { path, line } : { path };
}

function hasExtension(name: string) {
  const ext = /\.([A-Za-z0-9]{1,12})$/.exec(name);
  return !!ext && /[A-Za-z]/.test(ext[1]!);
}

/** Files that are conventionally named without an extension. */
const PLAIN_FILE = /^(?:makefile|gnumakefile|dockerfile|containerfile|justfile|rakefile|gemfile|procfile|vagrantfile|brewfile|license|licence|readme|changelog|authors|copying|notice)$/i;

function looksLikeFile(name: string) {
  return hasExtension(name) || PLAIN_FILE.test(name);
}

function safeDecode(value: string) {
  try {
    return decodeURIComponent(value);
  } catch {
    return value;
  }
}

/** A workspace-relative path that is clearly a file: separators, plain segments, a real extension. */
function isRelativeFile(path: string) {
  if (!/[\\/]/.test(path) || /^[@\-~]/.test(path)) return false;
  const segments = path.replace(/^\.{1,2}[\\/]/, "").split(/[\\/]/);
  if (segments.some((segment) => !RELATIVE_SEGMENT.test(segment))) return false;
  return looksLikeFile(segments.at(-1)!) && !DOMAIN_LIKE.test(segments[0]!);
}

/** `README.md:3` names a file at the root of the workspace; without the line it could be any word,
 * and `localhost:3000` or `example.com:8080` is a server. */
function rootFileLine(raw: string) {
  const match = /^([^\\/:\s]+):\d+(?::\d+)?(?:-\d+)?$/.exec(raw);
  return !!match && looksLikeFile(match[1]!) && (!DOMAIN_LIKE.test(match[1]!) || /\.sh$/i.test(match[1]!));
}

/** An inline code span that names a local file or folder, with an optional `:line[:col]`. */
function codePath(text: string, hasCwd: boolean): FileTarget | null {
  const raw = text.trim();
  if (!raw || raw.length > 400 || /[\n<>"|*?`$]/.test(raw) || /^[a-z][a-z0-9+.-]*:\/\//i.test(raw)) return null;
  const target = splitLine(raw);
  const path = target.path;
  if (WINDOWS_ABSOLUTE.test(path) || UNC_PATH.test(path)) return path.length > 3 && !/\s-/.test(path) ? target : null;
  if (/\s/.test(path)) return null;
  if (HOME_PATH.test(path)) return target;
  if (path.startsWith("/")) {
    const segments = path.split("/").filter(Boolean);
    if (segments.length < 2) return null;
    return looksLikeFile(segments.at(-1)!) || UNIX_ROOTS.has(segments[0]!) ? target : null;
  }
  return hasCwd && (isRelativeFile(path) || PLAIN_FILE.test(path) || rootFileLine(raw)) ? target : null;
}

/** A Markdown link target that points at a local file: `file://` URLs or scheme-less paths. */
function linkPath(href: string, hasCwd: boolean): FileTarget | null {
  const raw = href.trim();
  if (!raw || raw.startsWith("#") || raw.startsWith("//")) return null;
  if (/^file:/i.test(raw)) {
    let rest = raw.slice(5);
    let fragment = "";
    const hash = rest.indexOf("#");
    if (hash >= 0) {
      fragment = rest.slice(hash);
      rest = rest.slice(0, hash);
    }
    rest = rest.replace(/\?.*$/, "");
    if (rest.startsWith("//")) {
      rest = rest.slice(2);
      const slash = rest.indexOf("/");
      const host = slash < 0 ? rest : rest.slice(0, slash);
      const tail = slash < 0 ? "" : rest.slice(slash);
      rest = !host || host.toLowerCase() === "localhost" ? tail : `//${host}${tail}`;
    }
    let path = safeDecode(rest);
    if (/^\/[A-Za-z]:(?:[\\/]|$)/.test(path)) path = path.slice(1).replace(/\//g, "\\");
    else if (path.startsWith("//")) path = path.replace(/\//g, "\\");
    if (!path || path === "/") return null;
    const target = splitLine(/^#L\d/.test(fragment) ? path + fragment : path);
    return target.path ? target : null;
  }
  // A name with an extension, then only numbers, is a file and a line rather than a scheme.
  if (/^[a-z][a-z0-9+.-]*:/i.test(raw) && !WINDOWS_ABSOLUTE.test(raw) && !rootFileLine(raw)) return null;
  const target = splitLine(safeDecode(raw));
  if (isAbsolutePath(target.path)) return target.path.length > 1 ? target : null;
  if (!hasCwd) return null;
  const segments = target.path.replace(/^\.{1,2}[\\/]/, "").split(/[\\/]/);
  const last = segments.at(-1) ?? "";
  return looksLikeFile(last) || (segments.length > 1 && segments.slice(0, last ? undefined : -1).every((s) => RELATIVE_SEGMENT.test(s)))
    ? target
    : null;
}

/** A path written in a document, from the folder of that document. */
function besideDocument(document: string, href: string) {
  if (/^(?:[a-z][a-z0-9+.-]*:|[\\/#~])/i.test(href)) return href;
  const [path = "", fragment = ""] = href.split(/(?=[?#])/);
  const parts = document.split(/[\\/]/).slice(0, -1);
  for (const part of path.split(/[\\/]/)) {
    if (part === "..") {
      if (!parts.length || parts.at(-1) === "..") parts.push(part);
      else parts.pop();
    } else if (part !== ".") parts.push(part);
  }
  return parts.join("/") + (/^#L\d/.test(fragment) ? fragment : "");
}

/** The file a document's picture is read from. Null for one from the web, and on a server other than
 * the document's own: Windows would sign in to it as soon as the path is looked at. */
export function picturePath(document: string, href: string) {
  const named = safeDecode(href);
  if (/^[a-z][a-z0-9+.-]+:/i.test(named)) return null;
  const share = (path: string) =>
    /^[\\/]{2}/.test(path) ? path.split(/[\\/]+/).slice(1, 3).join("/").toLowerCase() : null;
  const path = besideDocument(document, named);
  const server = share(path);
  return server === null || server === share(document) ? path : null;
}

/** Off for text that does not come from the user's own threads, such as release notes. */
const FileRefsContext = createContext(true);

function FileRef({ target, variant, children }: { target: FileTarget; variant: "code" | "link"; children: ReactNode }) {
  if (!use(FileRefsContext)) return <>{children}</>;
  return (
    <ActiveFileRef target={target} variant={variant}>
      {children}
    </ActiveFileRef>
  );
}

function ActiveFileRef({ target, variant, children }: { target: FileTarget; variant: "code" | "link"; children: ReactNode }) {
  const cwd = useThreadCwd();
  const threadId = use(ThreadIdContext);
  const { click } = useOpenFile(target, cwd, threadId);
  return (
    <FileMenu file={target} cwd={cwd} threadId={threadId}>
      <button
        type="button"
        title={target.line ? `${target.path}:${target.line}` : target.path}
        className={cn("chat-file-ref", variant === "link" && "chat-file-ref-link")}
        onClick={click}
      >
        {children}
      </button>
    </FileMenu>
  );
}

/** Opens in the system browser; right-click offers the same and copying the address. */
function WebLink({ href, title = href, className, children }: { href: string; title?: string; className?: string; children: ReactNode }) {
  const t = useT();
  const copy = () => void copyText(href).then((ok) => ok && toast.success(t("common.copied")));
  return (
    <ContextMenu
      className="max-w-[min(24rem,calc(100vw-2rem))]"
      content={() => (
        <>
          <div title={href} className="truncate px-2 pt-1 pb-1.5 font-mono text-2xs text-muted-foreground">
            {href}
          </div>
          <MenuItem onClick={() => window.open(href, "_blank", "noopener,noreferrer")}>
            <ExternalLinkIcon />
            {t("open.browser")}
          </MenuItem>
          <MenuItem onClick={copy}>
            <CopyIcon />
            {t("open.copyLink")}
          </MenuItem>
        </>
      )}
    >
      <a href={href} title={title} className={className} target="_blank" rel="noreferrer noopener">
        {children}
      </a>
    </ContextMenu>
  );
}

function InlineCode({ text }: { text: string }) {
  const cwd = useThreadCwd();
  const target = useMemo(() => codePath(text, !!cwd), [text, cwd]);
  return target ? (
    <FileRef target={target} variant="code">
      <code>{text}</code>
    </FileRef>
  ) : (
    <code>{text}</code>
  );
}

function LocalLink({ href, text, children }: { href: string; text: string; children: ReactNode }) {
  const cwd = useThreadCwd();
  const document = use(DocumentContext);
  const target = useMemo(() => linkPath(document ? besideDocument(document.path, href) : href, !!cwd), [href, cwd, document]);
  return target ? (
    <FileRef target={target} variant="link">
      {children}
    </FileRef>
  ) : (
    <code>{text}</code>
  );
}

/** A link to another part of the same text. */
function AnchorLink({ anchor, label, children }: { anchor: string; label?: string; children: ReactNode }) {
  const jump = use(JumpContext);
  return (
    <a
      href={`#${encodeURIComponent(anchor)}`}
      aria-label={label}
      onClick={(event) => {
        event.preventDefault();
        const target = event.currentTarget.closest(".chat-markdown")?.querySelector(`[data-anchor="${CSS.escape(anchor)}"]`);
        if (target) jump(target);
      }}
    >
      {children}
    </a>
  );
}

const CHIP =
  "inline-flex max-w-60 cursor-pointer items-center gap-1 rounded-md border px-1.5 align-middle text-xs leading-[18px] text-muted-foreground no-underline hover:text-foreground";

function PictureName({ children }: { children: ReactNode }) {
  return (
    <>
      <ImageIcon className="size-3 shrink-0" />
      <span className="min-w-0 truncate">{children}</span>
    </>
  );
}

/** A picture on this machine, read through the core; until it is here, and when it cannot be
 * shown, its name stands for it. */
function LocalPicture({ file, cwd, threadId, alt, inLine }: { file: FileTarget; cwd: string | null; threadId: string | null; alt: string; inLine: boolean }) {
  const t = useT();
  const streaming = use(StreamingContext);
  const { path, folder, reachable, click } = useOpenFile(file, cwd, threadId);
  const [state, setState] = useState<{ src: string | null; early: boolean }>({ src: null, early: false });
  const wanted = reachable && (!isNetworkPath(path) || threadId === null);
  // The file may not have been there yet while the reply was being written.
  const again = state.early && !streaming;
  const early = useRef(streaming);
  early.current = streaming;
  useEffect(() => {
    setState({ src: null, early: false });
    if (!wanted) return;
    let active = true;
    const show = (src: string | null) => active && setState({ src, early: !src && early.current });
    client()
      .request("workspace.readFile", { cwd: folder, path, ...(threadId ? { threadId } : {}) })
      .then(({ content }) => {
        if (content.kind === "image") show(`data:${content.mimeType};base64,${content.base64}`);
        else if (content.kind === "text" && /\.svg$/i.test(path) && !content.truncated) show(`data:image/svg+xml,${encodeURIComponent(content.text)}`);
        else show(null);
      })
      .catch(() => show(null));
    return () => {
      active = false;
    };
  }, [folder, path, threadId, wanted, again]);
  const name = path.split(/[\\/]/).at(-1) || path;
  return (
    <FileMenu file={file} cwd={cwd} threadId={threadId}>
      {state.src ? (
        <button
          type="button"
          title={alt || name}
          aria-label={`${alt || name} · ${t("image.expand")}`}
          onClick={() => actions.openLightbox({ src: state.src!, alt: alt || name, filename: name })}
          className="inline-block max-w-full cursor-zoom-in rounded-lg align-bottom outline-none focus-visible:ring-2 focus-visible:ring-ring"
        >
          <img src={state.src} alt="" className={cn("max-w-full rounded-lg", threadId === null ? "" : inLine ? "max-h-40 max-w-60" : "max-h-80")} />
        </button>
      ) : (
        <button type="button" title={file.path} data-find-skip className={CHIP} onClick={click}>
          <PictureName>{alt || name}</PictureName>
        </button>
      )}
    </FileMenu>
  );
}

/** A picture the text names. One on the web is only named: asking for it could tell its server
 * what was in the conversation. */
function Picture({ href, alt, inLine }: { href: string; alt: string; inLine: boolean }) {
  const t = useT();
  const document = use(DocumentContext);
  const threadId = use(ThreadIdContext);
  const cwd = useThreadCwd();
  const beside = document && picturePath(document.path, href);
  const file = useMemo(() => (beside ? { path: beside } : /^data:/i.test(href) ? null : linkPath(href, !!cwd)), [beside, href, cwd]);
  if (/^https?:/i.test(href)) {
    const host = URL.canParse(href) ? new URL(href).host : href;
    return (
      <WebLink href={href} title={`${t("image.web")}\n${href}`} className={CHIP}>
        <span data-find-skip className="contents">
          <PictureName>{alt ? `${alt} · ${host}` : host}</PictureName>
        </span>
      </WebLink>
    );
  }
  if (/^data:image\//i.test(href)) {
    return (
      <button type="button" aria-label={t("image.expand")} onClick={() => actions.openLightbox({ src: href, alt })} className="inline-block max-w-full cursor-zoom-in align-bottom">
        <img src={href} alt={alt} className="max-h-80 max-w-full rounded-lg" />
      </button>
    );
  }
  // Text from elsewhere, such as release notes, reads nothing here.
  if (file && (beside || threadId)) {
    return <LocalPicture file={file} cwd={document ? document.cwd : cwd} threadId={document ? null : threadId} alt={alt} inLine={inLine} />;
  }
  return (
    <span title={href} data-find-skip className={cn(CHIP, "cursor-default hover:text-muted-foreground")}>
      <PictureName>{alt || href}</PictureName>
    </span>
  );
}

/** Whether words share the line of the picture at `at`. */
function amongWords(tokens: Token[], at: number) {
  const words = (token: Token) => token.type !== "image" && !(token.type === "text" && !token.raw.trim());
  for (const step of [-1, 1]) {
    for (let index = at + step; index >= 0 && index < tokens.length && tokens[index]!.type !== "br"; index += step) {
      if (words(tokens[index]!)) return true;
    }
  }
  return false;
}

const ALERTS: Record<AlertKind, { icon: LucideIcon; title: MessageKey }> = {
  note: { icon: InfoIcon, title: "markdown.note" },
  tip: { icon: LightbulbIcon, title: "markdown.tip" },
  important: { icon: MessageSquareWarningIcon, title: "markdown.important" },
  warning: { icon: TriangleAlertIcon, title: "markdown.warning" },
  caution: { icon: OctagonAlertIcon, title: "markdown.caution" },
};

function Alert({ kind, children }: { kind: AlertKind; children: ReactNode }) {
  const t = useT();
  const { icon: Icon, title } = ALERTS[kind];
  return (
    <div className="chat-markdown-alert" data-alert={kind}>
      <div className="chat-markdown-alert-title" data-find-skip>
        <Icon className="size-[1.1em] shrink-0" />
        {t(title)}
      </div>
      {children}
    </div>
  );
}

function Footnotes({ notes, children }: { notes: FootnoteToken[]; children: (tokens: Token[], key: string) => ReactNode }) {
  const t = useT();
  return (
    <ol className="chat-markdown-footnotes">
      {notes.map((note) => (
        <li key={note.number} data-anchor={`fn:${note.number}`}>
          {children(note.tokens ?? [], `fn${note.number}.`)}
          <AnchorLink anchor={`fnref:${note.number}`} label={t("markdown.backToText")}>
            ↩
          </AnchorLink>
        </li>
      ))}
    </ol>
  );
}

const STYLED = new Set(["sub", "sup", "kbd", "b", "strong", "i", "em", "s", "del", "u"]);

/** The few tags without attributes that only style their words; every other tag stays text. */
function withTags(tokens: Token[]): Token[] {
  if (!tokens.some((token) => token.type === "html")) return tokens;
  const out: Token[] = [];
  for (let at = 0; at < tokens.length; at++) {
    const token = tokens[at]!;
    const tag = token.type === "html" ? /^<([a-z]+)\s*\/?>$/i.exec(token.raw.trim())?.[1]?.toLowerCase() : undefined;
    if (tag === "br") {
      out.push({ type: "br", raw: token.raw });
      continue;
    }
    const end = tag && STYLED.has(tag) ? tokens.findIndex((other, index) => index > at && other.type === "html" && other.raw.toLowerCase() === `</${tag}>`) : -1;
    if (end < 0) {
      out.push(token);
      continue;
    }
    out.push({ type: "styled", raw: token.raw, tag, tokens: tokens.slice(at + 1, end) });
    at = end;
  }
  return out;
}

function TagFileRef({ path, line, endLine }: { path: string; line?: number; endLine?: number }) {
  const cwd = useThreadCwd();
  const target = useMemo<FileTarget | null>(() => {
    const trimmed = path.trim();
    if (!trimmed || trimmed.length > 400) return null;
    if (/^file:/i.test(trimmed)) {
      const fromUrl = linkPath(trimmed, !!cwd);
      return fromUrl ? (line ? { path: fromUrl.path, line } : fromUrl) : null;
    }
    if (/^[a-z][a-z0-9+.-]*:/i.test(trimmed) && !WINDOWS_ABSOLUTE.test(trimmed)) return null;
    if (isAbsolutePath(trimmed)) return trimmed.length > 1 ? { path: trimmed, ...(line ? { line } : {}) } : null;
    if (!cwd || /(?:^|[\\/])\.\.(?:[\\/]|$)/.test(trimmed)) return null;
    return { path: trimmed, ...(line ? { line } : {}) };
  }, [path, line, cwd]);
  const base = path.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || path;
  const label = line ? (endLine ? `${base}:${line}-${endLine}` : `${base}:${line}`) : base;
  return target ? (
    <FileRef target={target} variant="code">
      <code>{label}</code>
    </FileRef>
  ) : (
    <code>{label}</code>
  );
}

function MathView({ tex, raw, display, renderMath }: { tex: string; raw: string; display: boolean; renderMath: MathRenderFn | null }) {
  const t = useT();
  const html = useMemo(() => (renderMath ? renderMath(tex, display) : null), [renderMath, tex, display]);
  if (!html) {
    return display ? <pre className="chat-math-fallback" data-find-skip>{raw}</pre> : <span data-find-skip>{raw}</span>;
  }
  const copy = () => void copyText(tex.trim()).then((ok) => ok && toast.success(t("common.copied")));
  return (
    <ContextMenu
      content={() => (
        <MenuItem onClick={copy}>
          <CopyIcon />
          {t("common.copyLatex")}
        </MenuItem>
      )}
    >
      <span className={display ? "chat-math-block" : "chat-math-inline"}>
        <span className="chat-math-source" data-find-skip>{raw}</span>
        <span className="chat-math-render" aria-hidden="true" dangerouslySetInnerHTML={{ __html: html }} />
      </span>
    </ContextMenu>
  );
}

function inline(tokens: Token[] | undefined, renderMath: MathRenderFn | null, keyPrefix = "", plain = false): ReactNode {
  if (!tokens) return null;
  return withTags(tokens).map((token, index, line) => {
    const key = `${keyPrefix}${index}`;
    switch (token.type) {
      case "text":
        return "tokens" in token && token.tokens ? <Fragment key={key}>{inline(token.tokens, renderMath, `${key}.`, plain)}</Fragment> : <Fragment key={key}>{decode(token.text)}</Fragment>;
      case "escape":
        return <Fragment key={key}>{decode(token.text)}</Fragment>;
      case "strong":
        return <strong key={key}>{inline((token as Tokens.Strong).tokens, renderMath, `${key}.`, plain)}</strong>;
      case "em":
        return <em key={key}>{inline((token as Tokens.Em).tokens, renderMath, `${key}.`, plain)}</em>;
      case "del":
        return <del key={key}>{inline((token as Tokens.Del).tokens, renderMath, `${key}.`, plain)}</del>;
      case "codespan":
        return plain ? <code key={key}>{decode(token.text)}</code> : <InlineCode key={key} text={decode(token.text)} />;
      case "fileRef": {
        const ref = token as FileRefToken;
        return plain ? <code key={key}>{ref.path}</code> : <TagFileRef key={key} path={ref.path} line={ref.line} endLine={ref.endLine} />;
      }
      case "citation": {
        const citation = token as CitationToken;
        const sources = citation.sources.join(", ");
        return <sup key={key} title={sources} aria-label={sources} className="cursor-help text-muted-foreground">[{citation.numbers.join(", ")}]</sup>;
      }
      case "math": {
        const math = token as MathToken;
        return <MathView key={key} tex={math.text} raw={math.raw} display={math.display} renderMath={renderMath} />;
      }
      case "br":
        return <br key={key} />;
      case "checkbox":
        return <TaskCheckbox key={key} checked={(token as Tokens.Checkbox).checked} />;
      case "link": {
        const link = token as Tokens.Link;
        const href = safeHref(decode(link.href));
        if (link.href.startsWith("#")) {
          const words = inline(link.tokens, renderMath, `${key}.`, true);
          return link.anchor ? <AnchorLink key={key} anchor={link.anchor}>{words}</AnchorLink> : <Fragment key={key}>{words}</Fragment>;
        }
        if (href) {
          return (
            <WebLink key={key} href={href}>
              {inline(link.tokens, renderMath, `${key}.`, true)}
            </WebLink>
          );
        }
        if (plain) return <code key={key}>{link.text}</code>;
        return (
          <LocalLink key={key} href={link.href} text={link.text}>
            {inline(link.tokens, renderMath, `${key}.`, true)}
          </LocalLink>
        );
      }
      case "image": {
        const image = token as Tokens.Image;
        const [href, alt] = [decode(image.href), decode(image.text)];
        if (plain) return <Fragment key={key}>[{alt || href}]</Fragment>;
        return <Picture key={key} href={href} alt={alt} inLine={amongWords(line, index)} />;
      }
      case "styled": {
        const Tag = token.tag as "b";
        return <Tag key={key}>{inline(token.tokens, renderMath, `${key}.`, plain)}</Tag>;
      }
      case "footnoteRef": {
        const { number, raw } = token as FootnoteToken;
        if (!number) return <Fragment key={key}>{raw}</Fragment>;
        return (
          <sup key={key} data-anchor={`fnref:${number}`}>
            <AnchorLink anchor={`fn:${number}`}>{number}</AnchorLink>
          </sup>
        );
      }
      case "html":
        return <Fragment key={key}>{token.raw}</Fragment>;
      default:
        return <Fragment key={key}>{token.raw}</Fragment>;
    }
  });
}

function TaskCheckbox({ checked }: { checked: boolean }) {
  return <input type="checkbox" checked={checked} readOnly />;
}

const entities: Record<string, string> = { "&amp;": "&", "&lt;": "<", "&gt;": ">", "&quot;": '"', "&#39;": "'" };
function decode(text: string) {
  return text.replace(/&(amp|lt|gt|quot|#39);/g, (match) => entities[match] ?? match);
}

function blocks(tokens: Token[], renderMath: MathRenderFn | null, keyPrefix = "", streaming = false): ReactNode {
  return tokens.map((token, index) => {
    const key = `${keyPrefix}${index}`;
    switch (token.type) {
      case "space":
        return null;
      // marked puts a task item's box among its tokens: first in a tight item, inside the paragraph in a loose one.
      case "checkbox":
        return <TaskCheckbox key={key} checked={(token as Tokens.Checkbox).checked} />;
      case "visualization": {
        const visual = token as VisualizationToken;
        return (
          <Visualization key={`${key}:${visual.path}`} visual={visual} streaming={streaming}>
            {(path) => <TagFileRef path={path} />}
          </Visualization>
        );
      }
      case "paragraph":
        return <p key={key}>{inline((token as Tokens.Paragraph).tokens, renderMath, `${key}.`)}</p>;
      case "heading": {
        const heading = token as Tokens.Heading;
        const Tag = `h${Math.min(6, heading.depth + 1)}` as "h2";
        return <Tag key={key} data-anchor={heading.anchor}>{inline(heading.tokens, renderMath, `${key}.`)}</Tag>;
      }
      case "math": {
        const math = token as MathToken;
        return (
          <div key={key} className="my-2.5">
            <MathView tex={math.text} raw={math.raw.trim()} display renderMath={renderMath} />
          </div>
        );
      }
      case "code": {
        const code = token as Tokens.Code;
        const lang = code.lang?.trim().split(/\s/)[0];
        if (isMathCodeLang(code.lang) && isClosedFence(token.raw)) {
          return (
            <div key={key} className="my-2.5">
              <MathView tex={code.text.trim()} raw={token.raw.replace(/\r?\n$/, "")} display renderMath={renderMath} />
            </div>
          );
        }
        if (lang?.toLowerCase() === "mermaid") {
          return <MermaidBlock key={key} code={code.text} streaming={streaming || !isClosedFence(token.raw)} />;
        }
        return <CodeBlock key={key} code={code.text} lang={lang} />;
      }
      case "blockquote": {
        const quote = token as Tokens.Blockquote;
        const content = blocks(quote.tokens, renderMath, `${key}.`, streaming);
        return quote.alert ? <Alert key={key} kind={quote.alert}>{content}</Alert> : <blockquote key={key}>{content}</blockquote>;
      }
      case "footnotes":
        return (
          <Footnotes key={key} notes={token.tokens as FootnoteToken[]}>
            {(tokens, prefix) => blocks(tokens, renderMath, prefix, streaming)}
          </Footnotes>
        );
      case "hr":
        return <hr key={key} />;
      case "list": {
        const list = token as Tokens.List;
        const items = list.items.map((item, itemIndex) => (
          <li key={itemIndex} className={item.task ? "task-list-item" : undefined}>
            {item.loose
              ? blocks(item.tokens, renderMath, `${key}.${itemIndex}.`, streaming)
              : listItemInline(item.tokens, renderMath, `${key}.${itemIndex}.`, streaming)}
          </li>
        ));
        const start = Number(list.start || 1);
        const digits = String(start + list.items.length - 1).length;
        return list.ordered ? (
          <ol key={key} start={start} style={digits > 2 ? ({ "--extra-digits": digits - 2 } as CSSProperties) : undefined}>
            {items}
          </ol>
        ) : (
          <ul key={key}>{items}</ul>
        );
      }
      case "table": {
        return <MarkdownTable key={key} table={token as Tokens.Table} renderMath={renderMath} />;
      }
      case "html":
        return /^(?:\s*<br\s*\/?>)+\s*$/i.test(token.raw) ? <br key={key} /> : <p key={key}>{token.raw}</p>;
      case "text": {
        const text = token as Tokens.Text;
        return <p key={key}>{text.tokens ? inline(text.tokens, renderMath, `${key}.`) : decode(text.text)}</p>;
      }
      default:
        return <p key={key}>{token.raw}</p>;
    }
  });
}

function listItemInline(tokens: Token[], renderMath: MathRenderFn | null, keyPrefix: string, streaming = false): ReactNode {
  return tokens.map((token, index) => {
    if (token.type === "text") {
      const text = token as Tokens.Text;
      return <Fragment key={index}>{text.tokens ? inline(text.tokens, renderMath, `${keyPrefix}${index}.`) : decode(text.text)}</Fragment>;
    }
    return <Fragment key={index}>{blocks([token], renderMath, `${keyPrefix}${index}.`, streaming)}</Fragment>;
  });
}

const FRONT_MATTER = /^---[ \t]*\r?\n([\s\S]*?)\r?\n(?:---|\.\.\.)[ \t]*(?:\r?\n|$)/;

/** A file shown as a document: its links and pictures lead from its folder, and the block of
 * properties at its start folds into one line. */
export function MarkdownDocument({ text, cwd, path }: { text: string; cwd: string; path: string }) {
  const document = useMemo(() => ({ cwd, path }), [cwd, path]);
  const [front, properties] = FRONT_MATTER.exec(text) ?? ["", ""];
  return (
    <DocumentContext value={document}>
      <ThreadCwdContext value={cwd || null}>
        {properties?.trim() ? (
          <details className="mb-3 text-xs text-muted-foreground">
            <summary className="cursor-pointer truncate">{properties.trim().split(/\r?\n/).join(" · ")}</summary>
            <pre className="mt-1.5 overflow-x-auto rounded-md bg-muted/60 px-3 py-2 font-mono">{properties}</pre>
          </details>
        ) : null}
        <Markdown text={text.slice(front.length)} />
      </ThreadCwdContext>
    </DocumentContext>
  );
}

export const Markdown = memo(function Markdown({
  text,
  className,
  fileRefs = true,
  streaming = false,
  agentMessage = false,
}: {
  text: string;
  className?: string;
  fileRefs?: boolean;
  streaming?: boolean;
  agentMessage?: boolean;
}) {
  const inDocument = !!use(DocumentContext);
  const tokens = useMemo(() => lexMarkdown(text, agentMessage, inDocument), [text, agentMessage, inDocument]);
  const hasMath = useMemo(() => tokensContainMath(tokens), [tokens]);
  const renderMath = useMathRenderer(hasMath);
  return (
    <FileRefsContext value={fileRefs}>
      <StreamingContext value={streaming}>
        <div className={cn("chat-markdown", className)}>{blocks(tokens, renderMath, "", streaming)}</div>
      </StreamingContext>
    </FileRefsContext>
  );
});
