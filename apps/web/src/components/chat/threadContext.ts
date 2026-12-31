import { createContext, useContext } from "react";

/** The working directory of the thread being rendered, for showing paths relative to it. */
export const ThreadCwdContext = createContext<string | null>(null);

export const useThreadCwd = () => useContext(ThreadCwdContext);

/** The thread whose text is being rendered, whose agent may have worked in another folder. */
export const ThreadIdContext = createContext<string | null>(null);

/** The document being shown, for the links and pictures it names beside itself. */
export const DocumentContext = createContext<{ cwd: string; path: string } | null>(null);

/** Whether the text is still being written. */
export const StreamingContext = createContext(false);

/** Brings a part of a text into view; the conversation also stops following its end. */
export const JumpContext = createContext((target: Element) => target.scrollIntoView({ block: "start" }));

/** Nothing observes a call that outlived its turn once its session is gone, so one still marked in
 * progress at or before this ordinal has an unknown outcome. */
export const UnobservedCallsContext = createContext(-1);

export const useUnobservedBefore = () => useContext(UnobservedCallsContext);
