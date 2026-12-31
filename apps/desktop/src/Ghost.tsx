import type { ReactNode } from "react";

export function Brand() {
  return (
    <span className="brand">
      <span className="mark" aria-hidden="true" />
      havoc
    </span>
  );
}

export function BrowserPreview() {
  return <main className="welcome stack">
    <h1>Welcome to <Brand /></h1>
    <p>Break things. Understand failures. Build better software.</p>
    <p role="status">Browser preview. Open the Windows desktop app to select a project, inspect evidence or run an experiment.</p>
    <button disabled>Open Project</button>
  </main>;
}

export function Choices<T extends string>({
  items,
  value,
  onChange,
  label,
  disabled,
}: {
  items: readonly T[];
  value: T;
  onChange: (choice: T) => void;
  label: string;
  disabled?: boolean;
}) {
  return (
    <div className="choices" role="group" aria-label={label}>
      {items.map((item) => (
        <button key={item} disabled={disabled} aria-pressed={item === value} onClick={() => onChange(item)}>
          {displayTerm(item)}
        </button>
      ))}
    </div>
  );
}

export function Panel({
  title,
  children,
  actions,
}: {
  title: string;
  children: ReactNode;
  actions?: ReactNode;
}) {
  return (
    <section className="panel">
      <div className="row">
        <h2>{title}</h2>
        {actions}
      </div>
      {children}
    </section>
  );
}

export function Facts({ values }: { values: Record<string, ReactNode> }) {
  return (
    <dl className="facts">
      {Object.entries(values).map(([key, value]) => (
        <div key={key}>
          <dt>{key}</dt>
          <dd>{value ?? "Unavailable"}</dd>
        </div>
      ))}
    </dl>
  );
}

export function Empty({ children }: { children: ReactNode }) {
  return <div className="empty">{children}</div>;
}

export function words(value: string) {
  return value.replace(/([a-z])([A-Z])/g, "$1 $2").replace(/^./, (c) => c.toUpperCase());
}

export function Splitter({
  label,
  value,
  min,
  max,
  onChange,
  edge,
}: {
  label: string;
  value: number;
  min: number;
  max: number;
  onChange: (value: number) => void;
  edge: "left" | "right" | "bottom";
}) {
  const bottom = edge === "bottom";
  const sign = edge === "left" ? 1 : -1;
  function resize(next: number) {
    onChange(Math.max(min, Math.min(max, Math.round(next))));
  }
  return (
    <div
      className="splitter"
      role="separator"
      tabIndex={0}
      aria-label={label}
      aria-orientation={bottom ? "horizontal" : "vertical"}
      aria-valuemin={min}
      aria-valuemax={max}
      aria-valuenow={value}
      onKeyDown={(event) => {
        const keys = bottom ? ["ArrowUp", "ArrowDown"] : ["ArrowLeft", "ArrowRight"];
        if (event.key === "Home") resize(min);
        else if (event.key === "End") resize(max);
        else if (keys.includes(event.key)) resize(value + sign * (event.key === keys[0] ? -8 : 8));
        else return;
        event.preventDefault();
      }}
      onPointerDown={(event) => {
        const el = event.currentTarget;
        el.setPointerCapture(event.pointerId);
        const zoom = el.getBoundingClientRect().width / el.offsetWidth;
        el.onpointermove = (e) =>
          resize(value + (sign * (bottom ? e.clientY - event.clientY : e.clientX - event.clientX)) / zoom);
        el.onlostpointercapture = () => {
          el.onpointermove = null;
        };
      }}
    />
  );
}

const terms = new Map<string, string>([
  ["Source Mutation", "Test coverage"], ["Runtime Chaos", "Application resilience"],
  ["Intelligence", "Project"], ["Test Candidates", "Tests & Setup"],
  ["Mutations", "Testing Opportunities"], ["MCP Integration", "AI Agent Connections"],
  ["killed", "Detected by tests"], ["survived", "Missed by tests"],
  ["inconclusive", "Not enough evidence"],
]);

export function displayTerm(key: string) {
  return terms.get(key) ?? key;
}
