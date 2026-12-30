import { DownloadIcon, MicIcon, RotateCcwIcon, SettingsIcon, SquareIcon, Undo2Icon, XIcon } from "lucide-react";
import { type Ref, useCallback, useEffect, useImperativeHandle, useRef, useState } from "react";
import { client } from "~/api/client";
import type { VoiceModelInfo } from "~/api/types";
import { type Translate, useT } from "~/i18n";
import { type RecordingSession, startRecording, stitchTranscript } from "~/lib/audioRecorder";
import { binding, formatShortcut, matchesCommand, releasesShortcut, useBinding } from "~/lib/keyboard";
import { cn, copyText, isMac, overlayOpen } from "~/lib/utils";
import { actions, useRemoteDevice, useStore } from "~/state/store";
import { errorMessage, toast } from "~/state/toast";
import { Button } from "../ui/button";
import { Popover, PopoverPopup, PopoverTrigger, Tip } from "../ui/overlay";
import { Spinner } from "../ui/primitives";
import { composerControlClass } from "./OptionPicker";

export interface TranscriptSpan {
  start: number;
  text: string;
}

export function formatVoiceSize(bytes: number) {
  if (bytes > 0 && bytes < 1024 * 1024) return `${Math.max(1, Math.round(bytes / 1024))} KB`;
  const mb = bytes / (1024 * 1024);
  if (mb >= 1000) return `${(mb / 1024).toFixed(1)} GB`;
  return `${Math.max(1, Math.round(mb))} MB`;
}

const KNOWN_MODELS = ["qwen3-asr-1.7b", "qwen3-asr", "funasr-nano", "sense-voice"] as const;
type KnownModel = (typeof KNOWN_MODELS)[number];

function known(id: string): id is KnownModel {
  return (KNOWN_MODELS as readonly string[]).includes(id);
}

export function voiceModelLabel(t: Translate, model: Pick<VoiceModelInfo, "id" | "name">) {
  return known(model.id) ? t(`voice.model.${model.id}`) : model.name;
}

export function voiceModelDescription(t: Translate, model: Pick<VoiceModelInfo, "id" | "description">) {
  return known(model.id) ? t(`voice.model.${model.id}.desc`) : model.description;
}

export function voiceProgressLabel(t: Translate, stage: string | undefined) {
  if (stage === "moving") return t("voice.moving");
  return t(stage?.startsWith("extracting") ? "voice.extracting" : "voice.downloading");
}

const HOLD_MS = 300;
const RETRY_MS = 1_000;

interface Clip {
  base64: string;
  overlapped: boolean;
}

/** Speech that could not be transcribed, kept with what was typed of its recording. */
interface KeptSpeech {
  clips: Clip[];
  error: string;
  raw: string;
  span: TranscriptSpan | null;
}

/** By draft, so switching threads does not lose it. */
const keptSpeech = new Map<string, KeptSpeech>();

export interface VoiceHandle {
  /** Whether spoken words are still on their way to the draft. */
  busy: () => boolean;
  /** Ends the recording and resolves once its text is in the draft, or to false when it is not. */
  finish: () => Promise<boolean>;
}

function formatClock(seconds: number) {
  const mins = Math.floor(seconds / 60);
  const secs = seconds % 60;
  return `${mins}:${String(secs).padStart(2, "0")}`;
}

