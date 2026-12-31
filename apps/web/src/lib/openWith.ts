// What can be done with a file the text names, the same wherever it is named. The native app's list
// is `crates/verre-client/src/open_with.rs`.
import type { OpenTarget } from "~/api/types";
import type { MessageKey } from "~/i18n";

/** Kinds the system runs, installs or follows somewhere else when it opens them, as in
 * `crates/verre-proto/src/files.rs`. */
export const RUN = new Set([
  "action", "ahk", "apk", "app", "appimage", "appinstaller", "application", "appref-ms", "appx", "appxbundle", "bat", "chm", "cmd", "com", "command",
  "cpl", "crx", "deb", "desktop", "dll", "dmg", "dylib", "exe", "gadget", "hta", "inf", "ipa", "iso", "jar", "jnlp", "js", "jse", "lnk",
  "mobileconfig", "mpkg", "msc", "msi", "msix", "msixbundle", "msp", "msu", "pif", "pkg", "pl", "ppkg", "prefpane", "ps1", "psm1", "py", "pyc", "pyw",
  "pyz", "rb", "reg", "rpm", "run", "saver", "scf", "scpt", "scr", "sct", "settingcontent-ms", "sh", "so", "terminal", "tool", "url", "vb", "vbe",
  "vbs", "vsix", "webloc", "workflow", "ws", "wsf", "wsh", "xll", "xpi",
]);

/** Kinds a program of their own shows, as in the same place. */
export const OUTSIDE = new Set([
  "pdf", "doc", "docx", "docm", "rtf", "odt", "pages", "xls", "xlsx", "xlsm", "xlsb", "ods", "numbers", "ppt", "pptx", "pptm", "pps", "ppsx", "odp",
  "key", "epub", "mp3", "wav", "flac", "m4a", "ogg", "oga", "opus", "aac", "wma", "aiff", "mp4", "m4v", "mov", "webm", "mkv", "avi", "wmv", "mpg",
  "mpeg", "heic", "heif", "tif", "tiff", "avif", "psd", "ai", "sketch", "raw", "cr2", "nef", "dng",
]);

const NO_PREVIEW = new Set(["exe", "msi", "dll", "dmg", "appimage", "so", "dylib", "pkg", "deb", "rpm", "iso", "zip", "7z", "gz", "tar", "rar"]);

export function extension(path: string) {
  // Windows drops dots and spaces a name ends in, so `a.exe.` runs too.
  const name = (path.split(/[\\/]/).at(-1) ?? "").replace(/[. ]+$/, "");
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
}

export const isPage = (path: string) => /^x?html?$/.test(extension(path));
const isFolder = (path: string) => /[\\/]$/.test(path);
/** A network path is only touched from the menu, where its full address is shown. */
export const isNetworkPath = (path: string) => /^[\\/]{2}/.test(path);

export type OpenWith = "preview" | "default" | "editor" | "reveal" | "copy";

export const OPEN_TARGET: Record<Exclude<OpenWith, "preview" | "copy">, OpenTarget> = { default: "default", editor: "editor", reveal: "folder" };

export function openLabel(choice: OpenWith, path: string): MessageKey {
  if (choice === "default") return isPage(path) ? "open.browser" : "open.default";
  return choice === "copy" ? "open.copyFilePath" : `open.${choice}`;
}

/** Everything a file offers, in menu order. `local`: this runs on the machine the file is on. */
export function openChoices(path: string, local: boolean): OpenWith[] {
  const previewable = !NO_PREVIEW.has(extension(path)) && !isFolder(path);
  const text = !NO_PREVIEW.has(extension(path)) && !OUTSIDE.has(extension(path));
  const choices: OpenWith[] = [];
  // A browser shows a PDF by itself.
  if (previewable && (text || !local || extension(path) === "pdf")) choices.push("preview");
  if (local) {
    if (!isFolder(path) && !RUN.has(extension(path))) choices.push("default");
    if (text) choices.push("editor");
    choices.push("reveal");
  }
  return [...choices, "copy"];
}

/** What a click does; `edit` is one with Ctrl or Cmd held. */
export function openOnClick(path: string, local: boolean, edit = false): OpenWith {
  if (isNetworkPath(path)) return "copy";
  const choices = openChoices(path, local);
  if (edit && choices.includes("editor")) return "editor";
  if (local && OUTSIDE.has(extension(path))) return "default";
  if (choices.includes("preview")) return "preview";
  return local ? "reveal" : "copy";
}

export const WINDOWS_ABSOLUTE = /^[A-Za-z]:[\\/]/;
export const UNC_PATH = /^\\\\[^\\/\s]+[\\/]/;
export const HOME_PATH = /^~[\\/]./;

export function isAbsolutePath(path: string) {
  return WINDOWS_ABSOLUTE.test(path) || UNC_PATH.test(path) || HOME_PATH.test(path) || path.startsWith("/");
}

export function resolveHome(path: string, home: string | undefined) {
  if (!home || !/^~(?=[\\/]|$)/.test(path)) return path;
  const separator = home.includes("\\") ? "\\" : "/";
  return home.replace(/[\\/]+$/, "") + path.slice(1).replace(/[\\/]/g, separator);
}

/** The rest of `path` below `folder`. */
export function within(path: string, folder: string) {
  const base = folder.replace(/[\\/]+$/, "");
  return base && path.startsWith(base) && /^[\\/]./.test(path.slice(base.length)) ? path.slice(base.length + 1) : null;
}
