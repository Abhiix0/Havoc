import { useEffect, useState, type ReactNode } from "react";
import { words } from "./Ghost";
import type { ProjectReport } from "./projectContract";
import type { DiscoveryScope, Mutation } from "./mutationContract";
import type { EvidenceReference } from "./intelligenceContract";

export const screens = [
  "Welcome",
  "Overview",
  "Analysis",
  "Experiments",
  "Findings",
  "History",
  "Settings",
] as const;
export type Screen = (typeof screens)[number];
export type DocumentTab =
  | { type: "Source"; path: string }
  | { type: "Diff"; edit: Mutation }
  | { type: "Evidence"; id: string; reference: EvidenceReference }
  | { type: "Report"; id: string };
export function tabId(tab: DocumentTab) {
  switch (tab.type) {
    case "Source":
      return "source/" + tab.path;
    case "Diff":
      return "diff/" + tab.edit.id;
    case "Evidence":
      return [tab.id, tab.reference.kind, tab.reference.index].join("/");
    case "Report":
      return "report/" + tab.id;
  }
}
export function tabName(tab: DocumentTab) {
  if (tab.type === "Source") return tab.path.split("/").at(-1)!;
  if (tab.type === "Diff") return "Diff · " + tab.edit.path + ":" + tab.edit.location.line;
  return (
    tab.type +
    " · " +
    tab.id.slice(0, 8) +
    (tab.type === "Evidence" ? " / " + tab.reference.kind + " " + tab.reference.index : "")
  );
}
export type OpenTab = (tab: DocumentTab) => void;
export const defaults = {
  left: 240,
  right: 320,
  bottom: 200,
  explorer: true,
  inspector: true,
  output: false,
  autoOutput: true,
  scale: 100,
  font: 13,
  reduced: false,
  remember: true,
};
export type Preferences = typeof defaults;
const key = "havoc.ghost.1";
export function preferences(): Preferences {
  try {
    const p = JSON.parse(localStorage.getItem(key) || "{}");
    const bounded = (value: number, low: number, high: number, fallback: number) =>
      Number.isInteger(value) && value >= low && value <= high ? value : fallback;
    const result = {
      ...defaults,
      left: bounded(p.left, 180, 360, 240),
      right: bounded(p.right, 260, 480, 320),
      bottom: bounded(p.bottom, 120, 400, 200),
      font: bounded(p.font, 11, 24, 13),
      scale: bounded(p.scale, 90, 125, 100),
    };
    for (const field of ["explorer", "inspector", "output", "autoOutput", "reduced", "remember"] as const)
      if (typeof p[field] === "boolean") result[field] = p[field];
    return result;
  } catch {
    return defaults;
  }
}
export function useLayout() {
  const [prefs, set] = useState(preferences);
  const [width, resize] = useState(window.innerWidth);
  const [error, fail] = useState(false);
  useEffect(() => {
    const measure = () => resize(window.innerWidth);
    window.addEventListener("resize", measure);
    return () => window.removeEventListener("resize", measure);
  }, []);
  useEffect(() => {
    try {
      localStorage.setItem(key, JSON.stringify(prefs));
    } catch {
      fail(true);
    }
  }, [prefs]);
  return {
    prefs,
    change: (patch: Partial<Preferences>) => set((old) => ({ ...old, ...patch })),
    width: (width * 100) / prefs.scale,
    error,
  };
}
export const isDiscoverableSource = (path: string) => /\.(py|[cm]?[jt]s|[jt]sx)$/i.test(path);

export function Tree({ project, open, chooseScope }: {
  project: ProjectReport;
  open: OpenTab;
  chooseScope?: (scope: DiscoveryScope) => void;
}) {
  const children = new Map<string, ProjectReport["entries"]>();
  for (const entry of project.entries) {
    const parent = entry.path.slice(0, Math.max(0, entry.path.lastIndexOf("/")));
    if (!children.has(parent)) children.set(parent, []);
    children.get(parent)!.push(entry);
  }
  function branch(folder: string): ReactNode {
    return children.get(folder)?.map(({ path, kind }) => {
      const name = path.split("/").at(-1);
      return kind === "directory" ? (
        <details key={path}>
          <summary title={path}>{name}</summary>
          {chooseScope && <button className="quiet" onClick={() => chooseScope({kind: "directory", path})}>
            Discover in {path}
          </button>}
          <div>{branch(path)}</div>
        </details>
      ) : (
        <div className="tree-file" key={path}>
          <button className="quiet" title={path} onClick={() => open({ type: "Source", path })}>
            <span aria-hidden="true" className="file-type">{isDiscoverableSource(path) ? "‹›"
              : /\.(json|toml|ya?ml|xml)$/i.test(path) ? "{}" : "◇"}</span>
            {name}
          </button>
          {chooseScope && isDiscoverableSource(path) && (
            <button className="quiet" aria-label={"Discover in " + path} title={"Discover in " + path}
              onClick={() => chooseScope({kind: "file", path})}>＋</button>
          )}
        </div>
      );
    });
  }
  return (
    <div className="tree">
      <details open>
        <summary>{project.name}</summary>
        {branch("")}
      </details>
      {project.warnings.map((warning, i) => (
        <p className="attention" key={i}>
          {words(warning.code)} · {warning.path}
        </p>
      ))}
    </div>
  );
}
const glyphs = {
  Explorer: "M7 6V2h10l4 4v12h-4M3 6h10l4 4v12H3zM12 6v5h5",
  Overview: "M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z",
  Analysis: "M17 10a7 7 0 1 0-14 0 7 7 0 1 0 14 0M15 15l6 6M7 11l2-2 2 2 2-3",
  Experiments: "M9 3h6M10 3v7l-6 9q-1 2 2 2h12q3 0 2-2l-6-9V3M7 15h10",
  Findings: "M5 21V4q4-3 8 0t7 0v10q-3 3-7 0t-8 0",
  History: "M3 4v5h5M3 9a9 9 0 1 1 0 6M12 7v5l4 2",
  Settings: "M3 6h4m4 0h10M3 12h11m4 0h3M3 18h5m4 0h9M7 4h4v4H7zM14 10h4v4h-4zM8 16h4v4H8z",
  Inspector: "M3 4h18v16H3zM14 4v16",
  Panel: "M3 4h18v16H3zM3 14h18",
};
export function Icon({ name }: { name: keyof typeof glyphs }) {
  return (
    <svg
      aria-hidden="true"
      width="20"
      height="20"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.6"
      strokeLinejoin="round"
      strokeLinecap="round"
    >
      <path d={glyphs[name]} />
    </svg>
  );
}
