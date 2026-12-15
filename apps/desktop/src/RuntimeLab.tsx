import { useEffect, useState } from "react";
import {
  authorizeRuntime,
  cancelRuntime,
  discardRuntime,
  listRuntimeFixtures,
  prepareRuntime,
  runtimeStatus,
  startRuntime,
} from "./ipc";
import {
  faults,
  fixtures,
  type Fault,
  type Fixture,
  type RuntimeOptions,
  type RuntimeView,
} from "./runtimeContract";

export const faultNames: Record<Fault, string> = {
  latency: "Fixed latency",
  unavailableResponse: "HTTP 503",
  interruptedConnection: "Connection interruption",
  malformedBody: "Malformed application response",
  dependencyUnavailable: "Dependency unavailable",
  terminateService: "Owned service termination",
  intermittent: "Deterministic intermittent failure",
};

const recoveryNames = {
  havocRestoration: "Expected responses returned after HAVOC restored the dependency.",
  observedAfterFault: "Expected responses returned after the observed loss.",
  noLossObserved: "No application availability loss was observed.",
  unverified: "Recovery could not be established from the observations.",
};

import { useRun, Review, type Dock } from "./Run";
export function RuntimeLab({ dock = {} }: { dock?: Dock }) {
  const { view, result, busy, canPrepare, action, message, fail, again } = useRun(
    runtimeStatus,
    discardRuntime,
    cancelRuntime,
    dock,
  );
  const plan = view?.plan,
    progress = view?.progress;
  const [options, setOptions] = useState<RuntimeOptions>();
  const [fixture, setFixture] = useState<Fixture>("defensive");
  const [fault, setFault] = useState<Fault>("latency");
  useEffect(() => {
    let live = true;
    void listRuntimeFixtures().then(
      (values) => {
        if (live) setOptions(values);
      },
      (cause) => {
        if (live) fail(cause);
      },
    );
    return () => {
      live = false;
    };
  }, []);
  const locked = !!busy;
  const schedule = options?.schedules?.find((s) => s.fault === fault);
  return (
    <section className="stack">
      {message}
      {!plan && !result && (
        <>
          <h2>Configure · Runtime Chaos</h2>
          <p>
            HAVOC-owned application and dependency only. Imported runtime targets are unavailable. Linux
            container · loopback only.
          </p>
          <p>
            <label htmlFor="runtime-fixture">Application </label>
            <select
              id="runtime-fixture"
              value={fixture}
              disabled={locked || !options}
              onChange={({ target }) => {
                const next = fixtures.find((item) => item === target.value);
                if (next) setFixture(next);
              }}
            >
              {options?.fixtures.map((item) => (
                <option value={item} key={item}>
                  {item === "defensive" ? "Defensive" : "Fragile"}
                </option>
              ))}
            </select>
          </p>
          <p>
            <label htmlFor="runtime-fault">Fault </label>
            <select
              id="runtime-fault"
              value={fault}
              disabled={locked || !options}
              onChange={({ target }) => {
                const next = faults.find((item) => item === target.value);
                if (next) setFault(next);
              }}
            >
              {options?.faults.map((item) => (
                <option value={item} key={item}>
                  {faultNames[item]}
                </option>
              ))}
            </select>
          </p>
          {schedule && (
            <p>
              Proxy requests {schedule.requests.join(", ")} · {schedule.delayMs} ms delay · restoration{" "}
              {schedule.restoreService ? "scheduled" : "not scheduled"}
            </p>
          )}
          <button
            className="primary"
            disabled={!canPrepare || !options}
            onClick={() => void action("Preparing", () => prepareRuntime(fixture, fault))}
          >
            Prepare runtime plan
          </button>
        </>
      )}
      {plan && (
        <>
          <Review plan={plan} authorization={view.authorization} />
          <dl className="facts">
            <div>
              <dt>Approved fault</dt>
              <dd>{faultNames[plan.schedule.fault]}</dd>
            </div>
            <div>
              <dt>Activation</dt>
              <dd>
                Proxy requests {plan.schedule.requests.join(", ")}
                {plan.schedule.delayMs > 0 ? ` · ${plan.schedule.delayMs} ms` : ""}
              </dd>
            </div>
            <div>
              <dt>Observation workload</dt>
              <dd>
                {plan.observationRequests} requests per stage
                {plan.fixture === "defensive" ? ", with at most one retry per request" : ""}.
              </dd>
            </div>
            <div>
              <dt>Isolation</dt>
              <dd>Linux container, loopback only. External network disabled.</dd>
            </div>
            <div>
              <dt>Limits</dt>
              <dd>
                {plan.limits.cpuMillis} millicores, {plan.limits.memoryMib} MiB memory, {plan.limits.pids}{" "}
                processes, {plan.limits.tmpMib} MiB temporary storage, {plan.limits.outputBytes} bytes of output
                per stream, {plan.limits.timeoutMs} ms per stage, {plan.totalMs} ms experiment budget
              </dd>
            </div>
            <div>
              <dt>Authorization</dt>
              <dd>{view?.authorization}</dd>
            </div>
          </dl>
          {!progress && (
            <div className="row">
              <button
                disabled={!!busy || view?.authorization === "approved"}
                onClick={() => void action("Authorizing", () => authorizeRuntime(plan.id))}
              >
                Request runtime approval
              </button>
              <button
                className="primary"
                disabled={!!busy || view?.authorization !== "approved" || dock.blocked}
                onClick={() => void action("Starting", () => startRuntime(plan.id))}
              >
                Start runtime experiment
              </button>
              <button
                disabled={!!busy}
                onClick={() => void action("Discarding", () => discardRuntime(plan.id))}
              >
                Discard runtime plan
              </button>
            </div>
          )}
        </>
      )}
      {result && (
        <>
          <h2>Results · Runtime Chaos</h2>
          <code>{result.id}</code>
          <p>
            {result.fixture} · {faultNames[result.schedule.fault]}
          </p>
          {dock.results?.(result.id, again)}
          <Stage heading="Baseline" stage={result.baseline} />
          <Stage heading="Fault workload" stage={result.fault} />
          <p>{recoveryNames[result.recovery]}</p>
          <p>Cleanup: {result.cleanupVerified ? "Verified" : "Recovery required"}</p>
        </>
      )}
    </section>
  );
}

