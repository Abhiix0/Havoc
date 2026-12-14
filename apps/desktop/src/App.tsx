import { useEffect, useState } from "react";
import { getAppInfo, type AppInfo } from "./ipc";
import { ProjectExplorer } from "./ProjectExplorer";
import { ExecutionLab } from "./ExecutionLab";
import { SafetyLab } from "./SafetyLab";
import { MutationLab } from "./MutationLab";
import { RuntimeLab } from "./RuntimeLab";
import { ExperimentHistory } from "./ExperimentHistory";
import type { ProjectReport } from "./projectContract";

type Connection =
  | { status: "loading" }
  | { status: "connected"; info: AppInfo }
  | { status: "error" };

export function App() {
  const [connection, setConnection] = useState<Connection>({ status: "loading" });
  const [attempt, setAttempt] = useState(0);
  const [project, setProject] = useState<ProjectReport | null>(null);

  useEffect(() => {
    let active = true;

    void getAppInfo().then(
      (info) => {
        if (active) setConnection({ status: "connected", info });
      },
      () => {
        if (active) setConnection({ status: "error" });
      },
    );

    return () => {
      active = false;
    };
  }, [attempt]);

  function retry() {
    setConnection({ status: "loading" });
    setAttempt((previous) => previous + 1);
  }

  const statusText = {
    loading: "Connecting to Rust…",
    connected: "Connected to Rust",
    error: "Disconnected",
  }[connection.status];

  return (
    <div className="shell">
      <header className="app-header">
        <span className="brand">
          {connection.status === "connected" ? connection.info.productName : "HAVOC"}
        </span>
        <span className="connection-status" role="status" data-status={connection.status}>
          {statusText}
        </span>
      </header>
      <nav className="sidebar" aria-label="Workspace">
        <a href="#workspace" aria-current="location">Welcome</a>
      </nav>
      <main className="workspace" id="workspace" tabIndex={-1}>
        <h1>Welcome to HAVOC</h1>
        <p>Inspect a local project and see where its test and runtime candidates come from.</p>

        <ProjectExplorer onSelection={setProject} />
        <ExecutionLab />
        <SafetyLab />

        <section className="backend" aria-labelledby="backend-heading">
          <h2 id="backend-heading">Backend information</h2>
          {connection.status === "loading" && <p>Reading application metadata.</p>}
          {connection.status === "error" && (
            <>
              <p role="alert">Could not read application information from the desktop backend.</p>
              <button className="retry" type="button" onClick={retry}>Retry connection</button>
            </>
          )}
          {connection.status === "connected" && (
            <dl className="versions">
              <div>
                <dt>Application version</dt>
                <dd>{connection.info.appVersion}</dd>
              </div>
              <div>
                <dt>Core version</dt>
                <dd>{connection.info.coreVersion}</dd>
              </div>
            </dl>
          )}
        </section>

        <section aria-labelledby="experiments-heading">
          <h2 id="experiments-heading">Experiments</h2>
          <p>Run approved HAVOC fixtures or mutation experiments for supported local Python unittest projects.</p>
          <MutationLab project={project} />
          <RuntimeLab />
          <ExperimentHistory />
        </section>
      </main>
    </div>
  );
}
