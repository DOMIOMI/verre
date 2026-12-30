import { HandIcon, ShieldOffIcon, TimerOffIcon, XIcon } from "lucide-react";
import type { ThreadSummary } from "~/api/types";
import { useT } from "~/i18n";
import { formatWait } from "~/lib/format";
import { actions, useStore } from "~/state/store";
import { Button } from "./ui/button";
import { Dialog, DialogDescription, DialogFooter, DialogPopup, DialogTitle, MenuGroupLabel, MenuRadioGroup, MenuRadioItem, MenuSeparator } from "./ui/overlay";

type Reply = "wait" | "deny" | "allow";

export function useCanAutoAllow(thread: ThreadSummary | undefined) {
  const supported = useStore((s) => !!s.agents.find((agent) => agent.id === thread?.agentId)?.capabilities.autoAllow);
  return supported && !!thread && !thread.archived && (thread.live || thread.resumable);
}

/** What happens to this thread's tool requests: they wait, are declined in time, or are allowed at once. */
export function ThreadToolRequestMenuItems({ thread }: { thread: ThreadSummary }) {
  const t = useT();
  const canDeny = useStore((s) => s.agents.find((agent) => agent.id === thread.agentId)?.capabilities.autoDeny);
  const canAllow = useCanAutoAllow(thread);
  const seconds = useStore((s) => s.settings?.autoDenySeconds ?? 120);
  if (!canDeny || thread.archived || (!thread.live && !thread.resumable)) return null;
  const current: Reply = thread.autoAllow ? "allow" : thread.autoDeny ? "deny" : "wait";
  const choose = (reply: Reply) => {
    if (reply === current) return;
    if (reply === "allow") actions.askAutoAllow(thread.id);
    else void actions.updateThread(thread.id, { autoDeny: reply === "deny", ...(canAllow ? { autoAllow: false } : {}) });
  };
  return (
    <>
      <MenuSeparator />
      <MenuGroupLabel>{t("thread.toolRequests")}</MenuGroupLabel>
      <MenuRadioGroup value={current} onValueChange={(value) => choose(value as Reply)}>
        <MenuRadioItem value="wait">
          <HandIcon />
          <span className="min-w-0 whitespace-normal leading-tight">{t("thread.toolRequestsWait")}</span>
        </MenuRadioItem>
        <MenuRadioItem value="deny">
          <TimerOffIcon />
          <span className="min-w-0 whitespace-normal leading-tight">{t("thread.autoDeny", { time: formatWait(seconds, t) })}</span>
        </MenuRadioItem>
        {canAllow ? (
          <MenuRadioItem value="allow">
            <ShieldOffIcon className="text-warning-foreground" />
            <span className="min-w-0 whitespace-normal leading-tight">{t("thread.autoAllow")}</span>
          </MenuRadioItem>
        ) : null}
      </MenuRadioGroup>
      <MenuSeparator />
    </>
  );
}

export function AutoAllowConfirm() {
  const t = useT();
  const threadId = useStore((s) => s.autoAllowPrompt);
  if (!threadId) return null;
  return (
    <Dialog open onOpenChange={(open) => !open && actions.answerAutoAllow(false)}>
      <DialogPopup className="max-w-md">
        <div className="flex flex-col gap-4 p-5">
          <div className="flex flex-col gap-1.5 pe-8">
            <DialogTitle>{t("autoAllow.title")}</DialogTitle>
            <DialogDescription>{t("autoAllow.body")}</DialogDescription>
            <DialogDescription>{t("autoAllow.exceptions")}</DialogDescription>
            <DialogDescription>{t("autoAllow.ends")}</DialogDescription>
          </div>
          <DialogFooter>
            <Button variant="ghost" onClick={() => actions.answerAutoAllow(false)}>
              {t("common.cancel")}
            </Button>
            <Button variant="destructive" onClick={() => actions.answerAutoAllow(true)}>
              {t("autoAllow.confirm")}
            </Button>
          </DialogFooter>
        </div>
      </DialogPopup>
    </Dialog>
  );
}

/** Stays under the composer while the thread allows by itself; a click turns it off. */
export function AutoAllowBadge({ thread }: { thread: ThreadSummary }) {
  const t = useT();
  if (!thread.autoAllow) return null;
  return (
    <button
      type="button"
      data-auto-allow
      aria-label={`${t("autoAllow.on")}. ${t("autoAllow.off")}`}
      title={t("autoAllow.off")}
      onClick={() => void actions.updateThread(thread.id, { autoAllow: false })}
      className="inline-flex h-6 min-w-0 cursor-pointer items-center gap-1.5 rounded-full border border-warning/40 bg-warning-surface/60 px-2 text-xs font-medium text-warning-foreground outline-none hover:bg-warning-surface focus-visible:ring-2 focus-visible:ring-ring"
    >
      <ShieldOffIcon className="size-3.5 shrink-0" />
      <span className="truncate">{t("autoAllow.on")}</span>
      <XIcon className="size-3 shrink-0" />
    </button>
  );
}
