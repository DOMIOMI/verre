import { useT } from "~/i18n";
import { Label, Textarea } from "../ui/primitives";
import { badEnvLines } from "./agentDraft";

/** `KEY=value` lines. Lines that would be dropped are named, and the form does not save them. */
export function EnvField({ id, value, onChange }: { id?: string; value: string; onChange: (value: string) => void }) {
  const t = useT();
  const bad = badEnvLines(value);
  return (
    <div className="flex flex-col gap-1.5">
      <Label htmlFor={id}>{t("settings.env")}</Label>
      <Textarea id={id} rows={3} value={value} aria-invalid={bad.length > 0} onChange={(event) => onChange(event.target.value)} />
      <span className="text-xs text-muted-foreground">{t("settings.envHint")}</span>
      {bad.length > 0 ? (
        <span role="alert" className="text-xs text-destructive-foreground">
          {t("settings.envBadLines", { lines: bad.join(", ") })}
        </span>
      ) : null}
    </div>
  );
}
