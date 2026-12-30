import { PanelRightCloseIcon } from "lucide-react";
import type * as React from "react";
import { useT } from "~/i18n";
import { cn } from "~/lib/utils";
import { actions } from "~/state/store";
import { useHeaderChromeClass, useWindowDragProps } from "../WindowChrome";
import { Button } from "../ui/button";
import { Tip } from "../ui/overlay";

/** Top bar of a right drawer. It shares the window's title strip, so it keeps clear of the window's
 * own buttons and moves the window from its empty parts. It is also a size container whose width
 * excludes the room kept for those buttons: children use `@max-[…]` variants to give way in a
 * narrow drawer instead of running under them. */
export function DrawerHeader({ className, children }: { className?: string; children: React.ReactNode }) {
  const drag = useWindowDragProps();
  const chromeClass = useHeaderChromeClass("drawer");
  return (
    <div {...drag} className={cn("@container flex h-(--workspace-topbar-height) shrink-0 items-center gap-2 border-b ps-4 pe-2", className, chromeClass)}>
      {children}
    </div>
  );
}

export function DrawerCloseButton() {
  const t = useT();
  return (
    <Tip label={t("drawer.collapse")}>
      <Button size="icon-sm" variant="ghost" aria-label={t("drawer.collapse")} onClick={actions.closeDrawer}>
        <PanelRightCloseIcon />
      </Button>
    </Tip>
  );
}
