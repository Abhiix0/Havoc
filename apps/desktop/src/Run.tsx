import { useEffect, useRef, useState, type ReactNode } from "react";
import type { MutationView } from "./mutationContract";
import type { RuntimeView } from "./runtimeContract";
import { Facts, Panel, words } from "./Ghost";
import { experimentDetail } from "./ipc";
import type { ExperimentDetail } from "./experimentContract";

type View = MutationView | RuntimeView;
export type Activity = {
  id?: string;
  status: string;
  locked: boolean;
  running: boolean;
  result?: string;
  recovery: boolean;
  error: string;
  inspector?: ReactNode;
  detail?: ExperimentDetail;
};
export type Dock = {
  publish?: (value: Activity) => void;
  reset?: number;
  refresh?: number;
  blocked?: boolean;
  results?: (id: string, again: () => void) => ReactNode;
};

export function useRun<V extends View>(
  read: () => Promise<V>,
  discard: (id: string) => Promise<V>,
  cancel: (id: string) => Promise<V>,
  dock: Dock,
) {
  const [view, setView] = useState<V>();
  const [busy, setBusy] = useState("");
  const [error, setError] = useState("");
  const [notice, say] = useState("");
  const [requesting, request] = useState(false);
  const [showResult, display] = useState(false);
  const [detail, show] = useState<ExperimentDetail>();
  const cancelRequested = useRef(false);
  const generation = useRef(0);
  const plan = view?.plan;
  const preparing = view && "preparing" in view ? view.preparing : undefined;
  const progress = view?.progress;
  const running = !!progress;
  const result: V["result"] | undefined = showResult ? view?.result : null;
  const id = plan?.id ?? preparing ?? result?.id;
  const locked = !!busy || !!plan || !!preparing || running;

  function fail(cause: unknown) {
    setError(typeof cause === "string" ? cause.slice(0, 1000) : "Could not verify the experiment response.");
  }
  useEffect(() => () => { generation.current += 1; }, []);

  useEffect(() => {
    let live = true;
    const token = generation.current;
    if (!busy) {
      void read().then(
        (next) => {
          if (live && token === generation.current) setView(next);
        },
        (cause) => {
          if (live && token === generation.current) fail(cause);
        },
      );
    }
    return () => { live = false; };
  }, [read, dock.refresh]);
  useEffect(() => {
    if (!locked) {
      display(false);
      setError("");
      say("");
      show(undefined);
    }
  }, [dock.reset]);
  useEffect(() => {
    if (!id || (!running && !result)) return;
    let live = true;
    void experimentDetail(id).then(
      (value) => {
        if (live) show(value);
      },
      () => {
        if (live) show(undefined);
      },
    );
    return () => {
      live = false;
    };
  }, [id, progress, result]);
  useEffect(() => {
    if (!view || busy || (!running && !preparing && view.authorization !== "approved")) return;
    const token = generation.current;
    let live = true;
    const timer = setTimeout(
      () =>
        void read().then(
          (next) => {
            if (!live || generation.current !== token) return;
            setView(next);
            if (!next.progress && running) {
              display(true);
              request(false);
              if (!next.result)
                setError("Execution ended without a verified result. Inspect History and Recovery.");
            }
          },
          (cause) => {
            if (live && generation.current === token) {
              fail(cause);
              setView({ ...view });
            }
          },
        ),
      running || preparing ? 400 : 2000,
    );
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [view, busy, read]);

  async function action(name: string, invoke: () => Promise<V>) {
    const token = ++generation.current;
    if (name === "Preparing") {
      cancelRequested.current = false;
      request(false);
      display(false);
      show(undefined);
    }
    setBusy(name);
    setError("");
    say("");
    try {
      let next = await invoke();
      if (name === "Preparing" && cancelRequested.current && next.plan && !next.progress) {
        next = await discard(next.plan.id);
        say("Preparation cancelled. The prepared plan was discarded.");
      }
      if (token !== generation.current) return;
      if (name === "Authorizing" && !next.plan) say("Approval declined. Prepare a fresh plan.");
      if (name === "Cancelling" || name === "Starting") display(true);
      setView(next);
    } catch (cause) {
      if (name === "Cancelling") request(false);
      if (token !== generation.current) return;
      fail(cause);
      try {
        const current = await read();
        if (token === generation.current) setView(current);
      } catch {
        /* retain verified state */
      }
    } finally {
      if (token === generation.current) setBusy("");
    }
  }
  useEffect(() => {
    if (busy !== "Preparing" || !cancelRequested.current) return;
    let live = true;
    async function stop() {
      try {
        const current = await read();
        if (live && "preparing" in current && current.preparing) await cancel(current.preparing);
      } catch (cause) {
        if (live) fail(cause);
      }
    }
    void stop();
    return () => {
      live = false;
    };
  }, [busy, requesting, read, cancel]);
  const status =
    busy === "Preparing" && requesting
      ? "Cancellation requested"
      : busy ||
        (running && requesting
          ? "Cancellation requested"
          : progress
            ? typeof progress === "string"
              ? words(progress)
              : progress.baselineFinished
                ? progress.finished + " / " + progress.total + " mutants processed"
                : "Running baseline"
            : preparing
              ? "Preparing"
              : plan
                ? "Plan · " + view?.authorization
                : result
                  ? "Results"
                  : "Configure");
  useEffect(() => {
    const data = detail?.plan.id === id ? detail : undefined;
    dock.publish?.({
      id,
      status,
      locked,
      running,
      result: result?.id,
      recovery: !!view?.recoveryPending,
      error,
      detail: data,
      inspector: result ? (
        <Facts
          values={{
            Experiment: result.id,
            Target: result.fixture,
            Baseline: result.baseline.verdict,
            Cleanup: result.cleanupVerified ? "Verified" : "Recovery required",
          }}
        />
      ) : plan ? (
        <Facts
          values={{
            Experiment: plan.id,
            Target: plan.fixture,
            Authorization: view?.authorization,
            Network: "External network disabled",
            Baseline: <code>{plan.baseline.digest}</code>,
          }}
        />
      ) : undefined,
    });
  }, [view, busy, status, error, detail, showResult, dock.publish]);
  function again() {
    display(false);
    setError("");
    say("");
    request(false);
  }
  return {
    view,
    plan,
    result,
    progress,
    locked,
    busy,
    action,
    fail,
    again,
    canPrepare: !!view && !locked && !view.recoveryPending && !dock.blocked,
    message: (
      <>
        {error && <p role="alert">{error}</p>}
        {notice && <p className="attention">{notice}</p>}
        {view?.recoveryPending && (
          <p role="alert">Cleanup requires recovery. Open Recovery before preparing another plan.</p>
        )}
        {preparing && !busy && (
          <button onClick={() => void action("Cancelling", () => cancel(preparing))}>Cancel preparation</button>
        )}
        {busy === "Preparing" && (
          <div className="stack">
            <progress aria-label="Preparing snapshots" />
            <button
              disabled={requesting}
              onClick={() => {
                cancelRequested.current = true;
                request(true);
              }}
            >
              Cancel preparation
            </button>
            {requesting && <p>Cancellation requested. Waiting for preparation and verified disposal.</p>}
          </div>
        )}
        {running && plan && (
          <Panel title={status}>
            {typeof progress === "object" && progress?.baselineFinished ? (
              <progress aria-label="Completed mutants" value={progress.finished} max={progress.total} />
            ) : (
              <progress aria-label="Execution in progress" />
            )}
            <code>{plan.id}</code>
            {typeof progress === "object" && progress && "mutants" in plan && (
              <p>
                Baseline {progress.baselineFinished ? "finished" : "pending"} ·{" "}
                {progress.total - progress.finished} mutants pending
                {progress.baselineFinished &&
                  plan.mutants[progress.finished] &&
                  " · " + plan.mutants[progress.finished].diff.mutation.path}
              </p>
            )}
            {detail?.plan.id === id &&
              detail?.observations.map((o) => (
                <p key={o.evidenceId}>
                  {o.stage === 0 ? "Baseline" : "Stage " + o.stage} ·{" "}
                  {o.evidence.family === "sourceMutation" ? o.evidence.verdict : o.evidence.observation.verdict}
                </p>
              ))}
            <button
              disabled={!!busy || requesting || progress === "cleanup"}
              onClick={() => {
                request(true);
                void action("Cancelling", () => cancel(plan.id)).finally(() => {
                  cancelRequested.current = false;
                });
              }}
            >
              Cancel {"tests" in plan ? "mutation" : "runtime"} experiment
            </button>
          </Panel>
        )}
      </>
    ),
  };
}

export function Review({ plan, authorization }: { plan: NonNullable<View["plan"]>; authorization: string }) {
  const mutation = "tests" in plan;
  const image = mutation ? plan.tests.image : plan.image;
  return (
    <Panel title={authorization === "consumed" ? "Execution conditions" : "Immutable plan review"}>
      <Facts
        values={{
          Experiment: <code>{plan.id}</code>,
          Target: mutation ? plan.scope.kind + " · " + plan.fixture : plan.fixture + " · " + plan.topology,
          Sequence: mutation
            ? "Baseline, then each selected mutant in isolation"
            : "Baseline, then scheduled fault workload",
          "Pinned image": <code>{image.reference + "\n" + image.id}</code>,
          "Baseline snapshot": <code>{plan.baseline.id + "\n" + plan.baseline.digest}</code>,
          Isolation: "Read-only snapshot mount · no original project mount · external network disabled",
          Authorization: authorization + " · single use · 45 s approval · 120 s plan limit",
        }}
      />
      {(mutation ? plan.mutants.map((m) => m.snapshot) : [plan.faultSnapshot]).map((s, i) => (
        <code key={s.id}>
          {mutation ? "Mutant " + (i + 1) : "Fault snapshot"} · {s.id} · {s.digest}
        </code>
      ))}
    </Panel>
  );
}
