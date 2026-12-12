import { useEffect, useRef, useState } from "react";
import {
  authorizeRuntime, cancelRuntime, discardRuntime, listRuntimeFixtures, prepareRuntime, runtimeStatus, startRuntime,
} from "./ipc";
import { faults, fixtures, type Fault, type Fixture, type RuntimeOptions, type RuntimeView } from "./runtimeContract";

const faultNames: Record<Fault, string> = {
  latency: "Fixed response latency", unavailableResponse: "HTTP 503", interruptedConnection: "Connection interruption",
  malformedBody: "Malformed JSON body", dependencyUnavailable: "Temporary dependency unavailability",
  terminateService: "Terminate owned service", intermittent: "Intermittent HTTP 503",
};

const stageNames = { baseline: "Running baseline", fault: "Running approved fault workload", cleanup: "Verifying cleanup" };
const recoveryNames = {
  havocRestoration: "Expected responses returned after HAVOC restored the dependency.",
  observedAfterFault: "Expected responses returned after the observed loss.",
  noLossObserved: "No application availability loss was observed.",
  unverified: "Recovery could not be established from the observations.",
};

function message(error: unknown) {
  return typeof error === "string" ? error : "Could not verify the runtime lab response.";
}

export function RuntimeLab() {
  const [options, setOptions] = useState<RuntimeOptions>();
  const [view, setView] = useState<RuntimeView>();
  const [fixture, setFixture] = useState<Fixture>("defensive");
  const [fault, setFault] = useState<Fault>("latency");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const ticket = useRef(0);

  useEffect(() => {
    const request = ++ticket.current;
    void Promise.all([listRuntimeFixtures(), runtimeStatus()]).then(([values, current]) => {
      if (request !== ticket.current) return;
      setOptions(values);
      setView(current);
    }, (failure: unknown) => { if (request === ticket.current) setError(message(failure)); });
    return () => { ticket.current++; };
  }, []);

  useEffect(() => {
    if (!view?.progress || busy) return;
    const request = ticket.current;
    let current = true;
    const timer = window.setTimeout(() => {
      void runtimeStatus().then((next) => {
        if (current && request === ticket.current) setView(next);
      }, (failure: unknown) => {
        if (current && request === ticket.current) {
          setError(message(failure));
          setView({ ...view });
        }
      });
    }, 400);
    return () => { current = false; window.clearTimeout(timer); };
  }, [view, busy]);

  async function update(action: () => Promise<RuntimeView>) {
    const request = ++ticket.current;
    setBusy(true);
    setError("");
    try {
      const next = await action();
      if (request === ticket.current) setView(next);
    } catch (failure) {
      if (request === ticket.current) setError(message(failure));
      try {
        const next = await runtimeStatus();
        if (request === ticket.current) setView(next);
      } catch {
        // Keep the most recent validated result visible.
      }
    } finally {
      if (request === ticket.current) setBusy(false);
    }
  }

  const plan = view?.plan;
  const result = view?.result;
  const locked = busy || Boolean(view?.progress);

  return (
    <section className="backend" aria-labelledby="runtime-heading">
      <h2 id="runtime-heading">Runtime Lab</h2>
      <p>Run a fixed loopback experiment against a HAVOC-owned application and dependency.</p>
      {!options && !error && <p role="status">Loading runtime fixtures…</p>}
      {error && <p role="alert">{error}</p>}
      {view?.recoveryPending && <p role="alert">Cleanup requires recovery. Check owned resources in Safety Lab.</p>}
      <p><label htmlFor="runtime-fixture">Application </label>
        <select id="runtime-fixture" value={fixture} disabled={locked || !options}
          onChange={({ target }) => { const next = fixtures.find((item) => item === target.value); if (next) setFixture(next); }}>
          {options?.fixtures.map((item) => <option value={item} key={item}>{item === "defensive" ? "Defensive" : "Fragile"}</option>)}
        </select></p>
      <p><label htmlFor="runtime-fault">Fault </label>
        <select id="runtime-fault" value={fault} disabled={locked || !options}
          onChange={({ target }) => { const next = faults.find((item) => item === target.value); if (next) setFault(next); }}>
          {options?.faults.map((item) => <option value={item} key={item}>{faultNames[item]}</option>)}
        </select></p>
      <button type="button" disabled={locked || !options || view?.recoveryPending}
        onClick={() => void update(() => prepareRuntime(fixture, fault))}>Prepare runtime plan</button>
      {plan && <>
        <dl className="versions">
          <div><dt>Approved fault</dt><dd>{faultNames[plan.schedule.fault]}</dd></div>
          <div><dt>Activation</dt><dd>Proxy requests {plan.schedule.requests.join(", ")}{plan.schedule.delayMs > 0 ? ` · ${plan.schedule.delayMs} ms` : ""}</dd></div>
          <div><dt>Observation workload</dt><dd>{plan.observationRequests} requests per stage{plan.fixture === "defensive" ? ", with at most one retry per request" : ""}.</dd></div>
          <div><dt>Isolation</dt><dd>Linux container, loopback only. External network disabled.</dd></div>
          <div><dt>Limits</dt><dd>{plan.limits.cpuMillis} millicores, {plan.limits.memoryMib} MiB memory,
            {" "}{plan.limits.pids} processes, {plan.limits.tmpMib} MiB temporary storage, {plan.limits.outputBytes} bytes of output per stream,
            {" "}{plan.limits.timeoutMs} ms per stage, {plan.totalMs} ms experiment budget</dd></div>
          <div><dt>Authorization</dt><dd>{view?.authorization}</dd></div>
        </dl>
        <button type="button" disabled={locked} onClick={() => void update(() => authorizeRuntime(plan.id))}>Request runtime approval</button>
        {" "}<button type="button" disabled={locked || view?.authorization !== "approved"}
          onClick={() => void update(() => startRuntime(plan.id))}>Start runtime experiment</button>
        {" "}<button type="button" disabled={locked} onClick={() => void update(() => discardRuntime(plan.id))}>Discard runtime plan</button>
        {view?.progress && <p role="status">{stageNames[view.progress]}{" "}
          <button type="button" disabled={busy} onClick={() => void update(() => cancelRuntime(plan.id))}>Cancel runtime experiment</button>
        </p>}
      </>}
      {result && <>
        <Stage heading="Baseline" stage={result.baseline} />
        <Stage heading="Fault workload" stage={result.fault} />
        <p>{recoveryNames[result.recovery]}</p>
        <p>Cleanup: {result.cleanupVerified ? "Verified" : "Recovery required"}</p>
      </>}
    </section>
  );
}

