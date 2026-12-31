import { Dialog as DialogPrimitive } from "@base-ui/react/dialog";
import { CircleAlertIcon, CircleCheckIcon, InfoIcon, PanelLeftIcon, PanelLeftOpenIcon, WifiOffIcon, XIcon } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { hostId } from "~/api/hosts";
import { useT } from "~/i18n";
import { getDesktopChrome } from "~/lib/desktopChrome";
import { digitOf } from "~/lib/digit";
import { samePath, threadLabel } from "~/lib/format";
import { binding, type CommandId, formatShortcut, isBareShortcut, matchesShortcut, useBinding } from "~/lib/keyboard";
import { cn, isMac, overlayOpen } from "~/lib/utils";
import { clampSidebarWidth, SIDEBAR_DEFAULT, SIDEBAR_MIN, setSidebarCollapsed, setSidebarWidth, setUiZoom, usePrefs } from "~/state/prefs";
import { useHostName, useHosts } from "~/state/hosts";
import { actions, isActiveRootThread, switchHost, useStore } from "~/state/store";
import { hasUnseenFailure, threadAttention } from "~/state/threadState";
import { dismiss, useToasts } from "~/state/toast";
import { CommandPalette } from "./CommandPalette";
import { EmptyState } from "./EmptyState";
import { HostProblem, HostTag } from "./HostSwitcher";
import { ImageLightbox } from "./ImageLightbox";
import { SettingsView } from "./settings/SettingsView";
import { NewThread } from "./chat/NewThread";
import { quoteActiveSelection } from "./chat/SelectionActions";
import { ThreadView } from "./chat/ThreadView";
import { stepTurn } from "./chat/TurnRail";
import { isQuickChatFolder, isScratchOrTempPath } from "~/lib/quickChats";
import { SidebarContent } from "./sidebar/Sidebar";
import { AutoAllowConfirm } from "./AutoAllow";
import { Button } from "./ui/button";
import { Dialog, DialogDescription, DialogFooter, DialogPopup, DialogTitle, Tip } from "./ui/overlay";
import { WindowControls } from "./WindowChrome";

/** Whether page headers need to show on desktop to hold the expand-sidebar button. */
export function useSidebarCollapsed() {
  return usePrefs((s) => s.sidebarCollapsed);
}

/** What a sidebar out of sight would show about other threads, worst first. */
function useHiddenAttention() {
  const filters = useStore((s) => s.filters);
  return useStore(
    useShallow((s) => {
      const shown = s.route.view === "thread" ? s.route.threadId : null;
      const listed = Object.values(s.threads).filter((thread) => thread.id !== shown && isActiveRootThread(thread, filters, s.unreadCompleted));
      const waiting = listed.filter((thread) => threadAttention(thread) === "input").length;
      const dot = waiting
        ? "bg-warning"
        : listed.some(hasUnseenFailure)
          ? "bg-destructive"
          : listed.some((thread) => s.unreadCompleted[thread.id])
            ? "bg-info"
            : null;
      return { waiting, dot };
    }),
  );
}

/** Opens the drawer sidebar on small screens and, when the desktop sidebar is collapsed, expands it. */
export function MobileSidebarButton({ className }: { className?: string }) {
  const t = useT();
  const collapsed = useSidebarCollapsed();
  const shortcut = formatShortcut(useBinding("sidebar"));
  const { waiting, dot } = useHiddenAttention();
  const named = (label: string) => (waiting ? `${label}, ${t("sidebar.waiting", { n: waiting })}` : label);
  const mark = dot ? <span aria-hidden className={cn("absolute top-1 right-1 size-2 rounded-full ring-2 ring-background", dot)} /> : null;
  return (
    <>
      <Button
        size="icon-sm"
        variant="ghost"
        className={cn("-ms-1.5 md:hidden", className)}
        aria-label={named(t("sidebar.toggle"))}
        onClick={() => useStore.setState({ mobileSidebarOpen: true })}
      >
        <PanelLeftIcon />
        {mark}
      </Button>
      {collapsed ? (
        <Tip label={shortcut ? `${t("sidebar.expand")} · ${shortcut}` : t("sidebar.expand")} side="bottom">
          <Button size="icon-sm" variant="ghost" className={cn("-ms-1.5 max-md:hidden", className)} aria-label={named(t("sidebar.expand"))} onClick={actions.toggleSidebar}>
            <PanelLeftOpenIcon />
            {mark}
          </Button>
        </Tip>
      ) : null}
      <HostTag className={collapsed ? undefined : "md:hidden"} />
    </>
  );
}