export function Stage({
  heading,
  stage,
}: {
  heading: string;
  stage: NonNullable<RuntimeView["result"]>["baseline"];
}) {
  return (
    <div>
      <h3>{heading}</h3>
      <p>{stage.verdict.replace(/[A-Z]/g, (letter) => ` ${letter.toLowerCase()}`)}</p>
      {stage.timeline && (
        <p>
          {new Set(stage.timeline.requests.map((r) => r.index)).size} logical requests recorded ·{" "}
          {stage.timeline.requests.filter((r) => r.kind === "timeout").length} timeout observations
        </p>
      )}
      {stage.metrics && (
        <p>
          {stage.metrics.successful} successful / {stage.metrics.attempted} attempts, {stage.metrics.failures}{" "}
          unsuccessful, {stage.metrics.retries} observed retries, {stage.metrics.totalRequestMs} ms summed
          request time.
        </p>
      )}
      {stage.timeline && (
        <details open>
          <summary>Request and fault observations</summary>
          <ul>
            {stage.timeline.requests.map((request) => (
              <li key={`${request.index}-${request.attempt}`}>
                Request {request.index}, attempt {request.attempt}: {request.kind}
                {request.status === null ? "" : ` · HTTP ${request.status}`} · {request.durationMs} ms
              </li>
            ))}
          </ul>
          {stage.timeline.faults.some((event) => event.state !== "skipped") && (
            <ul>
              {stage.timeline.faults
                .filter((event) => event.state !== "skipped")
                .map((event) => (
                  <li key={event.request}>
                    Proxy request {event.request}: {event.state}
                    {event.lifecycle ? ` · dependency ${event.lifecycle}` : ""}
                  </li>
                ))}
            </ul>
          )}
          {stage.timeline.restorations.map((item) => (
            <p key={item.afterRequest}>
              HAVOC restored dependency readiness in {item.durationMs} ms after request {item.afterRequest}.
            </p>
          ))}
        </details>
      )}
    </div>
  );
}
