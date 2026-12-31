import { useEffect, useState } from "react";
import {
  authorizeRuntime,
  cancelRuntime,
  discardRuntime,
  listRuntimeFixtures,
  prepareRuntime, prepareApplication,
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

const effects: Record<Fault, string> = {
  latency: "Delay the dependency response for the scheduled request.",
  unavailableResponse: "Return HTTP 503 instead of the expected response.",
  interruptedConnection: "Close the connection before the response completes.",
  malformedBody: "Return an unexpected response body.",
  dependencyUnavailable: "Make the private dependency unavailable during the scheduled request.",
  terminateService: "Stop the managed dependency. HAVOC restores it before the next observation.",
  intermittent: "Return HTTP errors at fixed request positions.",
};

const recoveryNames = {
  havocRestoration: "Expected responses returned after HAVOC restored the dependency.",
  observedAfterFault: "Expected responses returned after the observed loss.",
  noLossObserved: "No application availability loss was observed.",
  unverified: "Recovery could not be established from the observations.",
};

import { useRun, Review, type Dock } from "./Run";
import { ApplicationFields, ApplicationReview, useCompatibility } from "./RuntimeApplication";
import type { ApplicationConfig } from "./runtimeContract";

export function RuntimeLab({ dock = {},projectId,projectName,dependencies }: { dock?: Dock;projectId?:string;projectName?:string;dependencies?:()=>void }) {
  const [selection,select]=useState<string>();
  const [configuration,set]=useState<ApplicationConfig>();
  const [confirmed, confirmConfig] = useState<ApplicationConfig>();
  const imported=!!projectId && projectId===selection;
  const config=imported && configuration?.projectId===projectId?configuration:undefined;
  const check=useCompatibility(imported?projectId:undefined,config);
  useEffect(()=>{set(undefined);select(undefined);},[projectId]);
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
          <h2>Configure · Application resilience</h2>
          <label>Target mode <select disabled={locked} value={imported?"application":"fixture"}
            onChange={e=>{select(e.target.value==="application"?projectId:undefined);set(undefined);}}>
            <option value="fixture">Diagnostic fixture</option>
            <option value="application" disabled={!projectId}>Imported application {projectName}</option>
          </select></label>
          {imported?<fieldset disabled={locked}><ApplicationFields projectId={projectId} config={config} set={set} check={check} dependencies={dependencies}/>
            {config && <label><input type="checkbox" checked={confirmed === config}
              onChange={e => confirmConfig(e.target.checked ? config : undefined)}/>
              The defaults are unverified examples. I checked the port, dependency variable, probes and expected response against this application.
            </label>}</fieldset>:<>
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
          </>}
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
          <p>{effects[fault]}</p>
          {schedule && (
            <p>
              Proxy requests {schedule.requests.join(", ")} · {schedule.delayMs} ms delay · restoration{" "}
              {schedule.restoreService ? "scheduled" : "not scheduled"}
            </p>
          )}
          <button
            className="primary"
            disabled={!canPrepare || !options || (imported && (!config || confirmed !== config || check.status?.state!=="ready" || !!check.error))}
            onClick={() => void action("Preparing", () => imported && config ? prepareApplication(config,fault):prepareRuntime(fixture, fault))}
          >
            Prepare runtime plan
          </button>
        </>
      )}
      {plan && (
        <>
          <Review plan={plan} authorization={view.authorization} />
          {plan.application && <ApplicationReview app={plan.application} name={projectName}/>}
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
          <h2>Results · Application resilience</h2>
          <code>{result.id}</code>
          <p>
            {result.fixture} · {faultNames[result.schedule.fault]}
          </p>
          {dock.results?.(result.id, again)}
          <Stage heading="Original code check" stage={result.baseline} />
          <Stage heading="Simulated failure" stage={result.fault} />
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
      <p>{stage.verdict === "inconclusive" ? "Not enough evidence (inconclusive)" : stage.verdict.replace(/[A-Z]/g, (letter) => ` ${letter.toLowerCase()}`)}</p>
      {stage.http && <>
        <p>Readiness {stage.http.readyMs===null?"unconfirmed":stage.http.readyMs+" ms"} / {stage.http.reason}</p>
        {(stage.http.reason!=="complete" || stage.verdict==="inconclusive") && <p className="attention">Incomplete observations. No fault attribution.</p>}
        <ol>{stage.http.rows.map(r=><li key={r.index} value={r.index}>
          +{r.startedMs} ms / {r.activationMs!==null?"Fault":stage.http?.rows.some(previous=>previous.index<r.index && previous.removedMs!==null)?"After removal":"No confirmed fault"} /
          {r.status===null?" No response":" HTTP "+r.status} / {r.kind} / {r.durationMs} ms /
          {r.alive?" running":" exited"} / {r.dependency?"dependency observed":"dependency absent"}
          {r.activationMs!==null && <> / activated +{r.activationMs} ms / {r.removedMs===null?"removal unknown":"removed +"+r.removedMs+" ms"}</>}
        </li>)}</ol>
      </>}
      {!stage.timeline && !stage.http && <p>Request observations unavailable.</p>}
      {stage.timeline && (
        <p>
          {new Set(stage.timeline.requests.map((r) => r.index)).size} logical requests recorded ·{" "}
          {stage.timeline.requests.filter((r) => r.kind === "timeout").length} timeout observations
        </p>
      )}
      {stage.metrics && (
        <p>
          {stage.metrics.successful} successful / {stage.metrics.attempted} attempts, {stage.metrics.failures}{" "}
          unsuccessful, {!stage.http && <>{stage.metrics.retries} observed retries, </>}{stage.metrics.totalRequestMs} ms summed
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
