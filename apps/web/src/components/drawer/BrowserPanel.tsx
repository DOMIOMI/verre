import { ArrowLeftIcon, ArrowRightIcon, ExternalLinkIcon, GlobeIcon, PictureInPicture2Icon, RefreshCwIcon, XIcon } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { useT } from "~/i18n";
import {
  type BrowserRect,
  canEmbedBrowser,
  closeEmbeddedBrowser,
  embeddedBrowserAction,
  navigateEmbeddedBrowser,
  openDockedBrowser,
  openFloatingBrowser,
  setDockedBrowserBounds,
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
  const vw = window.innerWidth || 1;
  const vh = window.innerHeight || 1;
  return {
    x: Math.max(0, Math.min(1, rect.left / vw)),
    y: Math.max(0, Math.min(1, rect.top / vh)),
    width: Math.max(0, Math.min(1, rect.width / vw)),
    height: Math.max(0, Math.min(1, rect.height / vh)),
  };
}

export function BrowserPanel({ url }: { url: string }) {
  const t = useT();
  const native = canEmbedBrowser();
  const viewportRef = useRef<HTMLDivElement>(null);
  const detachingRef = useRef(false);
  const [address, setAddress] = useState(url);
  const [activeUrl, setActiveUrl] = useState(url);

  const lastKeyRef = useRef("");
  const inFlightRef = useRef(false);
  const pendingRef = useRef(false);

  const syncBounds = useCallback(() => {
    if (!native || !viewportRef.current || detachingRef.current) return;
    const rect = measureViewport(viewportRef.current);
    const visible = !document.hidden && rect.width > 0.001 && rect.height > 0.001;
    const key = `${rect.x.toFixed(4)},${rect.y.toFixed(4)},${rect.width.toFixed(4)},${rect.height.toFixed(4)},${visible ? 1 : 0}`;
    if (key === lastKeyRef.current) return;
    if (inFlightRef.current) {
      pendingRef.current = true;
      return;
    }
    lastKeyRef.current = key;
    inFlightRef.current = true;
    void setDockedBrowserBounds(rect, visible)
      .catch(() => undefined)
      .finally(() => {
        inFlightRef.current = false;
        if (pendingRef.current) {
          pendingRef.current = false;
          syncBounds();
        }
      });
  }, [native]);

  useEffect(() => {
    const normalized = normalizeUrl(url);
    setAddress(normalized);
    setActiveUrl(normalized);
    if (!native) return;
    detachingRef.current = false;
    let cancelled = false;
    const frame = requestAnimationFrame(() => {
      if (cancelled || !viewportRef.current) return;
      const rect = measureViewport(viewportRef.current);
      lastKeyRef.current = `${rect.x.toFixed(4)},${rect.y.toFixed(4)},${rect.width.toFixed(4)},${rect.height.toFixed(4)},1`;
      void openDockedBrowser(normalized, rect)
        .then((resolved) => {
          if (cancelled) return;
          setAddress(resolved);
          setActiveUrl(resolved);
          requestAnimationFrame(syncBounds);
        })
        .catch((error: unknown) => {
          if (!cancelled) toast.error(errorMessage(error));
        });
    });
    return () => {
      cancelled = true;
      cancelAnimationFrame(frame);
    };
  }, [url, native, syncBounds]);

  useEffect(() => {
    if (!native) return;
    const el = viewportRef.current;
    if (!el) return;
    const observer = new ResizeObserver(syncBounds);
    observer.observe(el);
    observer.observe(document.documentElement);
    window.addEventListener("resize", syncBounds);
    document.addEventListener("visibilitychange", syncBounds);
    const interval = window.setInterval(syncBounds, 150);
    return () => {
      window.clearInterval(interval);
      observer.disconnect();
      window.removeEventListener("resize", syncBounds);
      document.removeEventListener("visibilitychange", syncBounds);
      lastKeyRef.current = "";
      if (!detachingRef.current) {
        void closeEmbeddedBrowser().catch(() => undefined);
      }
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

  const detachToFloating = () => {
    detachingRef.current = true;
    void openFloatingBrowser(activeUrl)
      .then(() => actions.closeDrawer())
      .catch((error: unknown) => {
        detachingRef.current = false;
        toast.error(errorMessage(error));
      });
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
          {native ? (
            <Tip label="Pop out floating window">
              <Button size="icon-sm" variant="ghost" aria-label="Pop out floating window" onClick={detachToFloating}>
                <PictureInPicture2Icon />
              </Button>
            </Tip>
          ) : null}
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