function MobileSidebar() {
  const open = useStore((s) => s.mobileSidebarOpen);
  return (
    <DialogPrimitive.Root open={open} onOpenChange={(next) => useStore.setState({ mobileSidebarOpen: next })}>
      <DialogPrimitive.Portal>
        <DialogPrimitive.Backdrop className="fixed inset-0 z-50 bg-black/40 transition-opacity duration-200 data-ending-style:opacity-0 data-starting-style:opacity-0 md:hidden" />
        <DialogPrimitive.Popup className="fixed inset-y-0 left-0 z-50 w-[min(20rem,calc(100vw-3rem))] border-r bg-sidebar pt-[env(safe-area-inset-top)] text-sidebar-foreground shadow-xl outline-none transition-transform duration-250 ease-(--ease-drawer) data-ending-style:-translate-x-full data-starting-style:-translate-x-full md:hidden">
          <SidebarContent />
        </DialogPrimitive.Popup>
      </DialogPrimitive.Portal>
    </DialogPrimitive.Root>
  );
}

function ConnectionBanner() {
  const t = useT();
  const connection = useStore((s) => s.connection);
  const loaded = useStore((s) => s.threadsLoaded);
  const host = useHostName();
  const offline = useHosts((s) => s.check !== null);
  if (connection === "open") return null;
  const status = host
    ? offline || loaded ? t("host.unreachable", { host }) : t("host.connecting", { host })
    : loaded ? t("conn.lost") : t("conn.connecting");
  return (
    <div className="pointer-events-none fixed inset-x-0 top-[calc(env(safe-area-inset-top)+0.75rem)] z-[60] flex justify-center">
      <div className="dropdown-glass flex items-center gap-2 rounded-full px-3 py-1.5 text-xs font-medium shadow-lg">
        <WifiOffIcon className="size-3.5 text-warning-foreground" />
        {status}
        {hostId !== null ? (
          <button type="button" onClick={() => void switchHost(null)} className="pointer-events-auto cursor-pointer rounded-md px-1.5 py-0.5 text-primary hover:bg-accent">
            {t("host.back")}
          </button>
        ) : null}
      </div>
    </div>
  );
}

function DetachConfirm() {
  const t = useT();
  const prompt = useStore((s) => s.detachPrompt);
  const agentName = useStore((s) => {
    if (!prompt) return "";
    const summary = s.threads[prompt.threadId] ?? s.open[prompt.threadId]?.summary;
    return s.agents.find((agent) => agent.id === summary?.agentId)?.name ?? summary?.agentId ?? "";
  });
  if (!prompt) return null;
  const final = prompt.kind === "final";
  const reload = prompt.kind === "reload";
  const stuck = prompt.kind === "stuck";
  const settings = prompt.kind === "settings";
  const release = () => {
    actions.dismissDetachPrompt(true);
    if (!prompt.answer) void actions.releaseThread(prompt.threadId, !final);
  };
  return (
    <Dialog open onOpenChange={(open) => !open && actions.dismissDetachPrompt()}>
      <DialogPopup className="max-w-md">
        <div className="flex flex-col gap-4 p-5">
          <div className="flex flex-col gap-1.5 pe-8">
            <DialogTitle>{stuck ? t("thread.stuckTitle", { agent: agentName }) : t(final ? "thread.releaseFinalTitle" : settings ? "settings.stopActiveTitle" : "thread.detachBackgroundTitle")}</DialogTitle>
            <DialogDescription>
              {final
                ? t("thread.releaseFinalBody", { agent: agentName })
                : reload
                  ? t("thread.reloadBackgroundBody")
                  : stuck
                    ? t("thread.stuckBody")
                    : settings
                      ? prompt.message
                      : `${prompt.message} ${t("thread.detachBackgroundBody")}`}
            </DialogDescription>
          </div>
          <DialogFooter>
            <Button variant="ghost" onClick={() => actions.dismissDetachPrompt()}>
              {t("common.cancel")}
            </Button>
            <Button variant="destructive" onClick={release}>
              {t(final ? "thread.releaseFinalConfirm" : reload ? "thread.reloadBackgroundConfirm" : stuck ? "thread.stuckConfirm" : settings ? "settings.stopActiveConfirm" : "thread.detachBackgroundConfirm")}
            </Button>
          </DialogFooter>
        </div>
      </DialogPopup>
    </Dialog>
  );
}

