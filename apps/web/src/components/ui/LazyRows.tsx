import { type ReactNode, useEffect, useRef, useState } from "react";

/** How far outside its scroller a part is drawn, so that scrolling does not show it empty. */
const MARGIN = "400px";

function scroller(element: HTMLElement): HTMLElement | null {
  for (let parent = element.parentElement; parent; parent = parent.parentElement) {
    const { overflowY } = getComputedStyle(parent);
    if (overflowY === "auto" || overflowY === "scroll") return parent;
  }
  return null;
}

function Part({ rows, rowHeight, eager, children }: { rows: number; rowHeight: string; eager: boolean; children: () => ReactNode }) {
  const ref = useRef<HTMLDivElement>(null);
  const [near, setNear] = useState(false);
  const shown = eager || near;
  useEffect(() => {
    const element = ref.current;
    if (shown || !element) return;
    const observer = new IntersectionObserver((entries) => entries.some((entry) => entry.isIntersecting) && setNear(true), {
      root: scroller(element),
      rootMargin: MARGIN,
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, [shown]);
  // Once drawn it stays, so a selection that reaches out of view keeps its text.
  return (
    <div ref={ref} style={shown ? undefined : { height: `calc(${rows} * ${rowHeight})` }}>
      {shown ? children() : null}
    </div>
  );
}

/** Draws many rows as they come near the view. `rowHeight` is what an undrawn row takes up;
 * `reveal` names a row that has to be there at once. */
export function LazyRows({ count, part = 60, rowHeight, reveal, children }: {
  count: number;
  part?: number;
  rowHeight: string;
  reveal?: number;
  children: (index: number) => ReactNode;
}) {
  return Array.from({ length: Math.ceil(count / part) }, (_, index) => {
    const from = index * part;
    const to = Math.min(count, from + part);
    return (
      <Part key={index} rows={to - from} rowHeight={rowHeight} eager={index === 0 || (reveal !== undefined && reveal >= from && reveal < to)}>
        {() => Array.from({ length: to - from }, (_, offset) => children(from + offset))}
      </Part>
    );
  });
}
