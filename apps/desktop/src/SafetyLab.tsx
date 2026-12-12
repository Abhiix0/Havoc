import { useEffect, useRef, useState } from "react";
import { isolationStatus, recoverIsolation, prepareIsolation, authorizeIsolation, startIsolation, cancelIsolation } from "./ipc";
import type { IsolationScenario, IsolationView } from "./isolationContract";

const outcomes = { passed: "Passed", failed: "Failed", timedOut: "Timed out", cancelled: "Cancelled", rejected: "Rejected" };

export function SafetyLab() {
  const [view, setView] = useState<IsolationView>();
  const [scenario, setScenario] = useState<IsolationScenario>("verify");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const generation = useRef(0);

  async function update(action: () => Promise<IsolationView>) {
    const request = ++generation.current;
    setBusy(true);
    setError("");
    try {
      const next = await action();
      if (request === generation.current) setView(next);
    } catch (failure) {
      if (request === generation.current) setError(
        typeof failure === "string" ? failure : "Could not read isolation status.",
      );
    } finally {
      if (request === generation.current) setBusy(false);
    }
  }

  useEffect(() => {
    void update(recoverIsolation);
    return () => { generation.current++; };
  }, []);

  useEffect(() => {
    if (!view?.running || busy) return;
    const request = generation.current;
    let live = true;
    const timer = window.setTimeout(() => {
      void isolationStatus().then(
        (next) => {
          if (live && request === generation.current) {
            setView(next);
            setError("");
          }
        },
        () => {
          if (live && request === generation.current) {
            setError("Could not refresh the isolation status.");
            setView({ ...view });
          }
        },
      );
    }, 400);
    return () => { live = false; window.clearTimeout(timer); };
  }, [view, busy]);

  const plan = view?.plan;
  const result = view?.result;
  const running = view?.running;

  return (
    <section className="backend" aria-labelledby="safety-heading">
      <h2 id="safety-heading">Safety Lab</h2>
      <p>Run a HAVOC-owned fixture in a restricted Linux container. Imported projects remain read-only.</p>
      <p role="status">{busy ? "Checking isolation…" :
        view?.engine ? `Docker Linux engine ${view.engine.version}` : "Isolation unavailable"}</p>
      {view?.issue && <p role="alert">{view.issue}</p>}
      {error && <p role="alert">{error}</p>}
      <p>Cleanup and recovery: {view?.recoveryPending ? "Recovery required" :
        result?.cleanupVerified ? "Verified" : "No recovery required"}</p>
      <button type="button" disabled={busy || Boolean(running)} onClick={() => void update(recoverIsolation)}>
        Check Docker and recover resources
      </button>
      <p>
        <label htmlFor="isolation-fixture">Isolated fixture </label>
        <select id="isolation-fixture" value={scenario} disabled={busy || Boolean(running)}
          onChange={(event) => {
            const selected = event.target.value;
            if (selected === "verify" || selected === "wait" || selected === "timeout") setScenario(selected);
          }}>
          <option value="verify">Verify isolation controls</option>
          <option value="wait">Wait for cancellation</option>
          <option value="timeout">Verify timeout cleanup</option>
        </select>
      </p>
      <button type="button" disabled={busy || Boolean(running) || !view?.engine || view.recoveryPending}
        onClick={() => void update(() => prepareIsolation(scenario))}>Prepare isolated fixture</button>
      {plan && (
        <>
          <dl className="versions">
            <div><dt>Scope</dt><dd>HAVOC-owned fixture ({plan.scenario})</dd></div>
            <div><dt>Snapshot</dt><dd><code>{plan.snapshot.id}</code></dd></div>
            <div><dt>Snapshot SHA-256</dt><dd style={{ overflowWrap: "anywhere" }}><code>{plan.snapshot.digest}</code></dd></div>
            <div><dt>Image</dt><dd style={{ overflowWrap: "anywhere" }}><code>{plan.image.reference}</code></dd></div>
            <div><dt>Executable and arguments</dt><dd><code>{[plan.executable, ...plan.arguments].join(" ")}</code></dd></div>
            <div><dt>Network</dt><dd>Disabled</dd></div>
            <div><dt>Limits</dt><dd>{plan.limits.cpuMillis} millicores, {plan.limits.memoryMib} MiB memory,
              {" "}{plan.limits.pids} processes, {plan.limits.tmpMib} MiB temporary storage,
              {" "}{plan.limits.timeoutMs} ms, {plan.limits.outputBytes} bytes per stream</dd></div>
            <div><dt>Authorization</dt><dd>{view?.authorization}</dd></div>
          </dl>
          <button type="button" disabled={busy || Boolean(running)}
            onClick={() => void update(() => authorizeIsolation(plan.id))}>Request native approval</button>
          {" "}
          <button type="button" disabled={busy || Boolean(running) || view?.authorization !== "approved"}
            onClick={() => void update(() => startIsolation(plan.id))}>Start isolated fixture</button>
        </>
      )}
      {running && <p role="status">Isolated fixture running <button type="button" disabled={busy}
        onClick={() => void update(() => cancelIsolation(running))}>Cancel isolated fixture</button></p>}
      {result && (
        <div aria-label="Isolated fixture result">
          <h3>{outcomes[result.outcome]}</h3>
          {result.error && <p role="alert">{result.error}</p>}
          {result.truncated && <p>Output truncated.</p>}
          {result.stdout && <pre>{result.stdout}</pre>}
          {result.stderr && <pre>{result.stderr}</pre>}
        </div>
      )}
    </section>
  );
}
