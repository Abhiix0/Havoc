import { useEffect, useState } from "react";
import { getAppInfo, type AppInfo } from "./ipc";

type Connection =
  | { status: "loading" }
  | { status: "connected"; info: AppInfo }
  | { status: "error" };

export function App() {
  const [connection, setConnection] = useState<Connection>({ status: "loading" });
  const [attempt, setAttempt] = useState(0);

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
        <p>Phase 01 · Desktop foundation. Project discovery and experiments are planned for later phases.</p>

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
      </main>
    </div>
  );
}
