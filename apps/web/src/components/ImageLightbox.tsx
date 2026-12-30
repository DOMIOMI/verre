import { Dialog as DialogPrimitive } from "@base-ui/react/dialog";
import { CheckIcon, CopyIcon, DownloadIcon, XIcon, ZoomInIcon, ZoomOutIcon } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { useT } from "~/i18n";
import { saveBlob } from "~/lib/download";
import { cn } from "~/lib/utils";
import { actions, useStore } from "~/state/store";
import { errorMessage, toast } from "~/state/toast";
import { Button } from "./ui/button";
import { Tip } from "./ui/overlay";

async function imageToPngBlob(src: string): Promise<Blob> {
  const response = await fetch(src);
  const raw = await response.blob();
  if (raw.type === "image/png") return raw;
  const bitmap = await createImageBitmap(raw);
  try {
    const canvas = document.createElement("canvas");
    canvas.width = bitmap.width;
    canvas.height = bitmap.height;
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("Canvas unavailable");
    ctx.drawImage(bitmap, 0, 0);
    return await new Promise<Blob>((resolve, reject) => {
      canvas.toBlob((blob) => (blob ? resolve(blob) : reject(new Error("Encode failed"))), "image/png");
    });
  } finally {
    bitmap.close();
  }
}

const IMAGE_MIME_EXT: Record<string, string> = {
  "image/png": "png",
  "image/jpeg": "jpg",
  "image/jpg": "jpg",
  "image/webp": "webp",
  "image/gif": "gif",
  "image/avif": "avif",
  "image/bmp": "bmp",
  "image/svg+xml": "svg",
  "image/x-icon": "ico",
  "image/vnd.microsoft.icon": "ico",
};

function imageExtension(mime: string) {
  const normalized = mime.split(";", 1)[0]?.trim().toLowerCase() ?? "";
  return IMAGE_MIME_EXT[normalized] ?? "png";
}

