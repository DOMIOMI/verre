import { RefreshCwIcon, SquareTerminalIcon, Trash2Icon, XIcon } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useT } from "~/i18n";
import {
  canUseTerminal,
  closeEmbeddedTerminal,
  listenTerminalOutput,
  startEmbeddedTerminal,
  writeEmbeddedTerminal,
} from "~/lib/desktopChrome";
import { basename } from "~/lib/format";
import { actions } from "~/state/store";
import { errorMessage, toast } from "~/state/toast";
import { Button } from "../ui/button";
import { Tip } from "../ui/overlay";
import { DrawerHeader } from "./DrawerHeader";

const MAX_OUTPUT_CHARS = 120_000;

export function TerminalPanel({ cwd }: { cwd: string }) {
  const t = useT();
  const available = canUseTerminal();
  const [output, setOutput] = useState("");
  const [command, setCommand] = useState("");
  const [history, setHistory] = useState<string[]>([]);
  const [historyIndex, setHistoryIndex] = useState<number | null>(null);
  const [session, setSession] = useState(0);
  const scrollerRef = useRef<HTMLPreElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (!available) return;
    setOutput("");
    const stopListening = listenTerminalOutput((chunk) => {
      setOutput((prev) => {
        const next = prev + chunk;
        return next.length > MAX_OUTPUT_CHARS ? next.slice(next.length - MAX_OUTPUT_CHARS) : next;
      });
    });
    void startEmbeddedTerminal(cwd).catch((error: unknown) => toast.error(errorMessage(error)));
    requestAnimationFrame(() => inputRef.current?.focus());
    return () => {
      stopListening?.();
      void closeEmbeddedTerminal().catch(() => undefined);
    };
  }, [available, cwd, session]);

  useEffect(() => {
    const el = scrollerRef.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [output]);

  const send = () => {
    const line = command;
    setCommand("");
    setHistoryIndex(null);
    if (line.trim()) {
      setHistory((prev) => (prev.at(-1) === line ? prev : [...prev.slice(-99), line]));
    }
    setOutput((prev) => `${prev}${prev && !prev.endsWith("\n") ? "\n" : ""}> ${line}\n`);
    void writeEmbeddedTerminal(`${line}\r\n`).catch((error: unknown) => toast.error(errorMessage(error)));
  };

  const label = cwd ? basename(cwd) || cwd : "Terminal";

  return (
    <>
      <DrawerHeader>
        <SquareTerminalIcon className="size-4 shrink-0 text-muted-foreground" />
        <span className="min-w-0 truncate text-sm font-medium" title={cwd || "Terminal"}>
          {label}
        </span>
        <div className="ms-auto flex shrink-0 items-center gap-0.5" data-no-drag>
          <Tip label="Clear">
            <Button size="icon-sm" variant="ghost" aria-label="Clear" onClick={() => setOutput("")}>
              <Trash2Icon />
            </Button>
          </Tip>
          <Tip label="Restart">
            <Button size="icon-sm" variant="ghost" aria-label="Restart" onClick={() => setSession((n) => n + 1)}>
              <RefreshCwIcon />
            </Button>
          </Tip>
          <Tip label={t("common.close")}>
            <Button size="icon-sm" variant="ghost" aria-label={t("common.close")} onClick={actions.closeDrawer}>
              <XIcon />
            </Button>
          </Tip>
        </div>
      </DrawerHeader>
      {available ? (
        <div className="flex min-h-0 flex-1 flex-col bg-background">
          <pre
            ref={scrollerRef}
            onClick={() => inputRef.current?.focus()}
            className="min-h-0 flex-1 overflow-auto px-3.5 py-3 font-mono text-xs leading-5 whitespace-pre-wrap break-words text-foreground/90 select-text"
          >
            {output || "Ready."}
          </pre>
          <form
            className="flex items-center gap-2 border-t border-border/70 bg-card/60 px-3 py-2"
            onSubmit={(event) => {
              event.preventDefault();
              send();
            }}
          >
            <span className="select-none font-mono text-xs font-semibold text-muted-foreground">&gt;</span>
            <input
              ref={inputRef}
              type="text"
              value={command}
              onChange={(event) => {
                setCommand(event.target.value);
                setHistoryIndex(null);
              }}
              onKeyDown={(event) => {
                if (event.key === "ArrowUp" && history.length > 0) {
                  event.preventDefault();
                  const next = historyIndex === null ? history.length - 1 : Math.max(0, historyIndex - 1);
                  setHistoryIndex(next);
                  setCommand(history[next] ?? "");
                } else if (event.key === "ArrowDown" && historyIndex !== null) {
                  event.preventDefault();
                  const next = historyIndex + 1;
                  if (next >= history.length) {
                    setHistoryIndex(null);
                    setCommand("");
                  } else {
                    setHistoryIndex(next);
                    setCommand(history[next] ?? "");
                  }
                } else if (event.ctrlKey && event.key.toLowerCase() === "l") {
                  event.preventDefault();
                  setOutput("");
                }
              }}
              placeholder="Enter command..."
              spellCheck={false}
              autoComplete="off"
              className="min-w-0 flex-1 bg-transparent font-mono text-xs text-foreground outline-none placeholder:text-muted-foreground/70"
            />
          </form>
        </div>
      ) : (
        <div className="flex flex-1 items-center justify-center p-6 text-center text-sm text-muted-foreground">
          Terminal is available in the desktop app.
        </div>
      )}
    </>
  );
}
