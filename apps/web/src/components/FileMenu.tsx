import { CodeIcon, CopyIcon, ExternalLinkIcon, EyeIcon, FolderOpenIcon } from "lucide-react";
import { type MouseEvent, type ReactElement, type ReactNode, use } from "react";
import { useT } from "~/i18n";
import { isAbsolutePath, OPEN_TARGET, type OpenWith, openChoices, openLabel, openOnClick, resolveHome, within } from "~/lib/openWith";
import { copyText } from "~/lib/utils";
import { actions, useIsLocalDesktop, useStore } from "~/state/store";
import { toast } from "~/state/toast";
import { DocumentContext, ThreadIdContext, useThreadCwd } from "./chat/threadContext";
import { ContextMenu, MenuItem, MenuSeparator } from "./ui/overlay";

const ICONS: Record<OpenWith, ReactNode> = {
  preview: <EyeIcon />,
  default: <ExternalLinkIcon />,
  editor: <CodeIcon />,
  reveal: <FolderOpenIcon />,
  copy: <CopyIcon />,
};

export interface NamedFile {
  path: string;
  line?: number;
}

/** What can be done with a file named in a folder. `threadId`: the thread whose text names it. */
export function useOpenFile(file: NamedFile, cwd: string | null, threadId?: string | null) {
  const t = useT();
  const local = useIsLocalDesktop();
  const home = useStore((s) => s.app?.homeDir);
  const follow = !!use(DocumentContext);
  const absolute = isAbsolutePath(file.path);
  // Another machine reads by the path in the project.
  const inside = !local && absolute && cwd ? within(file.path, cwd) : null;
  const path = inside ?? resolveHome(file.path, home);
  const folder = absolute && inside === null ? "" : (cwd ?? "");
  // A paired device is shown only files of the project.
  const reachable = local || !!folder;
  const run = (choice: OpenWith) => {
    if (choice === "copy") void copyText(file.path).then((ok) => ok && toast.success(t("common.copied")));
    else if (choice === "preview") actions.openPreviewDrawer(folder, path, file.line, follow, threadId ?? undefined);
    else void actions.openExternal(folder, OPEN_TARGET[choice], path, choice === "editor" ? file.line : undefined, threadId ?? undefined);
  };
  const choices = openChoices(path, local)
    .filter((choice) => reachable || choice === "copy")
    .map((id) => ({ id, label: t(openLabel(id, path)), icon: ICONS[id], run: () => run(id) }));
  const click = (event: MouseEvent) => run(reachable ? openOnClick(path, local, event.ctrlKey || event.metaKey) : "copy");
  return { path, folder, reachable, choices, click };
}

/** The right-click menu of a file. */
export function FileMenu({ file, cwd, threadId, children }: { file: NamedFile; cwd: string | null; threadId?: string | null; children: ReactElement }) {
  const { choices } = useOpenFile(file, cwd, threadId);
  const label = file.line ? `${file.path}:${file.line}` : file.path;
  return (
    <ContextMenu
      className="max-w-[min(24rem,calc(100vw-2rem))]"
      content={() => (
        <>
          <div title={label} dir="rtl" className="truncate px-2 pt-1 pb-1.5 text-left font-mono text-2xs text-muted-foreground">
            <bdi>{label}</bdi>
          </div>
          {choices.map((choice) => (
            <div key={choice.id} className="contents">
              {choice.id === "copy" && choices.length > 1 ? <MenuSeparator /> : null}
              <MenuItem onClick={choice.run}>
                {choice.icon}
                {choice.label}
              </MenuItem>
            </div>
          ))}
        </>
      )}
    >
      {children}
    </ContextMenu>
  );
}

/** The menu of a file a thread names. */
export function ThreadFileMenu({ file, children }: { file: NamedFile; children: ReactElement }) {
  return (
    <FileMenu file={file} cwd={useThreadCwd()} threadId={use(ThreadIdContext)}>
      {children}
    </FileMenu>
  );
}
