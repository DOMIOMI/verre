import { cn } from "~/lib/utils";
import { splitName } from "./splitName";

/** A path whose folder gives way entirely before the name does. */
export function PathLabel({ path, oldPath, className, nameClassName }: { path: string; oldPath?: string; className?: string; nameClassName?: string }) {
  const folder = path.endsWith("/");
  const { dir, name } = splitPath(folder ? path.slice(0, -1) : path);
  const { stem, tail } = splitName(name);
  return (
    <span className={cn("flex min-w-0 items-center font-mono text-muted-foreground", className)}>
      <span className="shrink-[9999] overflow-hidden text-ellipsis whitespace-pre">
        {oldPath ? `${oldPath} → ` : null}
        {dir}
      </span>
      <span className={cn("flex min-w-0 whitespace-pre", nameClassName)}>
        <span className="min-w-0 overflow-hidden text-ellipsis">{stem}</span>
        <span className="shrink-0">
          {tail}
          {folder ? "/" : null}
        </span>
      </span>
    </span>
  );
}

function splitPath(path: string) {
  const index = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  return index < 0 ? { dir: "", name: path } : { dir: path.slice(0, index + 1), name: path.slice(index + 1) };
}
