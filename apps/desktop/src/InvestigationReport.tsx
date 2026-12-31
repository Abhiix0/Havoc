import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import type { EvidenceReference, Finding, InvestigationReport as Report } from "./intelligenceContract";
import type { ExperimentDetail } from "./experimentContract";
import {
  experimentDetail,
  experimentHistory,
  investigationEvidence,
  investigationReport,
  investigationFinding,
} from "./ipc";
import { Stage, faultNames } from "./RuntimeLab";
import { Diff } from "./Analysis";
import { Empty, Facts, Panel, words } from "./Ghost";
import { Outcomes } from "./Overview";
import type { OpenTab } from "./workspace";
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
type RecordItem = ExperimentDetail["observations"][number] | ExperimentDetail["transitions"][number];
function failure() {
  return (
    <p role="alert">
      Could not verify the investigation record. It may be missing, malformed or from an unsupported version.
    </p>
  );
}
function EvidenceItem({ item }: { item: RecordItem }) {
  if ("lifecycle" in item)
    return (
      <Facts
        values={{
          Transition: item.sequence,
          Recorded: new Date(item.observedAt * 1000).toLocaleString(),
          State: item.lifecycle.state,
          Outcome: item.lifecycle.outcome,
          Cleanup: item.lifecycle.cleanup,
        }}
      />
    );
  const e = item.evidence;
  return (
    <div className="stack">
      <code>{item.evidenceId}</code>
      <p>
        Stage {item.stage} · {e.completeness} · Recorded {new Date(item.recordedAt * 1000).toLocaleString()}
      </p>
      {e.completeness !== "complete" && (
        <p className="attention">Incomplete evidence. Missing observations cannot be inferred.</p>
      )}
      {e.family === "sourceMutation" ? (
        <>
          {e.diff ? (
            <>
              <Diff edit={e.diff.mutation} />
              <code>Changed SHA-256 · {e.diff.changedHash}</code>
            </>
          ) : (
            item.stage > 0 && <p>Recorded diff unavailable.</p>
          )}
          <Facts
            values={{
              Verdict: e.verdict,
              Assertion: e.assertion,
              "Duration (ms)": e.durationMs,
              "Exit code": e.exitCode,
              Cleanup:
                e.cleanupVerified === null ? "Unrecorded" : e.cleanupVerified ? "Verified" : "Not verified",
            }}
          />
          {e.unittest ? (
            <Panel title={(e.unittest.adapter === "nodeTestV1" ? "node:test" : "Unittest") + " \u00b7 " + e.unittest.status}>
              {e.unittest.wheels && <p style={{overflowWrap:"anywhere"}}>
                Runtime {e.unittest.wheels.version} / payload {e.unittest.wheels.identity.payloadDigest}
              </p>}
              <p>
                {e.unittest.discovered.length} discovered · {e.unittest.executed.length} executed
              </p>
              {e.unittest.executed.map(([test, outcome], index) => (
                <code key={index}>
                  {test} · {outcome ?? "Unrecorded"}
                </code>
              ))}
              <details>
                <summary>Discovered identities</summary>
                <pre>{e.unittest.discovered.join("\n")}</pre>
              </details>
            </Panel>
          ) : (
            <small>No test identities recorded for this fixture or legacy observation.</small>
          )}
          {e.verdict === "survived" && (
            <p>A surviving mutation concerns test detection. It does not establish an application defect.</p>
          )}
        </>
      ) : (
        <>
          {e.approvedFault && (
            <p>
              {faultNames[e.approvedFault.fault]} · Scheduled proxy requests{" "}
              {e.approvedFault.requests.join(", ")} · {e.approvedFault.delayMs} ms delay
            </p>
          )}
          <Stage heading={item.stage === 0 ? "Baseline" : "Fault observation"} stage={e.observation} />
          {!e.observation.timeline && !e.observation.http && (
            <p>No request sequence recorded. Only recorded aggregate metrics are shown where available.</p>
          )}
          <Facts
            values={{
              Restoration: words(e.restoration),
              Cleanup:
                e.observation.cleanupVerified === null
                  ? "Unrecorded"
                  : e.observation.cleanupVerified
                    ? "Verified"
                    : "Not verified",
            }}
          />
        </>
      )}
    </div>
  );
}
export function Evidence({ id, reference }: { id: string; reference: EvidenceReference }) {
  const [data, set] = useState<RecordItem | null>();
  const [baseline, compare] = useState<RecordItem>();
  useEffect(() => {
    let live = true;
    set(undefined);
    compare(undefined);
    void investigationEvidence(id, reference).then(
      (d) => {
        if (live) set(d);
      },
      () => {
        if (live) set(null);
      },
    );
    if (reference.kind === "stage" && reference.index > 0)
      void investigationEvidence(id, { kind: "stage", index: 0 }).then(
        (d) => {
          if (live) compare(d);
        },
        () => {},
      );
    return () => {
      live = false;
    };
  }, [id, reference.kind, reference.index]);
  return (
    <section className="stack" aria-label="Supporting evidence">
      <h2>
        Recorded evidence · {reference.kind} {reference.index}
      </h2>
      <code>{id}</code>
      {data === null ? failure() : data ? <EvidenceItem item={data} /> : <p>Loading evidence…</p>}
      {reference.kind === "stage" && reference.index > 0 && (
        <Panel title="Recorded baseline">
          {baseline ? <EvidenceItem item={baseline} /> : <small>Baseline evidence unavailable.</small>}
        </Panel>
      )}
    </section>
  );
}

