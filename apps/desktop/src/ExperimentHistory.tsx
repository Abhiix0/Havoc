import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { experimentDetail, experimentHistory, experimentRecovery, recoverIsolation } from "./ipc";
import type { ExperimentDetail, ExperimentEntry, RecoveryView } from "./experimentContract";
import { Choices, Empty, Facts, words } from "./Ghost";
import type { OpenTab } from "./workspace";

function outcome(e: ExperimentEntry) {
  return e.interrupted
    ? "Interrupted"
    : e.lifecycle?.outcome
      ? words(e.lifecycle.outcome)
      : e.lifecycle
        ? words(e.lifecycle.state)
        : "Unrecorded";
}
function cleanup(e: ExperimentEntry) {
  return e.unresolvedResources ? "Unresolved" : e.lifecycle ? words(e.lifecycle.cleanup) : "Unrecorded";
}
function label(e: ExperimentEntry) {
  const s = e.plan.selection;
  if(s.family==="runtimeFault" && s.application)return s.application.config.entry+" / "+words(s.fault);
  if (s.family === "sourceMutation" && s.node) return "node:test / " + s.node.files.join(", ");
  return (s.family === "runtimeFault" ? "Runtime fault" : "Source mutation") + " · " + s.fixture;
}
type Props = {
  projectId?: string | null;
  open?: OpenTab;
  findings?: (id: string) => void;
  inspect?: (value: ReactNode) => void;
  inline?: boolean;
  recover?: () => void;
  repeat?: (runtime: boolean) => void;
  locked?: boolean;
};
function Investigation({ entry: e, findings, open, repeat, locked, projectId }: Props & { entry: ExperimentDetail }) {
  const id = e.plan.id;
  const reason = locked || e.unresolvedResources ? "Finish active work or resolve recovery first."
    : !projectId || e.projectId !== projectId ? "Open the recorded project to configure another experiment." : "";
  return (
    <section className="stack" aria-label="Experiment details">
      <h2>{label(e)}</h2>
      <code>{id}</code>
      {e.plan.selection.family === "sourceMutation" && e.plan.selection.wheels &&
        <p style={{overflowWrap:"anywhere"}}>Runtime {e.plan.selection.wheels.version} / {e.plan.selection.wheels.adapter} / payload {e.plan.selection.wheels.identity.payloadDigest}</p>}
      <Facts
        values={{
          Workload: outcome(e),
          Cleanup: cleanup(e),
          Baseline: e.conclusion?.baseline,
          Fingerprint: <code>{e.plan.fingerprint}</code>,
        }}
      />
      {e.interrupted && <p>Interrupted. No application verdict was recorded.</p>}
      {e.unresolvedResources > 0 && (
        <p className="recovery">{e.unresolvedResources} resource records still require cleanup.</p>
      )}
      <button className="primary" onClick={() => findings?.(id)}>
        Open Findings
      </button>
      <button onClick={() => open?.({ type: "Report", id })}>Investigation Report</button>
      {repeat && <>
        <button disabled={!!reason} onClick={() => repeat(e.plan.selection.family === "runtimeFault")}>Prepare similar experiment</button>
        <small>{reason || "Select the target again and verify a fresh configuration before preparation."}</small>
      </>}
      <h3>Evidence</h3>
      {!e.observations.length && <small>No stage observations were recorded.</small>}
      {e.observations.map((o) => (
        <button
          key={o.stage}
          title={o.evidenceId}
          onClick={() => open?.({ type: "Evidence", id, reference: { kind: "stage", index: o.stage } })}
        >
          {o.stage === 0 ? "Baseline" : "Stage " + o.stage} ·{" "}
          {o.evidence.family === "sourceMutation" ? o.evidence.verdict : o.evidence.observation.verdict}
        </button>
      ))}
      <h3>Lifecycle</h3>
      {!e.transitions.length && <small>No transitions recorded.</small>}
      {e.transitions.map((t) => (
        <button
          key={t.sequence}
          onClick={() => open?.({ type: "Evidence", id, reference: { kind: "transition", index: t.sequence } })}
        >
          {t.sequence} · {words(t.lifecycle.outcome ?? t.lifecycle.state)} · {words(t.lifecycle.cleanup)}
        </button>
      ))}
    </section>
  );
}

