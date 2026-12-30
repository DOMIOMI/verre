import { useEffect, useRef, useState } from "react";
import { useT } from "~/i18n";
import { actions } from "~/state/store";
import { errorMessage } from "~/state/toast";
import { Button } from "../ui/button";
import { Spinner } from "../ui/primitives";

/** Reads tool bodies that were left out, once something that shows them is open. The items change in
 * the store, so each arrival asks for the next ones and this unmounts after the last. A failed read
 * is tried again when `state` changes. `quiet` while a running call's older body is on screen. */
export function ToolBodyLoader({ threadId, itemIds, state, quiet }: { threadId: string; itemIds: string[]; state?: unknown; quiet?: boolean }) {
  const t = useT();
  const key = itemIds.join("\n");
  const [attempt, setAttempt] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const failed = useRef(false);
  useEffect(() => {
    let current = true;
    failed.current = false;
    setError(null);
    actions.loadToolBodies(threadId, key.split("\n")).then(
      (changed) => {
        if (current && changed) setAttempt((value) => value + 1);
      },
      (reason: unknown) => {
        if (!current) return;
        failed.current = true;
        setError(errorMessage(reason));
      },
    );
    return () => {
      current = false;
    };
  }, [threadId, key, attempt]);
  useEffect(() => {
    if (failed.current) setAttempt((value) => value + 1);
  }, [state]);
  if (error === null) return quiet ? null : <Spinner className="my-1 size-3.5 text-muted-foreground" />;
  return (
    <div className="flex flex-wrap items-center gap-2 text-xs text-destructive-foreground">
      <span className="min-w-0 wrap-anywhere">{error}</span>
      <Button size="xs" variant="outline" onClick={() => setAttempt((value) => value + 1)}>
        {t("common.retry")}
      </Button>
    </div>
  );
}
