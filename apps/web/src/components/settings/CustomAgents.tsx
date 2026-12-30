import { PencilIcon, PlusIcon, Trash2Icon } from "lucide-react";
import { useState } from "react";
import type { CustomAcpAgent, Settings } from "~/api/types";
import { useT } from "~/i18n";
import { useStore } from "~/state/store";
import { Button } from "../ui/button";
import { Dialog, DialogDescription, DialogFooter, DialogPopup, DialogTitle } from "../ui/overlay";
import { Badge, Input, Label, Textarea } from "../ui/primitives";
import { badEnvLines, customAgentId, envText, parseEnv } from "./agentDraft";
import { EnvField } from "./EnvField";

const EMPTY: CustomAcpAgent = { id: "", name: "", command: "", args: [], env: {} };

/** User-defined ACP agents: any command that speaks ACP on stdio. Each is saved on its own, so two windows never undo each other. */
export function CustomAgents({
  settings,
  readOnly,
  onSave,
  reservedIds,
}: {
  settings: Settings | null;
  readOnly: boolean;
  onSave: (patch: unknown) => Promise<Settings | null>;
  reservedIds: string[];
}) {
  const t = useT();
  const [editing, setEditing] = useState<{ original: string | null; draft: CustomAcpAgent; args: string; env: string } | null>(null);
  const [removing, setRemoving] = useState<CustomAcpAgent | null>(null);
  const list = settings?.customAcpAgents ?? [];
  const agents = useStore((s) => s.agents);

  const save = async () => {
    if (!editing) return;
    const id = editing.draft.id || customAgentId(editing.draft.name);
    const entry: CustomAcpAgent = {
      id,
      name: editing.draft.name.trim(),
      command: editing.draft.command.trim(),
      args: editing.args.split("\n").map((arg) => arg.trim()).filter(Boolean),
      env: parseEnv(editing.env),
    };
    if (await onSave({ customAcpAgents: { [id]: entry } })) setEditing(null);
  };

  const id = editing ? editing.draft.id || customAgentId(editing.draft.name) : "";
  const clash = !!editing && id !== editing.original && (reservedIds.includes(id) || list.some((agent) => agent.id === id));
  const missing = !editing
    ? null
    : !editing.draft.name.trim()
      ? t("custom.needName")
      : !editing.draft.command.trim()
        ? t("custom.needCommand")
        : clash
          ? t("custom.idTaken")
          : null;
  const valid = !!editing && !missing && !!id && badEnvLines(editing.env).length === 0;

  return (
    <div className="mt-6">
      <div className="mb-3 flex items-center justify-between gap-3 ps-4">
        <div>
          <h3 className="text-sm font-semibold">{t("custom.title")}</h3>
          <p className="text-xs text-muted-foreground">{t("custom.hint")}</p>
        </div>
        {editing || readOnly ? null : (
          <Button size="sm" variant="outline" onClick={() => setEditing({ original: null, draft: { ...EMPTY }, args: "acp", env: "" })}>
            <PlusIcon />
            {t("custom.add")}
          </Button>
        )}
      </div>
      <div className="divide-y divide-border/50 overflow-hidden rounded-xl border border-border/60 bg-card/40 shadow-xs/5">
        {list.length === 0 && !editing ? <div className="px-4 py-3 text-sm text-muted-foreground">{t("custom.none")}</div> : null}
        {list.map((agent) =>
          editing?.original === agent.id ? null : (
            <div key={agent.id} className="flex items-center gap-3 px-4 py-3">
              <div className="min-w-0 flex-1">
                <div className="flex items-center gap-2 text-sm font-medium">
                  {agent.name}
                  {reservedIds.includes(agent.id) ? <Badge variant="warning">{t("custom.shadowed")}</Badge> : null}
                  {agents.some((known) => known.id === agent.id) ? null : <Badge variant="secondary">{t("update.checking")}</Badge>}
                </div>
                <div className="truncate font-mono text-[11px] text-muted-foreground">{[agent.command, ...agent.args].join(" ")}</div>
              </div>
              {readOnly ? null : (
                <>
                  <Button
                    size="icon-sm"
                    variant="ghost"
                    aria-label={t("thread.rename")}
                    onClick={() => setEditing({ original: agent.id, draft: { ...agent }, args: agent.args.join("\n"), env: envText(agent.env) })}
                  >
                    <PencilIcon />
                  </Button>
                  <Button
                    size="icon-sm"
                    variant="ghost"
                    aria-label={t("custom.remove")}
                    onClick={() => setRemoving(agent)}
                  >
                    <Trash2Icon />
                  </Button>
                </>
              )}
            </div>
          ),
        )}
        {editing ? (
          <form
            className="flex flex-col gap-3 px-4 py-4"
            onSubmit={(event) => {
              event.preventDefault();
              if (valid) void save();
            }}
          >
            <div className="grid gap-3 sm:grid-cols-2">
              <div className="flex flex-col gap-1.5">
                <Label htmlFor="custom-name">{t("custom.name")}</Label>
                <Input
                  id="custom-name"
                  autoFocus
                  value={editing.draft.name}
                  onChange={(event) => setEditing({ ...editing, draft: { ...editing.draft, name: event.target.value } })}
                />
                <span className="font-mono text-[11px] text-muted-foreground">
                  id: {id || "—"}
                  {clash ? ` · ${t("custom.idTaken")}` : ""}
                </span>
              </div>
              <div className="flex flex-col gap-1.5">
                <Label htmlFor="custom-command">{t("custom.command")}</Label>
                <Input
                  id="custom-command"
                  value={editing.draft.command}
                  placeholder="my-agent"
                  onChange={(event) => setEditing({ ...editing, draft: { ...editing.draft, command: event.target.value } })}
                  className="font-mono text-xs sm:text-xs"
                />
              </div>
            </div>
            <div className="grid gap-3 sm:grid-cols-2">
              <div className="flex flex-col gap-1.5">
                <Label htmlFor="custom-args">{t("settings.extraArgs")}</Label>
                <Textarea id="custom-args" rows={3} value={editing.args} onChange={(event) => setEditing({ ...editing, args: event.target.value })} />
                <span className="text-xs text-muted-foreground">{t("settings.extraArgsHint")}</span>
              </div>
              <EnvField id="custom-env" value={editing.env} onChange={(env) => setEditing({ ...editing, env })} />
            </div>
            <div className="flex flex-wrap items-center justify-end gap-2">
              {missing ? <span className="me-auto text-xs text-muted-foreground">{missing}</span> : null}
              <Button variant="ghost" onClick={() => setEditing(null)}>
                {t("common.cancel")}
              </Button>
              <Button type="submit" disabled={!valid}>
                {t("common.save")}
              </Button>
            </div>
          </form>
        ) : null}
      </div>
      <Dialog open={removing !== null} onOpenChange={(open) => !open && setRemoving(null)}>
        <DialogPopup className="max-w-md">
          <div className="flex flex-col gap-4 p-5">
            <div className="flex flex-col gap-1.5 pe-8">
              <DialogTitle>{t("custom.removeTitle", { name: removing?.name ?? "" })}</DialogTitle>
              <DialogDescription>{t("custom.removeBody")}</DialogDescription>
            </div>
            <DialogFooter>
              <Button variant="ghost" onClick={() => setRemoving(null)}>
                {t("common.cancel")}
              </Button>
              <Button
                variant="destructive"
                onClick={() => {
                  const gone = removing?.id;
                  setRemoving(null);
                  if (gone) void onSave({ customAcpAgents: { [gone]: null } });
                }}
              >
                <Trash2Icon />
                {t("custom.remove")}
              </Button>
            </DialogFooter>
          </div>
        </DialogPopup>
      </Dialog>
    </div>
  );
}
