import { useEffect, useState, type ReactNode } from "react";
import { Brand, Empty, Facts, Panel, words } from "./Ghost";
import type { ProjectReport } from "./projectContract";
import { experimentHistory, investigationReport } from "./ipc";
import type { InvestigationReport } from "./intelligenceContract";
import type { Screen } from "./workspace";

type Recent = { id: string; root: string };
const key = "havoc.recent.1";
export function recentProjects(): Recent[] {
  try {
    const entries: unknown = JSON.parse(localStorage.getItem(key) ?? "[]");
    return Array.isArray(entries)
      ? entries
          .filter(
            (item) =>
              item &&
              typeof item.root === "string" &&
              item.root.length <= 32768 &&
              typeof item.id === "string" &&
              /^[a-f0-9]{64}$/.test(item.id),
          )
          .slice(0, 5)
      : [];
  } catch {
    return [];
  }
}
export function rememberProject(project?: ProjectReport) {
  try {
    if (!project) localStorage.removeItem(key);
    else if (project.projectId)
      localStorage.setItem(
        key,
        JSON.stringify(
          [
            { id: project.projectId, root: project.root },
            ...recentProjects().filter((p) => p.id !== project.projectId),
          ].slice(0, 5),
        ),
      );
  } catch {
    /* Storage may be disabled. The active selection lives in Rust. */
  }
}

export function Welcome({
  opener,
  environment,
  reopen,
  fixtures,
  disabled,
  remember,
}: {
  opener: ReactNode;
  environment: ReactNode;
  reopen: (id: string) => void;
  fixtures: () => void;
  disabled: boolean;
  remember: boolean;
}) {
  const recent = remember ? recentProjects() : [];
  return (
    <div className="welcome stack">
      <h1 aria-label="Welcome to HAVOC">
        <Brand />
      </h1>
      <p className="tagline">The IDE for breaking software.</p>
      <div className="row">
        {opener}
        <button onClick={fixtures}>Explore Diagnostic Fixtures</button>
      </div>
      <div className="welcomeGrid">
        <section className="stack">
          <h2>Recent projects</h2>
          {!recent.length && (
            <p className="muted">
              {remember ? "Projects you open will appear here." : "Recent projects are disabled."}
            </p>
          )}
          {recent.map((item) => (
            <button className="quiet recent" disabled={disabled} key={item.id} onClick={() => reopen(item.id)}>
              {item.root.split(/[\\/]/).at(-1)}
              <small>{item.root}</small>
            </button>
          ))}
          {!!recent.length && <small>Confirm the same folder in the native picker to reopen it.</small>}
        </section>
        <section className="stack">
          <h2>Environment</h2>
          {environment}
        </section>
      </div>
    </div>
  );
}

import { RuntimeSummary } from "./RuntimeApplication";
export function Capabilities({ project }: { project: ProjectReport }) {
  const { intelligence: i } = project;
  const tests = i.candidates.filter((c) => c.kind === "test");
  return (
    <Facts
      values={{
        Ecosystems: i.ecosystems.map((x) => x.name).join(", ") || "None detected",
        "Test candidates": tests.map((x) => x.name + " · " + x.confidence).join(", ") || "None detected",
        "Source inspection": "Read only · Python, JavaScript, TypeScript and TSX",
        "Imported execution": project.complete ? "Discover mutations for unittest or node:test in Analysis. Verify Python wheels in Test Candidates." : "Resolve inspection warnings first.",
        "Runtime chaos": project.projectId?<RuntimeSummary projectId={project.projectId}/>:"Select a local project or use diagnostic fixtures",
      }}
    />
  );
}

export function Score({ score }: { score: NonNullable<InvestigationReport["mutationScore"]> }) {
  const c = score.counts;
  return (
    <div>
      <p>
        Mutation score {score.percent == null ? "unavailable" : score.percent.toFixed(1) + "%"} · {c.killed}{" "}
        killed / {score.denominator} conclusive · {c.survived} survived
      </p>
      <small>
        Excluded · {c.invalid} invalid · {c.timedOut} timed out · {c.cancelled} cancelled · {c.inconclusive}{" "}
        inconclusive · {c.notRun} not run
      </small>
    </div>
  );
}
export function Outcomes({ report: r }: { report: InvestigationReport }) {
  const c = r.recordedConclusion;
  return (
    <>
      <Facts
        values={{
          Workload: r.executionOutcome,
          Baseline: c?.baseline,
          ...(c?.family === "runtimeFault" ? { Fault: c.fault, Restoration: words(c.recovery) } : {}),
          Cleanup: r.cleanup,
          "Unresolved resources": r.unresolvedResources,
          Evidence: r.completeness,
        }}
      />
      {r.mutationScore && <Score score={r.mutationScore} />}
    </>
  );
}
export function Overview({
  scan,
  project,
  go,
  latest,
  findings,
  blocked,
}: {
  project: ProjectReport;
  go: (screen: Screen) => void;
  scan?: import("./mutationContract").Discovery;
  latest?: string;
  findings: (id: string) => void;
  blocked?: string;
}) {
  const [report, set] = useState<InvestigationReport>();
  const [message, say] = useState("Reading local history…");
  const [retry, refresh] = useState(0);
  useEffect(() => {
    let live = true;
    set(undefined);
    say("Reading local history…");
    void (async () => {
      if (!project.projectId) {
        say("Current project identity unavailable. Use all local history.");
        return;
      }
      const entries = await experimentHistory(0, { projectId: project.projectId });
      if (!live) return;
      const match = entries.find((e) => e.projectId === project.projectId);
      if (!match) {
        say(
          "No investigation is associated with this project. Use History to browse all local investigations.",
        );
        return;
      }
      const r = await investigationReport(match.plan.id);
      if (live) set(r);
    })().catch(() => {
      if (live) say("Could not verify project history.");
    });
    return () => {
      live = false;
    };
  }, [project, latest, retry]);
  return (
    <div className="stack">
      <div>
        <h2>{project.name}</h2>
        <code>{project.root}</code>
      </div>
      {blocked && <p className="attention">{blocked} Read-only analysis remains available.</p>}
      <Panel
        title="Project capabilities"
        actions={<button onClick={() => go("Analysis")}>Open Analysis</button>}
      >
        <Capabilities project={project} />
        <p>{scan?.profiles?.find(p => p.runner === (scan.runner ? "node:test" : "unittest"))?.reason ??
          "Choose a scope in Analysis and discover mutations to check runner prerequisites."}</p>
        <p className="muted">
          {project.entries.length} entries · {project.warnings.length} discovery warnings. Detection does not
          verify executable tests.
        </p>
      </Panel>
      <Panel title="Latest investigation" actions={<button onClick={() => go("History")}>History</button>}>
        {!report ? (
          <Empty>
            {message}{" "}
            {message.startsWith("Could") && <button onClick={() => refresh((n) => n + 1)}>Retry</button>}
          </Empty>
        ) : (
          <>
            <code>{report.experimentId}</code>
            <Outcomes report={report} />
            {report.findings.slice(0, 5).map((f) => (
              <p key={f.id}>
                {words(f.category)} · {f.title}
              </p>
            ))}
            {!report.findings.length && <p>No supported findings. Defects may still be present.</p>}
            <button onClick={() => findings(report.experimentId)}>Inspect Findings</button>
          </>
        )}
      </Panel>
    </div>
  );
}