function CopyReport({report}: {report:Report}) {
  const [message, say] = useState("");
  async function copy() {
    const text = [
      report.experimentId, "Evidence: " + report.completeness,
      "Workload: " + (report.executionOutcome ?? "unrecorded"),
      "Cleanup: " + (report.cleanup ?? "unrecorded"),
      ...report.findings.map(f => [f.title, f.id, f.observed, f.limitation, f.guidance.verify, JSON.stringify(f.evidence)].join("\n")),
      ...report.limitations, "Omitted findings: " + report.omitted,
    ].join("\n\n");
    if (text.length > 32768) return say("Summary exceeds the copy limit. Copy a single finding instead.");
    try { await navigator.clipboard.writeText(text); say("Report summary copied."); }
    catch { say("Clipboard unavailable. Select the report text manually."); }
  }
  return <div className="row"><button onClick={copy}>Copy report summary</button><small role="status">{message}</small></div>;
}

function group(category: Finding["category"]) {
  switch (category) {
    case "infrastructureFailure": case "safetyAndCleanup": return "Environment issues";
    case "insufficientEvidence": return "Uncertain results";
    case "testDetectionObservation": case "observedResilience": return "Positive observations";
    default: return "Needs investigation";
  }
}

function Reading({ finding: f, open }: { finding: Finding; open?: OpenTab }) {
  const [feedback, say] = useState("");
  async function copyPrompt() {
    const prompt = [
      "HAVOC experiment " + f.experimentId, "Finding " + f.id, JSON.stringify(f.evidence),
      f.observed, f.limitation, f.guidance.investigate, f.guidance.verify,
      "Inspect the actual files in your editor. Propose a minimal test change for review. After approval, rediscover the edits and request review of a fresh plan. Do not authorize or start."
    ].join("\n");
    if (prompt.length > 8192) return say("Prompt exceeds the copy limit.");
    try { await navigator.clipboard.writeText(prompt); say("Prompt copied."); }
    catch { say("Clipboard unavailable. Use the guidance below."); }
  }
  const [ref, select] = useState<EvidenceReference>();
  return (
    <div className="stack">
      <h2>{f.title}</h2>
      <small>
        {labels[f.category]} · {f.severity} · {f.confidence} confidence · {f.completeness}
      </small>
      {f.location && (
        <code>
          {f.location.path}:{f.location.location.line}:{f.location.location.column}
        </code>
      )}
      <h3>Observation</h3>
      <p>{f.observed}</p>
      <h3>Interpretation</h3>
      <p>{f.interpretation}</p>
      <h3>Limitations</h3>
      <p>{f.limitation}</p>
      <h3>Investigation guidance</h3>
      <p>{f.guidance.investigate}</p>
      <p>{f.guidance.why}</p>
      <h3>Verification guidance</h3>
      <p>{f.guidance.verify}</p>
      <p>{f.guidance.resolved}</p>
      <button onClick={copyPrompt}>Copy investigation prompt</button>
      <small role="status">{feedback}</small>
      <h3>Supporting evidence</h3>
      {!f.evidence.length && <small>No references available.</small>}
      {f.evidence.map((r) => (
        <div className="row" key={r.kind + r.index}>
          <button onClick={() => select(r)}>
            Open evidence {r.kind} {r.index}
          </button>
          {open && (
            <button
              aria-label={"Full evidence " + r.kind + " " + r.index}
              onClick={() => open({ type: "Evidence", id: f.experimentId, reference: r })}
            >
              Full tab
            </button>
          )}
        </div>
      ))}
      {ref && <Evidence id={f.experimentId} reference={ref} />}
      <small>
        Rule {f.rule} v{f.ruleVersion}
      </small>
      <code>{f.id}</code>
    </div>
  );
}
export function InvestigationReport({
  experimentId,
  open,
  inspect,
  document = false,
  projectId,
  inline = true,
}: {
  experimentId?: string;
  open?: OpenTab;
  inspect?: (node: ReactNode) => void;
  document?: boolean;
  projectId?: string | null;
  inline?: boolean;
}) {
  const [report, set] = useState<Report | null>();
  const [detail, record] = useState<ExperimentDetail>();
  const [selected, select] = useState<Finding>();
  const [query, search] = useState("");
  const [filter, category] = useState("");
  const [request, load] = useState(open ? 1 : 0);
  const findingRequest = useRef(0);
  useLayoutEffect(() => () => { findingRequest.current += 1; }, [experimentId, projectId, request]);
  const [missing, empty] = useState(false);
  const [error, fail] = useState(false);
  useEffect(() => {
    if (!request) return;
    let live = true;
    set(undefined);
    select(undefined);
    record(undefined);
    empty(false);
    fail(false);
    void (async () => {
      let id = experimentId;
      if (!id) {
        const rows = projectId === null ? [] : await experimentHistory(0, { projectId });
        id = rows.find((row) => projectId === undefined || (!!projectId && row.projectId === projectId))?.plan
          .id;
      }
      if (!live) return;
      if (!id) {
        empty(true);
        return;
      }
      const r = await investigationReport(id);
      if (!live) return;
      set(r);
      if (r.findings.length && open && !document) select(r.findings[0]);
      if (document) {
        const detail = await experimentDetail(id);
        if (live) record(detail);
      }
    })().catch(() => {
      if (live) fail(true);
    });
    return () => {
      live = false;
    };
  }, [experimentId, projectId, request]);
  useEffect(() => {
    if (inspect) inspect(selected ? <Reading key={selected.id} finding={selected} open={open} /> : undefined);
  }, [selected, inspect]);
  const order = ["Environment issues", "Needs investigation", "Uncertain results", "Positive observations"];
  const items =
    report?.findings.filter(
      (f) =>
        (!filter || f.category === filter) &&
        [f.title, f.observed, f.id, f.location?.path].join(" ").toLowerCase().includes(query.toLowerCase()),
    ).sort((a,b) => order.indexOf(group(a.category)) - order.indexOf(group(b.category))) ?? [];
  return (
    <section className="stack" aria-label={document ? "Investigation report" : "Investigation findings"}>
      {document && <h1>Investigation report</h1>}
      {!document && (
        <div className="row">
          <button onClick={() => load((n) => n + 1)}>{request ? "Refresh findings" : "Generate report"}</button>
          {open && report && (
            <button className="primary" onClick={() => open({ type: "Report", id: report.experimentId })}>
              Open Investigation Report
            </button>
          )}
        </div>
      )}
      {error && failure()}
      {missing ? (
        <Empty>No matching investigation in this scope. Select a run from History.</Empty>
      ) : (
        !!request && !report && !error && <p>Reading investigation records…</p>
      )}
      {report && (
        <>
          <code>{report.experimentId}</code>
          <p>
            {report.selection.family==="runtimeFault" && report.selection.application && <code>{report.selection.application.config.entry} </code>}
            {words(report.selection.family)} · {report.selection.fixture}{" "}
            {report.selection.family === "runtimeFault" && faultNames[report.selection.fault]} · Rule set v
            {report.ruleSetVersion}
          </p>
          {document ? (
            <>
              <Outcomes report={report} />
              <CopyReport key={report.experimentId} report={report}/>
              {detail && (
                <Panel title="Recorded conditions">
                  <Facts
                    values={{
                      "Plan fingerprint": <code>{detail.plan.fingerprint}</code>,
                      "Project identity": detail.projectId,
                      Created: new Date(detail.createdAt * 1000).toLocaleString(),
                      Schema: detail.plan.schemaVersion,
                    }}
                  />
                  {detail.transitions.map((t) => (
                    <p key={t.sequence}>
                      {t.sequence} · {words(t.lifecycle.state)} · {t.lifecycle.outcome} · Cleanup{" "}
                      {t.lifecycle.cleanup}
                    </p>
                  ))}
                </Panel>
              )}
            </>
          ) : (
            <div className="row">
              <input
                aria-label="Search findings"
                type="search"
                placeholder="Finding, ID or path"
                value={query}
                onChange={(e) => search(e.target.value)}
              />
              <select aria-label="Category" value={filter} onChange={(e) => category(e.target.value)}>
                <option value="">All categories</option>
                {Object.entries(labels).map(([key, title]) => {
                  const count = report.findings.filter((f) => f.category === key).length;
                  return count ? (
                    <option key={key} value={key}>
                      {title} ({count})
                    </option>
                  ) : null;
                })}
              </select>
            </div>
          )}
          <h2>
            {items.length} of {report.findings.length} findings
          </h2>
          {report.omitted > 0 && <p className="attention">{report.omitted} omitted by report limits.</p>}
          {!items.length && (
            <Empty>
              {report.findings.length
                ? "No matches."
                : "No supported findings. Undetected defects may still exist."}
            </Empty>
          )}
          {items.map((f) =>
            document ? (
              <Panel key={f.id} title={labels[f.category]}>
                <Reading finding={f} open={open} />
              </Panel>
            ) : (
              <button
                className="finding"
                key={f.id}
                aria-label={f.title}
                aria-pressed={selected?.id === f.id}
                onClick={() => {
                  if (open) select(f);
                  else {
                    const token = ++findingRequest.current;
                    void investigationFinding(report.experimentId, f.id)
                      .then(value => { if (token === findingRequest.current) select(value); },
                            () => { if (token === findingRequest.current) fail(true); });
                  }
                }}
              >
                <small>{group(f.category)}</small><strong>{f.title}</strong>
                <br />
                <small>
                  {labels[f.category]} · {f.severity} · {f.completeness}
                </small>
              </button>
            ),
          )}
          {selected && inline && !document && <Reading key={selected.id} finding={selected} open={open} />}
          {report.limitations.map((line, i) => (
            <p key={i} className="muted">
              {line}
            </p>
          ))}
        </>
      )}
    </section>
  );
}
