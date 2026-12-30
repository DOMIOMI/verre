import { ArrowLeftIcon, ArrowRightIcon, ExternalLinkIcon, GlobeIcon, RefreshCwIcon, XIcon } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { useT } from "~/i18n";
import {
  type BrowserRect,
  canEmbedBrowser,
  closeEmbeddedBrowser,
  embeddedBrowserAction,
  navigateEmbeddedBrowser,
  openEmbeddedBrowser,
  setEmbeddedBrowserBounds,
} from "~/lib/desktopChrome";
import { actions } from "~/state/store";
import { errorMessage, toast } from "~/state/toast";
import { Button } from "../ui/button";
import { Tip } from "../ui/overlay";
import { DrawerHeader } from "./DrawerHeader";

function normalizeUrl(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed) return "https://google.com";
  if (/^https?:\/\//i.test(trimmed)) return trimmed;
  if (/^[a-z0-9-]+(?:\.[a-z0-9-]+)+(?:[:/?#]|$)/i.test(trimmed) || /^localhost(?::\d+)?(?:\/|$)/i.test(trimmed)) {
    return trimmed.startsWith("localhost") ? `http://${trimmed}` : `https://${trimmed}`;
  }
  return `https://www.google.com/search?q=${encodeURIComponent(trimmed)}`;
}

function measureViewport(el: HTMLElement): BrowserRect {
  const rect = el.getBoundingClientRect();
  const zoomRaw = Number.parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--desktop-zoom"));
  const zoom = Number.isFinite(zoomRaw) && zoomRaw > 0 ? zoomRaw : 1;
  return {
    x: Math.max(0, Math.round(rect.left * zoom)),
    y: Math.max(0, Math.round(rect.top * zoom)),
    width: Math.max(0, Math.round(rect.width * zoom)),
    height: Math.max(0, Math.round(rect.height * zoom)),
  };
}

export function BrowserPanel({ url }: { url: string }) {
  const t = useT();
  const native = canEmbedBrowser();
  const viewportRef = useRef<HTMLDivElement>(null);
  const [address, setAddress] = useState(url);
  const [activeUrl, setActiveUrl] = useState(url);

  const syncBounds = useCallback(() => {
    if (!native || !viewportRef.current) return;
    const rect = measureViewport(viewportRef.current);
    void setEmbeddedBrowserBounds(rect, !document.hidden && rect.width > 1 && rect.height > 1).catch(() => undefined);
  }, [native]);

  useEffect(() => {
    const normalized = normalizeUrl(url);
    setAddress(normalized);
    setActiveUrl(normalized);
    if (!native || !viewportRef.current) return;
    const rect = measureViewport(viewportRef.current);
    void openEmbeddedBrowser(normalized, rect)
      .then((resolved) => {
        setAddress(resolved);
        setActiveUrl(resolved);
      })
      .catch((error: unknown) => toast.error(errorMessage(error)));
  }, [url, native]);

  useEffect(() => {
    if (!native) return;
    const el = viewportRef.current;
    if (!el) return;
    const observer = new ResizeObserver(syncBounds);
    observer.observe(el);
    window.addEventListener("resize", syncBounds);
    document.addEventListener("visibilitychange", syncBounds);
    const frame = requestAnimationFrame(syncBounds);
    return () => {
      cancelAnimationFrame(frame);
      observer.disconnect();
      window.removeEventListener("resize", syncBounds);
      document.removeEventListener("visibilitychange", syncBounds);
      void closeEmbeddedBrowser().catch(() => undefined);
    };
  }, [native, syncBounds]);

  const navigate = (raw: string) => {
    const target = normalizeUrl(raw);
    setAddress(target);
    setActiveUrl(target);
    if (!native) return;
    void navigateEmbeddedBrowser(target)
      .then((resolved) => {
        setAddress(resolved);
        setActiveUrl(resolved);
      })
      .catch((error: unknown) => toast.error(errorMessage(error)));
  };

  return (
    <>
      <DrawerHeader>
        <div className="flex shrink-0 items-center gap-0.5" data-no-drag>
          {native ? (
            <>
              <Button size="icon-sm" variant="ghost" aria-label="Back" onClick={() => void embeddedBrowserAction("back")}>
                <ArrowLeftIcon />
              </Button>
              <Button size="icon-sm" variant="ghost" aria-label="Forward" onClick={() => void embeddedBrowserAction("forward")}>
                <ArrowRightIcon />
              </Button>
              <Button size="icon-sm" variant="ghost" aria-label="Reload" onClick={() => void embeddedBrowserAction("reload")}>
                <RefreshCwIcon />
              </Button>
            </>
          ) : (
            <GlobeIcon className="ms-1 size-4 shrink-0 text-muted-foreground" />
          )}
        </div>
        <form
          data-no-drag
          className="min-w-0 flex-1"
          onSubmit={(event) => {
            event.preventDefault();
            navigate(address);
          }}
        >
          <input
            type="text"
            value={address}
            onChange={(event) => setAddress(event.target.value)}
            onFocus={(event) => event.currentTarget.select()}
            aria-label="URL"
            spellCheck={false}
            className="h-7 w-full rounded-md border border-border/70 bg-background/80 px-2 text-xs text-foreground outline-none focus-visible:border-ring focus-visible:ring-1 focus-visible:ring-ring"
          />
        </form>
        <div className="flex shrink-0 items-center gap-0.5" data-no-drag>
          <Tip label={t("open.browser")}>
            <Button
              size="icon-sm"
              variant="ghost"
              aria-label={t("open.browser")}
              onClick={() => window.open(activeUrl, "_blank", "noopener,noreferrer")}
            >
              <ExternalLinkIcon />
            </Button>
          </Tip>
          <Tip label={t("common.close")}>
            <Button size="icon-sm" variant="ghost" aria-label={t("common.close")} onClick={actions.closeDrawer}>
              <XIcon />
            </Button>
          </Tip>
        </div>
      </DrawerHeader>
      <div ref={viewportRef} className="relative min-h-0 flex-1 bg-background">
        {!native ? (
          <iframe src={activeUrl} title={activeUrl} className="block size-full border-0 bg-background" />
        ) : null}
      </div>
    </>
  );
}