export function ImageLightbox() {
  const t = useT();
  const lightbox = useStore((s) => s.lightbox);
  const [zoomed, setZoomed] = useState(false);
  const [copied, setCopied] = useState(false);
  const frameRef = useRef<HTMLDivElement>(null);
  const dragRef = useRef<{ x: number; y: number; left: number; top: number; moved: boolean } | null>(null);

  useEffect(() => {
    setZoomed(false);
    setCopied(false);
  }, [lightbox?.src]);

  /** Switches between fitted and actual size, keeping the point `at` (0 to 1 each way) in the middle. */
  const zoom = (at: { x: number; y: number }) => {
    flushSync(() => setZoomed((value) => !value));
    const frame = frameRef.current;
    const image = frame?.querySelector("img");
    if (!frame || !image) return;
    const outer = frame.getBoundingClientRect();
    const inner = image.getBoundingClientRect();
    frame.scrollBy(inner.left + inner.width * at.x - outer.left - outer.width / 2, inner.top + inner.height * at.y - outer.top - outer.height / 2);
  };

  const copyImage = async () => {
    if (!lightbox) return;
    if (typeof ClipboardItem === "undefined" || !navigator.clipboard?.write) {
      toast.info(t("image.copyUnsupported"));
      return;
    }
    try {
      const png = await imageToPngBlob(lightbox.src);
      await navigator.clipboard.write([new ClipboardItem({ "image/png": png })]);
      setCopied(true);
      setTimeout(() => setCopied(false), 1200);
    } catch {
      toast.error(t("image.copyFailed"));
    }
  };

  const downloadImage = async () => {
    if (!lightbox) return;
    try {
      const response = await fetch(lightbox.src);
      if (!response.ok) throw new Error("HTTP " + response.status);
      const blob = await response.blob();
      if (!blob.type.startsWith("image/")) throw new Error("Not an image");
      const ext = imageExtension(blob.type);
      const name = lightbox.filename || "image";
      await saveBlob(/\.(png|jpe?g|webp|gif|avif|bmp|ico|svg)$/i.test(name) ? name : `${name}.${ext}`, blob);
    } catch (error) {
      toast.error(errorMessage(error));
    }
  };

  return (
    <DialogPrimitive.Root open={!!lightbox} onOpenChange={(open) => !open && actions.closeLightbox()}>
      <DialogPrimitive.Portal>
        <DialogPrimitive.Backdrop className="fixed inset-0 z-[100] bg-black/80 backdrop-blur-xs transition-opacity duration-150 data-ending-style:opacity-0 data-starting-style:opacity-0" />
        <DialogPrimitive.Popup className="fixed inset-0 z-[101] flex flex-col outline-none transition-opacity duration-150 data-ending-style:opacity-0 data-starting-style:opacity-0">
          <DialogPrimitive.Title className="sr-only">{lightbox?.alt || t("item.image")}</DialogPrimitive.Title>
          <div className="pointer-events-none fixed top-[max(0.75rem,env(safe-area-inset-top))] right-3 z-10 flex items-center gap-1">
            <div className="pointer-events-auto flex items-center gap-0.5 rounded-xl border border-white/15 bg-black/70 p-1 text-white shadow-lg backdrop-blur-md">
              <Tip label={zoomed ? t("image.fit") : t("image.actualSize")}>
                <Button
                  size="icon-sm"
                  variant="ghost"
                  className="text-white/85 hover:bg-white/15 hover:text-white"
                  aria-label={zoomed ? t("image.fit") : t("image.actualSize")}
                  onClick={() => zoom({ x: 0.5, y: 0.5 })}
                >
                  {zoomed ? <ZoomOutIcon /> : <ZoomInIcon />}
                </Button>
              </Tip>
              <Tip label={copied ? t("common.copied") : t("image.copy")}>
                <Button
                  size="icon-sm"
                  variant="ghost"
                  className="text-white/85 hover:bg-white/15 hover:text-white"
                  aria-label={t("image.copy")}
                  onClick={() => void copyImage()}
                >
                  {copied ? <CheckIcon /> : <CopyIcon />}
                </Button>
              </Tip>
              <Tip label={t("image.download")}>
                <Button
                  size="icon-sm"
                  variant="ghost"
                  className="text-white/85 hover:bg-white/15 hover:text-white"
                  aria-label={t("image.download")}
                  onClick={() => void downloadImage()}
                >
                  <DownloadIcon />
                </Button>
              </Tip>
              <Tip label={t("common.close")}>
                <Button
                  size="icon-sm"
                  variant="ghost"
                  className="text-white/85 hover:bg-white/15 hover:text-white"
                  aria-label={t("common.close")}
                  onClick={actions.closeLightbox}
                >
                  <XIcon />
                </Button>
              </Tip>
            </div>
          </div>
          <div
            ref={frameRef}
            className="flex min-h-0 flex-1 overflow-auto p-6 sm:p-10"
            onClick={(event) => {
              if (event.target === event.currentTarget) actions.closeLightbox();
            }}
          >
            {lightbox ? (
              <img
                src={lightbox.src}
                alt={lightbox.alt || t("item.image")}
                draggable={false}
                onClick={(event) => {
                  if (dragRef.current?.moved) return;
                  const box = event.currentTarget.getBoundingClientRect();
                  zoom({ x: (event.clientX - box.left) / box.width, y: (event.clientY - box.top) / box.height });
                }}
                onPointerDown={(event) => {
                  dragRef.current = null;
                  const frame = frameRef.current;
                  if (!zoomed || !frame || event.button || event.pointerType !== "mouse") return;
                  event.currentTarget.setPointerCapture(event.pointerId);
                  dragRef.current = { x: event.clientX, y: event.clientY, left: frame.scrollLeft, top: frame.scrollTop, moved: false };
                }}
                onPointerMove={(event) => {
                  const drag = dragRef.current;
                  if (!drag || !event.buttons) return;
                  const [x, y] = [event.clientX - drag.x, event.clientY - drag.y];
                  drag.moved ||= Math.hypot(x, y) > 4;
                  if (drag.moved) frameRef.current?.scrollTo(drag.left - x, drag.top - y);
                }}
                className={cn(
                  "m-auto shrink-0 rounded-lg bg-background/5 shadow-2xl select-none",
                  zoomed ? "max-w-none cursor-zoom-out active:cursor-grabbing" : "max-h-[86vh] max-w-[92vw] cursor-zoom-in object-contain",
                )}
              />
            ) : null}
          </div>
        </DialogPrimitive.Popup>
      </DialogPrimitive.Portal>
    </DialogPrimitive.Root>
  );
}
