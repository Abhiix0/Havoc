import { useState } from "react";
import { experimentDetail, experimentHistory, experimentRecovery, recoverIsolation } from "./ipc";
import type { ExperimentDetail, ExperimentEntry, RecoveryView } from "./experimentContract";
import { InvestigationReport } from "./InvestigationReport";

const PAGE_SIZE = 20;

function label(entry: ExperimentEntry) {
  const selection = entry.plan.selection;
  const family = selection.family === "runtimeFault" ? "Runtime fault" : "Source mutation";
  return `${family} · ${selection.fixture}`;
}

export function ExperimentHistory() {
  const [page, setPage] = useState<{ offset: number; entries: ExperimentEntry[] }>();
  const [recovery, setRecovery] = useState<RecoveryView>();
  const [entry, setEntry] = useState<ExperimentDetail>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState(false);

  async function request(operation: () => Promise<void>) {
    setBusy(true);
    setError(false);
    try {
      await operation();
    } catch {
      setError(true);
    } finally {
      setBusy(false);
    }
  }

  function load(offset: number) {
    return request(async () => {
      setEntry(undefined);
      const [entries, status] = await Promise.all([experimentHistory(offset), experimentRecovery()]);
      setPage({ offset, entries });
      setRecovery(status);
    });
  }

  return (
    <section className="backend" aria-labelledby="history-heading" aria-busy={busy}>
      <h3 id="history-heading">Local experiment history</h3>
      <button type="button" className="retry" disabled={busy} onClick={() => void load(0)}>
        {page ? "Refresh history" : "Load history"}
      </button>
      {busy && <p role="status">Reading experiment records.</p>}
      {error && <p role="alert">Could not read or reconcile the experiment records.</p>}
      {recovery?.blocked && (
        <>
          <p role="status">{recovery.issue ?? "Recovery required before starting another experiment."}</p>
          <ul>{recovery.blockers.map((blocker) => (
            <li key={blocker.resource}>
              {blocker.lastKnownStage} · {blocker.reason} {blocker.action}
            </li>
          ))}</ul>
          <button type="button" className="retry" disabled={busy} onClick={() => void request(async () => {
            await recoverIsolation();
            setRecovery(await experimentRecovery());
            setPage({ offset: 0, entries: await experimentHistory(0) });
            setEntry(undefined);
          })}>Retry safe recovery</button>
        </>
      )}
      {page && (
        <>
          {page.entries.length === 0 && <p>No experiment records on this page.</p>}
          <ul>{page.entries.map((item) => (
            <li key={item.plan.id}>
              <button type="button" disabled={busy} onClick={() => void request(async () => {
                setEntry(undefined);
                setEntry(await experimentDetail(item.plan.id));
              })}>
                {label(item)} · {new Date(item.createdAt * 1000).toLocaleString()}
              </button>
              {item.interrupted && " · Interrupted"}
              {item.unresolvedResources > 0 && " · Cleanup unverified"}
            </li>
          ))}</ul>
          {page.offset > 0 && <button type="button" disabled={busy} onClick={() => void load(page.offset - PAGE_SIZE)}>Previous page</button>}
          {page.entries.length === PAGE_SIZE && page.offset < 10000 &&
            <button type="button" disabled={busy} onClick={() => void load(page.offset + PAGE_SIZE)}>Next page</button>}
        </>
      )}
      {entry && (
        <section aria-label="Experiment details">
          <InvestigationReport key={entry.plan.id} experimentId={entry.plan.id} />
          <h4>{label(entry)}</h4>
          <p>Plan fingerprint <code>{entry.plan.fingerprint}</code></p>
          <p>{entry.interrupted ? "Interrupted. No application verdict was recorded." :
            entry.completedAt === null ? "Execution has no terminal record yet." : "Execution record finalized."}</p>
          <p>{entry.unresolvedResources === 0 ? "Cleanup verified." :
            `${entry.unresolvedResources} resource records still require cleanup.`}</p>
          {entry.transitions.length > 0 && <p>
            Lifecycle {entry.transitions.map(({ lifecycle }) => lifecycle.outcome ?? lifecycle.state).join(" → ")}
          </p>}
          {entry.observations.length === 0 && <p>No stage observations were recorded.</p>}
          {entry.observations.map(({ evidenceId, stage, evidence }) => (
            <details key={evidenceId}>
              <summary>{stage === 0 ? "Baseline" : `Stage ${stage}`} · {evidence.completeness} evidence</summary>
              <p>Evidence reference <code>{evidenceId}</code></p>
              {evidence.family === "sourceMutation" ? <>
                <p>{evidence.verdict}{evidence.assertion && ` · ${evidence.assertion}`}</p>
                {evidence.unittest && <>
                  <p>Unittest: {evidence.unittest.discovered.length} discovered, {evidence.unittest.executed.length} started · {evidence.unittest.status}</p>
                  <ul>{evidence.unittest.executed.map(([test, outcome]) => <li key={test}>{test} · {outcome ?? "unfinished"}</li>)}</ul>
                </>}
                {evidence.diff && <p><code>{evidence.diff.mutation.path}:{evidence.diff.mutation.location.line}</code>
                  {" · "}{evidence.diff.mutation.operator}{" · "}
                  <code>{evidence.diff.mutation.original}</code>{" → "}<code>{evidence.diff.mutation.replacement}</code>
                </p>}
              </> : <>
                <p>{evidence.observation.verdict} · {evidence.restoration}</p>
                {evidence.approvedFault && <p>Approved fault {evidence.approvedFault.fault} at requests {evidence.approvedFault.requests.join(", ")}</p>}
                {evidence.observation.timeline && <ul>{evidence.observation.timeline.requests.map((request) => (
                  <li key={`${request.index}:${request.attempt}`}>
                    Request {request.index}, attempt {request.attempt}, {request.kind}, {request.durationMs} ms
                  </li>
                ))}</ul>}
              </>}
            </details>
          ))}
          {entry.conclusion && <p>Baseline {entry.conclusion.baseline}</p>}
          {entry.conclusion?.family === "sourceMutation" && <p>Mutant verdicts {entry.conclusion.mutants.join(", ")}</p>}
          {entry.conclusion?.family === "runtimeFault" && (
            <>
              <p>Fault verdict {entry.conclusion.fault}. Recovery {entry.conclusion.recovery}.</p>
              {entry.conclusion.faultMetrics && <p>Successful requests {entry.conclusion.faultMetrics.successful} / {entry.conclusion.faultMetrics.attempted}.</p>}
            </>
          )}
        </section>
      )}
    </section>
  );
}