function Toasts() {
  const toasts = useToasts((s) => s.toasts);
  return (
    // Top right below the header, as in T3 Code, so a notice never covers send or stop.
    <div className="pointer-events-none fixed inset-x-0 top-[calc(env(safe-area-inset-top)+var(--workspace-topbar-height)+0.5rem)] z-[150] flex flex-col items-center gap-2 px-4 sm:right-4 sm:left-auto sm:items-end sm:px-0">
      {toasts.map((toast) => {
        const Icon = toast.kind === "error" ? CircleAlertIcon : toast.kind === "success" ? CircleCheckIcon : InfoIcon;
        return (
          <div key={toast.id} className="dropdown-glass pointer-events-auto flex max-w-sm items-start gap-2 rounded-lg py-3 pe-2.5 ps-3.5 text-sm shadow-xl shadow-black/15">
            <Icon className={cn("mt-0.5 size-4 shrink-0", toast.kind === "error" ? "text-error" : toast.kind === "success" ? "text-success" : "text-info")} />
            <span className="min-w-0 flex-1">{toast.text}</span>
            {toast.action ? (
              <button
                type="button"
                onClick={() => {
                  toast.action?.onClick();
                  dismiss(toast.id);
                }}
                className="-my-px shrink-0 rounded-md px-2 py-0.5 text-xs font-medium text-primary hover:bg-accent"
              >
                {toast.action.label}
              </button>
            ) : null}
            <button type="button" onClick={() => dismiss(toast.id)} className="mt-0.5 flex size-4 shrink-0 items-center justify-center rounded-sm text-muted-foreground hover:text-foreground">
              <XIcon className="size-3.5" />
            </button>
          </div>
        );
      })}
    </div>
  );
}

/** What the browser tab and its history call this page, with a mark while an agent waits. */
function usePageTitle() {
  const t = useT();
  const { waiting } = useHiddenAttention();
  const route = useStore((s) => s.route);
  const thread = useStore((s) => (route.view === "thread" ? (s.open[route.threadId]?.summary ?? s.threads[route.threadId]) : undefined));
  const asks = thread && threadAttention(thread) === "input";
  const page =
    route.view === "thread" ? thread && threadLabel(thread) : route.view === "new" ? t("sidebar.newThread") : route.view === "settings" ? t(`settings.${route.section}`) : null;
  const name = asks ? [t("status.awaiting_input"), page].filter(Boolean).join(" · ") : page;
  return asks || waiting ? `● ${name ?? t("status.awaiting_input")}` : name;
}

