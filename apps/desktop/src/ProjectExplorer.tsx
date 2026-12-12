import { useEffect } from "react";
import { ProjectIntelligence } from "./ProjectIntelligence";
import type { ProjectReport } from "./projectContract";
import { useProject } from "./useProject";

export function ProjectExplorer({ onSelection }: { onSelection?: (report: ProjectReport | null) => void }) {
  const { state, open, refresh, close } = useProject();
  const busy = state.status === "opening" || state.status === "refreshing" || state.status === "closing";
  const report = state.report;
  useEffect(() => { onSelection?.(report); }, [onSelection, report]);

  return (
    <section className="project-explorer" aria-labelledby="explorer-heading">
      <div className="project-toolbar">
        <h2 id="explorer-heading">{report?.name ?? "Project explorer"}</h2>
        <div className="project-actions">
          <button className="retry" type="button" disabled={busy} onClick={() => void open()}>Open Project</button>
          {report && <button type="button" onClick={() => void refresh()}>Refresh</button>}
          {(report || state.status === "refreshing" || state.status === "error") &&
            <button type="button" onClick={() => void close()}>Close Project</button>}
        </div>
      </div>
      {state.status === "idle" && <p>Open a local folder to inspect its structure and declarations.</p>}
      {state.status === "opening" && <p role="status">Opening project…</p>}
      {state.status === "refreshing" && <p role="status">Refreshing project…</p>}
      {state.status === "closing" && <p role="status">Closing project…</p>}
      {state.status === "error" && <p className="project-error" role="alert">{state.message}</p>}
      {report && (
        <>
          <p className="project-root"><code>{report.root}</code></p>
          <div className="project-panels">
            <section className="project-card" aria-labelledby="files-heading">
              <h3 id="files-heading">Files</h3>
              <DirectoryListing entries={report.entries} />
            </section>
            <ProjectIntelligence report={report} />
          </div>
        </>
      )}
    </section>
  );
}

type Entry = ProjectReport["entries"][number];

function DirectoryListing({ entries }: { entries: Entry[] }) {
  if (!entries.length) return <p>No files or directories were included in this scan.</p>;

  const children = new Map<string, Entry[]>();
  for (const entry of entries) {
    const separator = entry.path.lastIndexOf("/");
    const parent = separator < 0 ? "" : entry.path.slice(0, separator);
    const siblings = children.get(parent);
    if (siblings) siblings.push(entry);
    else children.set(parent, [entry]);
  }

  return <DirectoryBranch parent="" children={children} />;
}

function DirectoryBranch({ parent, children }: { parent: string; children: Map<string, Entry[]> }) {
  const entries = children.get(parent);
  if (!entries) return <p className="tree-empty">No included entries</p>;

  return (
    <ul className="directory-list">
      {entries.map((entry) => {
        const name = entry.path.slice(entry.path.lastIndexOf("/") + 1);
        return (
          <li key={entry.path}>
            {entry.kind === "directory" ? (
              <details>
                <summary>{name}</summary>
                <DirectoryBranch parent={entry.path} children={children} />
              </details>
            ) : <span>{name}</span>}
          </li>
        );
      })}
    </ul>
  );
}