export function ExperimentHistory(props: Props) {
  const { projectId, open, inspect, inline = true } = props;
  const [rows, set] = useState<ExperimentEntry[]>([]);
  const [entry, select] = useState<ExperimentDetail>();
  const [page, load] = useState<number | undefined>(open ? 0 : undefined);
  const [refresh, reload] = useState(0);
  const [recovery, status] = useState<RecoveryView>();
  const [busy, wait] = useState(false);
  const [error, fail] = useState(false);
  const [query, search] = useState("");
  const [family, filter] = useState("");
  const [workload, work] = useState("");
  const [clean, resources] = useState("");
  const scopes = ["Current project", "All local"] as const;
  const [scope, change] = useState<(typeof scopes)[number]>(projectId ? "Current project" : "All local");
  const detailRequest = useRef(0);
  const preserve = useRef<string | undefined>(undefined);
  useLayoutEffect(() => () => { detailRequest.current += 1; }, [page, refresh, projectId, scope, query, family, workload, clean]);
  useEffect(() => {
    if (page === undefined) return;
    let live = true;
    const retained = preserve.current;
    preserve.current = undefined;
    wait(true);
    fail(false);
    set([]);
    select(undefined);
    void experimentRecovery().then(view => { if (live) status(view); }, () => { if (live) status(undefined); });
    void experimentHistory(page, {
      projectId: scope === "Current project" ? projectId ?? undefined : undefined,
      identifier: query || undefined, family: family || undefined,
      workload: workload || undefined, cleanup: clean || undefined,
    })
      .then(
        async (entries) => {
          if (live) {
            if (scope === "Current project" && entries.some(row => !projectId || row.projectId !== projectId)) {
              fail(true);
              return;
            }
            set(entries);
            const previous = entries.slice(0, 20).find(row => row.plan.id === retained);
            if (previous) {
              try {
                const fresh = await experimentDetail(previous.plan.id);
                if (live && (fresh.projectId ?? null) === (previous.projectId ?? null)) select(fresh);
                else if (live) fail(true);
              } catch { if (live) fail(true); }
            }
          }
        },
        () => {
          if (live) fail(true);
        },
      )
      .finally(() => {
        if (live) wait(false);
      });
    return () => {
      live = false;
    };
  }, [page, refresh, projectId, scope, query, family, workload, clean]);
  useEffect(() => {
    inspect?.(entry ? <Investigation {...props} entry={entry} /> : undefined);
  }, [entry, inspect, props.locked, projectId]);
  const visible = rows.slice(0, 20);
  const offset = page ?? 0;
  return (
    <div className="stack">
      {projectId && <Choices items={scopes} label="History scope" value={scope} onChange={(value) => { change(value); load(0); }} />}
      <div className="row">
        <input
          aria-label="Search history"
          type="search"
          placeholder="Investigation ID"
          value={query}
          maxLength={36}
          pattern="[0-9a-fA-F-]*"
          onChange={(e) => {
            search(e.target.value.toLowerCase().replace(/[^a-f0-9-]/g, ""));
            load(0);
          }}
        />
        <select aria-label="Family" value={family} onChange={(e) => { filter(e.target.value); load(0); }}>
          <option value="">All families</option>
          <option value="sourceMutation">Source Mutation</option>
          <option value="runtimeFault">Runtime Chaos</option>
        </select>
        <select aria-label="Workload outcome" value={workload} onChange={(e) => { work(e.target.value); load(0); }}>
          <option value="">All outcomes</option>
          {["completed", "failed", "cancelled", "timedOut", "rejected", "interrupted", "unrecorded", "draft", "preparing", "awaitingAuthorization", "authorized", "runningBaseline", "runningExperiment", "cancelling", "cleaningUp", "terminal"].map((s) => (
            <option key={s} value={s}>{words(s)}</option>
          ))}
        </select>
        <select aria-label="Cleanup outcome" value={clean} onChange={(e) => { resources(e.target.value); load(0); }}>
          <option value="">All cleanup</option>
          {["pending", "verified", "recoveryRequired", "unresolved", "unrecorded"].map((s) => (
            <option key={s} value={s}>{words(s)}</option>
          ))}
        </select>
        <button
          disabled={busy}
          onClick={() => {
            preserve.current = entry?.plan.id;
            load(page ?? 0);
            reload((n) => n + 1);
          }}
        >
          {page === undefined ? "Load history" : "Refresh history"}
        </button>
      </div>
      {error && <p role="alert">Could not verify local history. Refresh to retry.</p>}
      {recovery?.blocked && (
        <div className="row recovery">
          Recovery required
          <button
            disabled={!props.recover && props.locked}
            onClick={() =>
              props.recover
                ? props.recover()
                : void recoverIsolation().then(
                    () => reload((n) => n + 1),
                    () => fail(true),
                  )
            }
          >
            {props.recover ? "Inspect Recovery" : "Retry safe recovery"}
          </button>
        </div>
      )}
      <small>
        Page {offset / 20 + 1} · {visible.length} matching records {rows.length > 20 && "· More available"}
      </small>
      {busy && <progress aria-label="Loading history" />}
      {!busy && !error && !visible.length && <Empty>{query || family || workload || clean ? "No investigations match these filters." : "No investigations recorded in this scope."}</Empty>}
      {!!visible.length && (
        <table className="history">
          <thead>
            <tr>
              <th>Investigation / target</th>
              <th>Workload</th>
              <th>Cleanup</th>
              <th>Recorded</th>
            </tr>
          </thead>
          <tbody>
            {visible.map((e) => (
              <tr key={e.plan.id} aria-selected={e.plan.id === entry?.plan.id}>
                <td>
                  <button
                    disabled={busy}
                    title={e.plan.id}
                    className="quiet"
                    onClick={() => {
                      select(undefined);
                      wait(true);
                      fail(false);
                      const token = ++detailRequest.current;
                      void experimentDetail(e.plan.id)
                        .then(value => {
                          if (token !== detailRequest.current) return;
                          if ((value.projectId ?? null) !== (e.projectId ?? null)) fail(true);
                          else select(value);
                        }, () => { if (token === detailRequest.current) fail(true); })
                        .finally(() => { if (token === detailRequest.current) wait(false); });
                    }}
                  >
                    {label(e)} · {e.plan.id.slice(0, 8)}
                  </button>
                </td>
                <td>{outcome(e)}{!e.projectId && <small> Project not recorded</small>}</td>
                <td
                  className={
                    cleanup(e) === "Verified" ? "positive" : e.unresolvedResources ? "recovery" : "muted"
                  }
                >
                  {cleanup(e)}
                </td>
                <td>{new Date(e.createdAt * 1000).toLocaleString()}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      <div className="row">
        <button disabled={busy || !offset} onClick={() => load(offset - 20)}>
          Previous page
        </button>
        <button disabled={busy || rows.length <= 20 || offset >= 10000} onClick={() => load(offset + 20)}>
          Next page
        </button>
        {entry && props.findings && (
          <button className="primary" onClick={() => props.findings?.(entry.plan.id)}>
            Open Findings
          </button>
        )}
      </div>
      {inline && entry && <Investigation {...props} entry={entry} />}
    </div>
  );
}