export function Shell() {
  const t = useT();
  const route = useStore((s) => s.route);
  const host = useHostName();
  const refused = useHosts((s) => s.check?.state === "unpaired" || s.check?.state === "incompatible");
  const collapsed = useSidebarCollapsed();
  const savedWidth = usePrefs((s) => s.sidebarWidth);
  const [dragWidth, setDragWidth] = useState<number | null>(null);
  const [previewCollapse, setPreviewCollapse] = useState(false);
  const dragRef = useRef<{ x: number; width: number } | null>(null);
  const shellRef = useRef<HTMLDivElement>(null);

  const title = usePageTitle();
  useEffect(() => {
    document.title = [title, host, "Verre"].filter(Boolean).join(" · ");
  }, [title, host]);

  useEffect(() => {
    const viewport = window.visualViewport;
    const shell = shellRef.current;
    if (!viewport || !shell) return;

    const fitViewport = () => {
      if (viewport.scale === 1 && viewport.height > 0 && viewport.height < window.innerHeight - 1) {
        shell.style.setProperty("--verre-viewport-height", `${viewport.height}px`);
        shell.style.setProperty("--verre-viewport-top", `${viewport.offsetTop}px`);
      } else {
        shell.style.removeProperty("--verre-viewport-height");
        shell.style.removeProperty("--verre-viewport-top");
      }
    };
    fitViewport();
    viewport.addEventListener("resize", fitViewport);
    viewport.addEventListener("scroll", fitViewport);
    return () => {
      viewport.removeEventListener("resize", fitViewport);
      viewport.removeEventListener("scroll", fitViewport);
    };
  }, []);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229 || event.defaultPrevented) return;
      const state = useStore.getState();
      const threadId = state.route.view === "thread" ? state.route.threadId : null;
      const target = event.target instanceof HTMLElement ? event.target : null;
      const typing = !!target?.closest("input, textarea, select, [contenteditable='true']");
      const inComposer = !!target?.matches("textarea[data-composer]");
      const run = (id: CommandId, action: () => void, available = true) => {
        const shortcut = binding(id);
        if (!available || !matchesShortcut(event, shortcut)) return false;
        if (isBareShortcut(shortcut) && (id === "stop" ? !inComposer : typing)) return false;
        event.preventDefault();
        action();
        return true;
      };
      const summary = threadId ? (state.open[threadId]?.summary ?? state.threads[threadId]) : undefined;
      const running = summary?.status === "running" || summary?.status === "awaiting_input";
      const quiet = !overlayOpen() && !state.paletteOpen;
      if (
        run("palette", () => useStore.setState((current) => ({ paletteOpen: !current.paletteOpen }))) ||
        run("find", () => {
          const selected = window.getSelection()?.toString().trim();
          actions.openFind(threadId!, selected && selected.length <= 200 && !/[\r\n]/.test(selected) ? selected : undefined);
        }, !!threadId && !state.paletteOpen) ||
        run("quoteSelection", () => {
          quoteActiveSelection(threadId!);
        }, !!threadId && quiet) ||
        run("sidebar", () => actions.toggleSidebar()) ||
        run("newThread", () => {
          const rawCwd = summary?.cwd?.trim() ? summary.cwd : null;
          const known = rawCwd ? state.projects.find((project) => samePath(project.path, rawCwd)) : undefined;
          const cwd =
            rawCwd && (!known || known.exists) && !isQuickChatFolder(rawCwd, state.projects, state.app) && !isScratchOrTempPath(rawCwd)
              ? (known?.path ?? rawCwd)
              : null;
          actions.navigate({ view: "new", projectPath: cwd, agentId: null });
        }) ||
        run("changes", () => actions.toggleChangesDrawer(), !!threadId) ||
        run("rawLog", () => actions.toggleRawDrawer(), !!threadId) ||
        run("previousTurn", () => stepTurn(-1), !!threadId && quiet) ||
        run("nextTurn", () => stepTurn(1), !!threadId && quiet) ||
        run("previousThread", () => actions.cycleThread(-1), quiet && !(event.target instanceof HTMLSelectElement)) ||
        run("nextThread", () => actions.cycleThread(1), quiet && !(event.target instanceof HTMLSelectElement)) ||
        run("nextWaiting", () => actions.openNextWaiting()) ||
        run("navBack", () => void actions.goBack(), quiet && !(event.target instanceof HTMLSelectElement)) ||
        run("navForward", () => void actions.goForward(), quiet && !(event.target instanceof HTMLSelectElement)) ||
        run("focusComposer", () => document.querySelector<HTMLTextAreaElement>("textarea[data-composer]")?.focus(), quiet) ||
        run("stop", () => void actions.interrupt(threadId!), !!threadId && running && quiet)
      ) {
        return;
      }
      const mod = isMac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
      if (mod && !event.altKey && getDesktopChrome().chrome !== "web") {
        if (event.key === "=" || event.key === "+") {
          event.preventDefault();
          setUiZoom(usePrefs.getState().uiZoom + 0.1);
          return;
        }
        if (event.key === "-" || event.key === "_") {
          event.preventDefault();
          setUiZoom(usePrefs.getState().uiZoom - 0.1);
          return;
        }
        if (digitOf(event) === 0 && (!event.shiftKey || event.key === "0")) {
          event.preventDefault();
          setUiZoom(1);
          return;
        }
      }
      if (event.altKey && !event.metaKey && !event.ctrlKey && !event.shiftKey && quiet && !(event.target instanceof HTMLSelectElement)) {
        const digit = /^Digit([1-9])$/.exec(event.code)?.[1];
        if (digit) {
          event.preventDefault();
          actions.jumpToActive(Number(digit) - 1);
          return;
        }
      }
      if (event.key === "Escape" && state.rightDrawer && !state.paletteOpen && !state.mobileSidebarOpen && !state.lightbox && !overlayOpen()) {
        actions.closeDrawer();
      }
    };
    const onMouseNav = (event: MouseEvent) => {
      if (event.button !== 3 && event.button !== 4) return;
      if (overlayOpen() || useStore.getState().paletteOpen || useStore.getState().lightbox) return;
      event.preventDefault();
      if (event.button === 3) actions.goBack();
      else actions.goForward();
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("mouseup", onMouseNav);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("mouseup", onMouseNav);
    };
  }, []);

  const effectiveCollapsed = collapsed || previewCollapse;
  const sidebarWidth = dragWidth ?? savedWidth;
  const onSidebarPointerDown = (event: React.PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0 || collapsed) return;
    event.preventDefault();
    event.currentTarget.setPointerCapture(event.pointerId);
    dragRef.current = { x: event.clientX, width: sidebarWidth };
    setDragWidth(sidebarWidth);
    setPreviewCollapse(false);
  };
  const onSidebarPointerMove = (event: React.PointerEvent<HTMLDivElement>) => {
    const start = dragRef.current;
    if (!start) return;
    const raw = start.width + (event.clientX - start.x);
    if (raw < SIDEBAR_MIN - 48) {
      setPreviewCollapse(true);
    } else {
      setPreviewCollapse(false);
      setDragWidth(clampSidebarWidth(raw));
    }
  };
  const onSidebarPointerUp = (event: React.PointerEvent<HTMLDivElement>) => {
    if (!dragRef.current) return;
    dragRef.current = null;
    event.currentTarget.releasePointerCapture(event.pointerId);
    if (previewCollapse) {
      setPreviewCollapse(false);
      setDragWidth(null);
      setSidebarCollapsed(true);
      return;
    }
    if (dragWidth !== null) setSidebarWidth(dragWidth);
    setDragWidth(null);
  };

  return (
    <div
      ref={shellRef}
      className={cn(
        "relative top-[var(--verre-viewport-top,0px)] flex h-[calc(var(--verre-viewport-height,100dvh)-env(safe-area-inset-top))] min-h-0 w-full",
        dragWidth !== null && "select-none",
      )}
    >
      <aside
        data-app-sidebar
        data-collapsed={effectiveCollapsed || undefined}
        inert={effectiveCollapsed}
        style={effectiveCollapsed ? undefined : { width: sidebarWidth }}
        className={cn(
          // Clip: the resize handle hangs 2px past the edge, and a hidden box could be scrolled to it.
          "relative hidden h-full shrink-0 overflow-clip border-sidebar-border bg-sidebar text-sidebar-foreground md:block",
          dragWidth === null && "transition-[width,border-color] duration-200 ease-out",
          effectiveCollapsed ? "w-0 border-r-0" : "border-r",
        )}
      >
        <div className="h-full" style={{ width: sidebarWidth }}>
          <SidebarContent />
        </div>
        {!collapsed ? (
          <div
            role="separator"
            aria-orientation="vertical"
            aria-label={t("drawer.resize")}
            onPointerDown={onSidebarPointerDown}
            onPointerMove={onSidebarPointerMove}
            onPointerUp={onSidebarPointerUp}
            onPointerCancel={onSidebarPointerUp}
            onDoubleClick={() => setSidebarWidth(SIDEBAR_DEFAULT)}
            className={cn(
              "absolute inset-y-0 -right-0.5 z-20 hidden w-1.5 cursor-col-resize transition-colors hover:bg-ring/40 md:block",
              dragWidth !== null && "bg-ring/50",
            )}
          />
        ) : null}
      </aside>
      <MobileSidebar />
      <main className="relative flex min-h-0 min-w-0 flex-1 flex-col bg-background">
        {refused && route.view !== "settings" ? (
          <HostProblem />
        ) : route.view === "thread" ? (
          <ThreadView key={route.threadId} threadId={route.threadId} />
        ) : route.view === "new" ? (
          <NewThread projectPath={route.projectPath} agentId={route.agentId} />
        ) : route.view === "settings" ? (
          <SettingsView section={route.section} />
        ) : (
          <EmptyState />
        )}
      </main>
      <CommandPalette />
      <ImageLightbox />
      <WindowControls />
      {refused ? null : <ConnectionBanner />}
      <Toasts />
      <DetachConfirm />
      <AutoAllowConfirm />
    </div>
  );
}
