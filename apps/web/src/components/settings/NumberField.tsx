import { type ComponentProps, useEffect, useState } from "react";
import { cn } from "~/lib/utils";
import { Input } from "../ui/primitives";

/** The whole number `text` stands for, kept within the bounds; `null` when it names no number. */
export function boundedNumber(text: string, min: number, max: number): number | null {
  const number = text.trim() ? Number(text) : Number.NaN;
  return Number.isFinite(number) ? Math.min(max, Math.max(min, Math.round(number))) : null;
}

/** A number setting whose field always shows what is saved: out-of-range input is clamped, input
 * that is no number is dropped, and a refused save (`onCommit` resolving `null`) restores it. */
export function NumberField({
  value,
  min,
  max,
  onCommit,
  className,
  ...props
}: Omit<ComponentProps<typeof Input>, "type" | "value" | "min" | "max" | "onChange" | "onBlur" | "onKeyDown"> & {
  value: number;
  min: number;
  max: number;
  onCommit: (next: number) => unknown;
}) {
  const [draft, setDraft] = useState(String(value));
  useEffect(() => setDraft(String(value)), [value]);
  const commit = async () => {
    const next = boundedNumber(draft, min, max) ?? value;
    setDraft(String(next));
    if (next !== value && (await onCommit(next)) === null) setDraft(String(value));
  };
  return (
    <Input
      {...props}
      type="number"
      min={min}
      max={max}
      value={draft}
      onChange={(event) => setDraft(event.target.value)}
      onBlur={() => void commit()}
      onKeyDown={(event) => event.key === "Enter" && void commit()}
      className={cn("w-24 text-right tabular-nums", className)}
    />
  );
}