export function VoiceButton({
  ref,
  draftKey,
  disabled,
  contextTerms,
  onTranscript,
  onBusy,
}: {
  ref?: Ref<VoiceHandle>;
  draftKey: string;
  disabled?: boolean;
  contextTerms?: string[];
  onTranscript: (text: string, previous?: TranscriptSpan) => TranscriptSpan | null;
  onBusy?: (busy: boolean) => void;
}) {
  const t = useT();
  const shortcutLabel = formatShortcut(useBinding("voiceHold"));
  const voice = useStore((s) => s.voice);
  const progress = useStore((s) => s.voiceProgress);
  const remoteDevice = useRemoteDevice();
  const [phase, setPhase] = useState<"idle" | "starting" | "recording" | "transcribing">("idle");
  const [kept, setKept] = useState(() => keptSpeech.get(draftKey) ?? null);
  const [polished, setPolished] = useState<{ raw: string; span: TranscriptSpan } | null>(null);
  const [elapsed, setElapsed] = useState(0);
  const [level, setLevel] = useState(0);
  const [inFlight, setInFlight] = useState(0);
  const [setupOpen, setSetupOpen] = useState(false);
  const [cleaning, setCleaning] = useState(false);
  const recorderRef = useRef<RecordingSession | null>(null);
  const requestRef = useRef<AbortController | null>(null);
  const timerRef = useRef<ReturnType<typeof setInterval> | null>(null);
  const sessionIdRef = useRef(0);
  const queueRef = useRef<Promise<void>>(Promise.resolve());
  const emittedAnyRef = useRef(false);
  const insertedAnyRef = useRef(false);
  const mountedRef = useRef(true);
  const finishedRef = useRef<Promise<boolean>>(Promise.resolve(true));
  const sessionRawRef = useRef("");
  const sessionSpanRef = useRef<TranscriptSpan | null>(null);
  const skipCleanupRef = useRef<(() => void) | null>(null);
  const pressedAtRef = useRef(0);
  const holdRef = useRef<{ startedAt: number; pointerId: number | null; shortcut: string } | null>(null);
  const contextTermsRef = useRef(contextTerms);
  contextTermsRef.current = contextTerms;

  const stopTimer = useCallback(() => {
    if (timerRef.current) {
      clearInterval(timerRef.current);
      timerRef.current = null;
    }
  }, []);

  const releaseRecording = useCallback(() => {
    holdRef.current = null;
    sessionIdRef.current += 1;
    skipCleanupRef.current?.();
    requestRef.current?.abort();
    requestRef.current = null;
    stopTimer();
    recorderRef.current?.cancel();
    recorderRef.current = null;
  }, [stopTimer]);

  const keep = useCallback(
    (speech: KeptSpeech | null) => {
      if (speech) keptSpeech.set(draftKey, speech);
      else keptSpeech.delete(draftKey);
      setKept(speech);
    },
    [draftKey],
  );

  const cancel = useCallback(() => {
    releaseRecording();
    setPhase("idle");
    setElapsed(0);
    setLevel(0);
    setInFlight(0);
  }, [releaseRecording]);

  const cleanUpUtterance = useCallback(
    async (sessionId: number, rawText: string) => {
      setCleaning(true);
      const controller = new AbortController();
      try {
        const skipped = new Promise<null>((resolve) => {
          skipCleanupRef.current = () => {
            controller.abort();
            resolve(null);
          };
        });
        let timedOut = false;
        const timeout = new Promise<null>((resolve) => {
          const id = setTimeout(() => {
            timedOut = true;
            controller.abort();
            resolve(null);
          }, 18_000);
          controller.signal.addEventListener("abort", () => clearTimeout(id), { once: true });
        });
        const terms = contextTermsRef.current;
        const request = client()
          .request(
            "voice.cleanup",
            terms && terms.length > 0 ? { text: rawText, contextTerms: terms } : { text: rawText },
            { signal: controller.signal },
          )
          .catch((error: unknown) => {
            if (controller.signal.aborted) return null;
            throw error;
          });
        const result = await Promise.race([request, skipped, timeout]);
        if (timedOut && sessionIdRef.current === sessionId) {
          toast.info(t("voice.cleanupKeptOriginal"));
          return;
        }
        if (!result || sessionIdRef.current !== sessionId) return;
        if (result.fallbackReason) {
          toast.info(t("voice.cleanupKeptOriginal"));
          return;
        }
        const text = result.text.trim();
        const span = sessionSpanRef.current;
        if (result.changed && text && span) {
          const updated = onTranscript(text, span);
          if (updated) {
            sessionSpanRef.current = updated;
            setPolished({ raw: rawText, span: updated });
            toast.info(t("voice.polished"));
          }
        }
      } catch (error) {
        if (sessionIdRef.current === sessionId && !controller.signal.aborted) {
          toast.error(errorMessage(error));
        }
      } finally {
        skipCleanupRef.current = null;
        setCleaning(false);
      }
    },
    [onTranscript, t],
  );

  const transcribe = useCallback(async (base64: string) => {
    const terms = contextTermsRef.current;
    const request = () =>
      client().request("voice.transcribe", terms && terms.length > 0 ? { audioBase64: base64, contextTerms: terms } : { audioBase64: base64 });
    try {
      return await request();
    } catch {
      await new Promise((resolve) => setTimeout(resolve, RETRY_MS));
      return request();
    }
  }, []);

  const insertPiece = useCallback(
    (piece: string, overlapped: boolean) => {
      insertedAnyRef.current = true;
      const nextRaw = stitchTranscript(sessionRawRef.current, piece, overlapped);
      const updated = onTranscript(nextRaw, sessionSpanRef.current ?? undefined);
      if (updated || !sessionSpanRef.current) {
        sessionRawRef.current = nextRaw;
        sessionSpanRef.current = updated;
      } else {
        // The user rewrote what was typed before; append only the newly recognised piece.
        sessionRawRef.current = piece;
        sessionSpanRef.current = onTranscript(piece);
      }
    },
    [onTranscript],
  );

  /** Segments go out one at a time. After a failure the rest are kept with it, in order. */
  const enqueueSegment = useCallback(
    (sessionId: number, clip: Clip) => {
      setInFlight((count) => count + 1);
      const task = queueRef.current.then(async () => {
        if (sessionIdRef.current !== sessionId) return;
        const failed = keptSpeech.get(draftKey);
        const hold = (error: string) =>
          keep({ clips: [...(failed?.clips ?? []), clip], error, raw: sessionRawRef.current, span: sessionSpanRef.current });
        try {
          if (failed) {
            hold(failed.error);
            return;
          }
          const piece = (await transcribe(clip.base64)).text.trim();
          if (sessionIdRef.current === sessionId && piece) insertPiece(piece, clip.overlapped);
        } catch (error) {
          if (sessionIdRef.current === sessionId) hold(errorMessage(error));
        } finally {
          if (sessionIdRef.current === sessionId) setInFlight((count) => Math.max(0, count - 1));
        }
      });
      queueRef.current = task;
      return task;
    },
    [draftKey, insertPiece, keep, transcribe],
  );

  /** Waits for every segment, then polishes the whole. Resolves to whether all of it was typed. */
  const settle = useCallback(
    async (sessionId: number) => {
      await queueRef.current;
      const current = () => sessionIdRef.current === sessionId;
      if (!current()) return false;
      const complete = !keptSpeech.has(draftKey);
      const fullRaw = sessionRawRef.current.trim();
      if (complete && fullRaw && useStore.getState().voice?.cleanup) await cleanUpUtterance(sessionId, fullRaw);
      if (!current()) return false;
      setPhase("idle");
      setElapsed(0);
      setInFlight(0);
      return complete;
    },
    [cleanUpUtterance, draftKey],
  );

  const stopAndTranscribe = useCallback(() => {
    const active = recorderRef.current;
    if (!active) return finishedRef.current;
    const sessionId = sessionIdRef.current;
    recorderRef.current = null;
    holdRef.current = null;
    stopTimer();
    setPhase("transcribing");
    setLevel(0);
    const run = async () => {
      try {
        const recording = await active.stop();
        if (sessionIdRef.current !== sessionId) return false;
        if (!recording.complete) toast.info(t("voice.cutShort"));
        // Keep voiced trailing fragments after an earlier cut; only apply the 250ms minimum to whole clips.
        if (recording.base64 && (emittedAnyRef.current || recording.durationMs >= 250)) {
          void enqueueSegment(sessionId, { base64: recording.base64, overlapped: recording.overlapped });
        }
        const complete = await settle(sessionId);
        if (complete && !insertedAnyRef.current) {
          toast.info(t(recording.capturedMs === 0 ? "voice.noAudio" : recording.heardSpeech ? "voice.empty" : "voice.silent"));
        }
        return complete;
      } catch (error) {
        if (sessionIdRef.current === sessionId) {
          toast.error(errorMessage(error));
          setPhase("idle");
        }
        return false;
      }
    };
    finishedRef.current = run();
    return finishedRef.current;
  }, [enqueueSegment, settle, stopTimer, t]);

  const retryKept = useCallback(() => {
    const speech = keptSpeech.get(draftKey);
    if (!speech || phase !== "idle") return;
    const sessionId = sessionIdRef.current + 1;
    sessionIdRef.current = sessionId;
    sessionRawRef.current = speech.raw;
    sessionSpanRef.current = speech.span;
    queueRef.current = Promise.resolve();
    keep(null);
    setInFlight(0);
    setPhase("transcribing");
    for (const clip of speech.clips) void enqueueSegment(sessionId, clip);
    finishedRef.current = settle(sessionId);
  }, [draftKey, enqueueSegment, keep, phase, settle]);

  const busy = phase === "recording" || phase === "transcribing";
  useImperativeHandle(ref, () => ({ busy: () => busy, finish: stopAndTranscribe }), [busy, stopAndTranscribe]);
  const onBusyRef = useRef(onBusy);
  onBusyRef.current = onBusy;
  useEffect(() => onBusyRef.current?.(busy), [busy]);

  const drafted = useStore((s) => !!s.drafts[draftKey]?.text);
  useEffect(() => {
    if (!drafted) setPolished(null);
  }, [drafted]);
  const undoPolish = () => {
    if (!polished) return;
    setPolished(null);
    if (onTranscript(polished.raw, polished.span)) return;
    toast.info(t("voice.originalMoved"), { label: t("common.copy"), onClick: () => void copyText(polished.raw) });
  };

  const begin = useCallback(async () => {
    if (disabled || phase !== "idle" || requestRef.current || keptSpeech.has(draftKey)) return;
    setPolished(null);
    const sessionId = sessionIdRef.current + 1;
    sessionIdRef.current = sessionId;
    emittedAnyRef.current = false;
    insertedAnyRef.current = false;
    sessionRawRef.current = "";
    sessionSpanRef.current = null;
    queueRef.current = Promise.resolve();
    setInFlight(0);

    if (voice?.mode === "local" || (voice?.cleanup && voice.cleanupProvider === "local")) {
      const terms = contextTermsRef.current;
      void client()
        .request("voice.warmup", terms && terms.length > 0 ? { contextTerms: terms } : {})
        .catch(() => undefined);
    }

    const request = new AbortController();
    requestRef.current = request;
    setPhase("starting");
    try {
      const session = await startRecording(request.signal, setLevel, (segment) => {
        if (segment.base64 && segment.durationMs >= 250) {
          emittedAnyRef.current = true;
          void enqueueSegment(sessionId, { base64: segment.base64, overlapped: segment.overlapped });
        }
      });
      if (request.signal.aborted || sessionIdRef.current !== sessionId) {
        session.cancel();
        return;
      }
      recorderRef.current = session;
      setElapsed(0);
      setPhase("recording");
      const started = Date.now();
      timerRef.current = setInterval(() => {
        setElapsed(Math.floor((Date.now() - started) / 1000));
      }, 250);
    } catch (error) {
      if (!request.signal.aborted && sessionIdRef.current === sessionId) {
        holdRef.current = null;
        setPhase("idle");
        toast.error(
          error instanceof DOMException && error.name === "TimeoutError"
            ? t("voice.noAudio")
            : error instanceof Error
              ? error.message
              : t("voice.micDenied"),
        );
      }
    } finally {
      if (requestRef.current === request) requestRef.current = null;
    }
  }, [disabled, draftKey, enqueueSegment, phase, t, voice?.mode]);

  // Leaving the thread ends the recording but not its text, which still goes to this draft.
  const leaveRef = useRef(() => undefined as void);
  leaveRef.current = () => {
    if (recorderRef.current) void stopAndTranscribe();
    else if (phase === "starting") releaseRecording();
  };
  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      // React's development mode unmounts and mounts again at once.
      queueMicrotask(() => {
        if (!mountedRef.current) leaveRef.current();
      });
    };
  }, []);

  useEffect(() => {
    if (phase === "idle") return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      if (cleaning) skipCleanupRef.current?.();
      else cancel();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [phase, cleaning, cancel]);

  // Tap to start or stop; hold for at least HOLD_MS and release to transcribe.
  const press = (pointerId: number | null) => {
    const hold = holdRef.current;
    // A new primary pointer means the previous one ended, even if its release never arrived.
    const held = hold !== null && (pointerId === null || hold.pointerId === null);
    if (phase === "recording") {
      if (!held) void stopAndTranscribe();
      return;
    }
    if (phase === "starting") {
      // The second press of a double click must not undo the first.
      if (!held && performance.now() - pressedAtRef.current >= HOLD_MS) cancel();
      return;
    }
    if (phase !== "idle" || requestRef.current || disabled || !voice?.ready || keptSpeech.has(draftKey)) return;
    pressedAtRef.current = performance.now();
    holdRef.current = { startedAt: pressedAtRef.current, pointerId, shortcut: binding("voiceHold") };
    void begin();
  };
  const release = (interrupted = false) => {
    const hold = holdRef.current;
    if (!hold) return;
    holdRef.current = null;
    const held = performance.now() - hold.startedAt >= HOLD_MS;
    if (!held && (!interrupted || hold.pointerId !== null)) return;
    if (recorderRef.current) void stopAndTranscribe();
    else cancel();
  };
  const pressRef = useRef(press);
  const releaseRef = useRef(release);
  useEffect(() => {
    pressRef.current = press;
    releaseRef.current = release;
  });

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229 || event.defaultPrevented || !matchesCommand(event, "voiceHold")) return;
      event.preventDefault();
      if (!event.repeat && !overlayOpen()) pressRef.current(null);
    };
    const onKeyUp = (event: KeyboardEvent) => {
      const hold = holdRef.current;
      if (hold?.pointerId === null && releasesShortcut(event, hold.shortcut)) releaseRef.current();
    };
    const onPointerUp = (event: PointerEvent) => {
      if (holdRef.current?.pointerId === event.pointerId) releaseRef.current();
    };
    const onPointerCancel = (event: PointerEvent) => {
      if (holdRef.current?.pointerId === event.pointerId) releaseRef.current(true);
    };
    const onBlur = () => releaseRef.current(true);
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("keyup", onKeyUp, true);
    window.addEventListener("pointerup", onPointerUp, true);
    window.addEventListener("pointercancel", onPointerCancel, true);
    window.addEventListener("blur", onBlur);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("keyup", onKeyUp, true);
      window.removeEventListener("pointerup", onPointerUp, true);
      window.removeEventListener("pointercancel", onPointerCancel, true);
      window.removeEventListener("blur", onBlur);
    };
  }, []);

  const installing = !!voice?.installing || (!!progress && !progress.done);
  const ready = !!voice?.ready;
  const activeModel = voice?.models?.find((model) => model.id === voice.activeModelId);
  const percent = progress && progress.totalBytes > 0 ? Math.min(100, Math.round((progress.downloadedBytes / progress.totalBytes) * 100)) : 0;
  // Voice is set up on the computer running Verre, so elsewhere the button waits until it works.
  const installable = !remoteDevice && voice?.supported !== false;
  if (phase === "idle" && !kept && !ready && !installing && !installable) return null;

  const recording =
    phase === "recording" ? (
      <div className="inline-flex h-7 shrink-0 items-center gap-1 rounded-full border border-destructive/35 bg-destructive/10 ps-2 pe-1 text-xs tabular-nums text-destructive-foreground">
        <span
          className="size-2 shrink-0 rounded-full bg-destructive transition-transform"
          style={{ transform: `scale(${0.85 + level * 0.55})` }}
        />
        <span className="min-w-7 text-center">{formatClock(elapsed)}</span>
        {inFlight > 0 ? <Spinner className="size-3 text-destructive-foreground/75" /> : null}
        <Tip label={t("voice.finish")}>
          <button
            type="button"
            aria-label={t("voice.finish")}
            onClick={() => void stopAndTranscribe()}
            className="inline-flex size-5 cursor-pointer items-center justify-center rounded-full bg-destructive text-white hover:bg-destructive/90"
          >
            <SquareIcon className="size-2.5 fill-current" />
          </button>
        </Tip>
        <Tip label={t("common.cancel")}>
          <button
            type="button"
            aria-label={t("common.cancel")}
            onClick={cancel}
            className="inline-flex size-5 cursor-pointer items-center justify-center rounded-full text-muted-foreground hover:bg-accent hover:text-foreground"
          >
            <XIcon className="size-3" />
          </button>
        </Tip>
      </div>
    ) : phase === "transcribing" ? (
      <span className="inline-flex h-7 shrink-0 items-center gap-1.5 rounded-md px-2 text-xs text-muted-foreground">
        <Spinner className="size-3.5" />
        <span className="max-sm:hidden">{t(cleaning ? "voice.cleaning" : "voice.transcribing")}</span>
        <Tip label={t("common.cancel")}>
          <button
            type="button"
            aria-label={t("common.cancel")}
            onClick={() => (cleaning ? skipCleanupRef.current?.() : cancel())}
            className="inline-flex size-5 cursor-pointer items-center justify-center rounded-full hover:bg-accent hover:text-foreground"
          >
            <XIcon className="size-3" />
          </button>
        </Tip>
      </span>
    ) : kept ? (
      <span role="status" title={kept.error} className="inline-flex h-7 shrink-0 items-center gap-1 rounded-md px-2 text-xs text-destructive-foreground">
        <span className="max-sm:hidden">{t("voice.notTranscribed")}</span>
        <Tip label={t("common.retry")}>
          <button type="button" aria-label={t("common.retry")} onClick={retryKept} className="inline-flex size-5 cursor-pointer items-center justify-center rounded-full hover:bg-accent">
            <RotateCcwIcon className="size-3" />
          </button>
        </Tip>
        <Tip label={t("voice.discard")}>
          <button type="button" aria-label={t("voice.discard")} onClick={() => keep(null)} className="inline-flex size-5 cursor-pointer items-center justify-center rounded-full text-muted-foreground hover:bg-accent hover:text-foreground">
            <XIcon className="size-3" />
          </button>
        </Tip>
      </span>
    ) : null;

  if (ready || phase !== "idle" || kept) {
    const label = t(phase === "starting" ? "common.cancel" : "voice.dictate");
    // The button stays mounted while recording: iOS sends a touch's pointerup to the element it
    // started on, so unmounting it under the finger would lose the release.
    return (
      <>
        {recording}
        {polished && !recording ? (
          <Tip label={t("voice.undoPolishHint")}>
            <button type="button" onClick={undoPolish} className={cn(composerControlClass, "gap-1 px-1.5 text-xs")}>
              <Undo2Icon className="size-3.5" />
              <span className="max-sm:hidden">{t("voice.undoPolish")}</span>
            </button>
          </Tip>
        ) : null}
        <Tip label={shortcutLabel && phase !== "starting" ? `${label} · ${shortcutLabel}` : label}>
          <button
            type="button"
            hidden={recording !== null}
            disabled={disabled && phase === "idle"}
            aria-label={label}
            onPointerDown={(event) => {
              if (event.button !== 0 || !event.isPrimary) return;
              event.preventDefault();
              pressRef.current(event.pointerId);
            }}
            onClick={(event) => {
              if (event.detail !== 0) return;
              if (phase === "starting") cancel();
              else void begin();
            }}
            onContextMenu={(event) => event.preventDefault()}
            className={cn(composerControlClass, "touch-none px-1.5 select-none")}
          >
            {phase === "starting" ? <Spinner className="size-3.5" /> : <MicIcon />}
          </button>
        </Tip>
      </>
    );
  }

  return (
    <Popover
      open={setupOpen}
      onOpenChange={(next) => {
        setSetupOpen(next);
        if (next) void actions.refreshVoice();
      }}
    >
      <Tip label={installing ? `${t("voice.installing")} ${percent}%` : t("voice.dictate")}>
        <PopoverTrigger disabled={disabled} className={cn(composerControlClass, "px-1.5")} aria-label={t("voice.dictate")}>
          {installing ? <Spinner className="size-3.5" /> : <MicIcon />}
        </PopoverTrigger>
      </Tip>
      <PopoverPopup side="top" align="end" className="w-72 p-3">
        <div className="flex flex-col gap-2.5">
          <div className="flex items-center justify-between gap-2">
            <span className="text-sm font-medium text-foreground">{t("voice.title")}</span>
            {voice?.downloadBytes ? (
              <span className="text-xs tabular-nums text-muted-foreground">{formatVoiceSize(voice.downloadBytes)}</span>
            ) : null}
          </div>
          <div className="text-xs text-muted-foreground">{activeModel ? voiceModelLabel(t, activeModel) : (voice?.modelName ?? "")}</div>
          {installing ? (
            <div className="flex flex-col gap-1.5">
              <div className="h-1.5 w-full overflow-hidden rounded-full bg-muted">
                <div className="h-full bg-primary transition-[width]" style={{ width: `${percent}%` }} />
              </div>
              <div className="flex items-center justify-between text-[11px] tabular-nums text-muted-foreground">
                <span>{voiceProgressLabel(t, progress?.stage)}</span>
                <span>{percent}%</span>
              </div>
            </div>
          ) : (
            <div className="flex items-center gap-2">
              {!remoteDevice && voice?.supported !== false ? (
                <Button
                  size="sm"
                  className="flex-1"
                  onClick={() => {
                    void actions.installVoice(voice?.activeModelId).then((ok) => {
                      if (ok) setSetupOpen(false);
                    });
                  }}
                >
                  <DownloadIcon />
                  {t("voice.download")}
                </Button>
              ) : null}
              <Button
                size="sm"
                variant="outline"
                onClick={() => {
                  setSetupOpen(false);
                  actions.navigate({ view: "settings", section: "voice" });
                }}
              >
                <SettingsIcon />
                {t("sidebar.settings")}
              </Button>
            </div>
          )}
          <div className="text-[11px] text-muted-foreground/80">
            {t("voice.osTip", { key: isMac ? "Fn Fn" : "Win + H" })}
          </div>
        </div>
      </PopoverPopup>
    </Popover>
  );
}
