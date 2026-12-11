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

  return (
    <main>
      <h1>HAVOC</h1>
      {connection.status === "loading" && <p role="status">Connecting to Rust…</p>}
      {connection.status === "error" && (
        <>
          <p role="alert">Could not read application information from the desktop backend.</p>
          <button type="button" onClick={retry}>Retry connection</button>
        </>
      )}
      {connection.status === "connected" && (
        <>
          <p role="status">Connected to Rust</p>
          <dl>
            <dt>Product</dt>
            <dd>{connection.info.productName}</dd>
            <dt>Application version</dt>
            <dd>{connection.info.appVersion}</dd>
            <dt>Core version</dt>
            <dd>{connection.info.coreVersion}</dd>
          </dl>
        </>
      )}
    </main>
  );
}
