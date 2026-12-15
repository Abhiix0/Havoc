import { useState } from "react";
import { investigationEvidence, investigationFinding, investigationReport } from "./ipc";
import type { Finding, InvestigationReport as Report } from "./intelligenceContract";

const labels: Record<Finding["category"], string> = {
  testDetectionWeakness: "Test detection weaknesses",
  observedApplicationFailure: "Observed application failures",
  resilienceWeakness: "Resilience weaknesses",
  observedResilience: "Observed resilience",
  recoveryBehaviour: "Recovery observations",
  testDetectionObservation: "Detected mutations",
  baselineFailure: "Baseline failures",
  infrastructureFailure: "Execution and infrastructure issues",
  safetyAndCleanup: "Safety and cleanup",
  insufficientEvidence: "Inconclusive observations",
};

export function InvestigationReport({ experimentId }: { experimentId: string }) {
  const [report, setReport] = useState<Report>();
  const [selected, setSelected] = useState<Finding>();
  const [evidence, setEvidence] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState(false);

  async function read(action: () => Promise<void>) {
    setBusy(true);
    setError(false);
    try {
      await action();
    } catch {
      setError(true);
    } finally {
      setBusy(false);
    }
  }

  return (
    <section aria-label="Investigation report" aria-busy={busy}>
      <h4>Investigation report</h4>
      <button type="button" disabled={busy} onClick={() => void read(async () => {
        setSelected(undefined);
        setEvidence(undefined);
        setReport(await investigationReport(experimentId));
      })}>{report ? "Refresh report" : "Generate report"}</button>
      {busy && <p role="status">Reading investigation records.</p>}
      {error && <p role="alert">Could not verify the investigation record.</p>}
      {report && <>
        <p>Evidence {report.completeness}. Workload {report.executionOutcome ?? "unavailable"}.
          {" "}Cleanup {report.cleanup ?? "unavailable"}.</p>
        {report.recordedConclusion && <p>Recorded baseline {report.recordedConclusion.baseline}.
          {report.recordedConclusion.family === "runtimeFault" &&
            ` Recorded fault verdict ${report.recordedConclusion.fault}.`}
        </p>}
        {report.mutationScore && <p>
          Mutation score {report.mutationScore.percent === null ? "unavailable" : `${report.mutationScore.percent.toFixed(1)}%`}
          {" "}({report.mutationScore.counts.killed} killed / {report.mutationScore.denominator} conclusive).
          {" "}Excluded: {report.mutationScore.counts.invalid} invalid, {report.mutationScore.counts.timedOut} timed out,
          {" "}{report.mutationScore.counts.cancelled} cancelled, {report.mutationScore.counts.inconclusive} inconclusive,
          {" "}{report.mutationScore.counts.notRun} not run.
        </p>}
        {report.findings.length === 0 && <p>No supported findings for this experiment.</p>}
        {report.omitted > 0 && <p>{report.omitted} findings were omitted by the report limit.</p>}
        {Object.entries(labels).map(([category, label]) => {
          const items = report.findings.filter((finding) => finding.category === category);
          return items.length > 0 && <section key={category} aria-label={label}>
            <h5>{label}</h5>
            <ul>{items.map((finding) => <li key={finding.id}>
              <button type="button" disabled={busy} onClick={() => void read(async () => {
                setEvidence(undefined);
                setSelected(await investigationFinding(experimentId, finding.id));
              })}>{finding.title}</button>
              {" "}{finding.severity} · {finding.confidence} confidence
            </li>)}</ul>
          </section>;
        })}
        {report.limitations.map((limitation) => <p key={limitation}>{limitation}</p>)}
      </>}
      {selected && <section aria-label="Finding details">
        <h5>{selected.title}</h5>
        {selected.location && <p><code>{selected.location.path}:{selected.location.location.line}:{selected.location.location.column}</code></p>}
        <p>{selected.observed}</p>
        <p>{selected.interpretation}</p>
        <p>{selected.limitation}</p>
        <dl>
          <dt>Investigate</dt><dd>{selected.guidance.investigate}</dd>
          <dt>Why</dt><dd>{selected.guidance.why}</dd>
          <dt>Verify</dt><dd>{selected.guidance.verify}</dd>
          <dt>Resolution</dt><dd>{selected.guidance.resolved}</dd>
        </dl>
        {selected.evidence.map((reference) => <button key={`${reference.kind}:${reference.index}`}
          type="button" disabled={busy} onClick={() => void read(async () => {
            setEvidence(undefined);
            setEvidence(JSON.stringify(await investigationEvidence(experimentId, reference), null, 2));
          })}>Open evidence {reference.kind} {reference.index}</button>)}
        {evidence && <pre aria-label="Supporting evidence"><code>{evidence}</code></pre>}
      </section>}
    </section>
  );
}