function Stage({ heading, stage }: { heading: string; stage: NonNullable<RuntimeView["result"]>["baseline"] }) {
  return <div>
    <h3>{heading}</h3>
    <p>{stage.verdict.replace(/[A-Z]/g, (letter) => ` ${letter.toLowerCase()}`)}</p>
    {stage.metrics && <p>{stage.metrics.successful} successful / {stage.metrics.attempted} attempts,
      {" "}{stage.metrics.failures} unsuccessful, {stage.metrics.retries} observed retries,
      {" "}{stage.metrics.totalRequestMs} ms summed request time.</p>}
    {stage.timeline && <details>
      <summary>Request and fault observations</summary>
      <ul>{stage.timeline.requests.map((request) => <li key={`${request.index}-${request.attempt}`}>
        Request {request.index}, attempt {request.attempt}: {request.kind}{request.status === null ? "" : ` · HTTP ${request.status}`}
        {" "}· {request.durationMs} ms
      </li>)}</ul>
      {stage.timeline.faults.some((event) => event.state !== "skipped") && <ul>{stage.timeline.faults
        .filter((event) => event.state !== "skipped").map((event) => <li key={event.request}>
          Proxy request {event.request}: {event.state}{event.lifecycle ? ` · dependency ${event.lifecycle}` : ""}
        </li>)}</ul>}
      {stage.timeline.restorations.map((item) => <p key={item.afterRequest}>HAVOC restored dependency readiness
        {" "}in {item.durationMs} ms after request {item.afterRequest}.</p>)}
    </details>}
  </div>;
}
