import { useEffect, useRef, useState } from "react";
import { cancelLabRun, getLabRun, listLabFixtures, startLabFixture } from "./ipc";
import type { ExecutionResult, FixtureOption, LabSnapshot, Scenario, StreamOutput } from "./executionContract";

const outcomes = {
  passed: "Passed",
  failed: "Failed",
  timedOut: "Timed out",
  cancelled: "Cancelled",
  executionError: "Execution error",
};

const reasons = {
  exited: "Process exited",
  timedOut: "Timeout reached",
  cancelled: "Cancellation requested",
  executionError: "Execution error",
};

const cleanup = {
  notStarted: "Process not started",
  verified: "Verified",
  unverified: "Unverified",
};

const errors: Record<string, string> = {
  invalidExecutable: "The fixture executable path is unavailable.",
  invalidWorkingDirectory: "The fixture working directory is invalid.",
  invalidArguments: "The fixture arguments could not be encoded.",
  invalidEnvironment: "The fixture environment is invalid.",
  invalidLimits: "The fixture execution limits are invalid.",
  runtimeUnavailable: "The execution runtime is unavailable.",
  workspaceUnavailable: "Could not create a local disposable fixture workspace.",
  workspaceCleanupFailed: "Could not remove the disposable fixture workspace.",
  supervisionUnavailable: "Required Windows process supervision is unavailable.",
  spawnFailed: "The supervised fixture could not start.",
  waitFailed: "Could not read the fixture process status.",
  outputFailed: "Fixture output could not be fully captured.",
  cleanupUnverified: "Process-tree termination could not be verified.",
};

const pollIntervalMs = 120;

function advance(current: LabSnapshot | null, upcoming: LabSnapshot): LabSnapshot | null {
  if (!current || current.run.id !== upcoming.run.id || current.run.state === "finished") return current;
  if (upcoming.run.state === "running" && upcoming.run.elapsedMs < current.run.elapsedMs) return current;
  return upcoming;
}

function problem(error: unknown): string {
  return error instanceof Error ? error.message : "The fixture request failed.";
}

export function ExecutionLab() {
  const [fixtures, setFixtures] = useState<FixtureOption[] | null>(null);
  const [scenario, setScenario] = useState<Scenario | "">("");
  const [snapshot, setSnapshot] = useState<LabSnapshot | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [starting, setStarting] = useState(false);
  const [cancelling, setCancelling] = useState(false);
  const generation = useRef(0);

  useEffect(() => {
    let active = true;
    void listLabFixtures().then(
      (items) => {
        if (!active) return;
        setFixtures(items);
        setScenario(items[0].id);
      },
      (error) => {
        if (active) setNotice(problem(error));
      },
    );
    return () => {
      active = false;
      generation.current += 1;
    };
  }, []);

  const runningId = snapshot?.run.state === "running" ? snapshot.run.id : null;

  useEffect(() => {
    if (runningId === null) return;
    const id = runningId;
    const ticket = generation.current;
    let active = true;
    let timer: number;

    async function poll() {
      try {
        const update = await getLabRun(id);
        if (!active || ticket !== generation.current) return;
        setSnapshot((current) => advance(current, update));
        setNotice(null);
        if (update.run.state === "finished") return;
      } catch (error) {
        if (!active || ticket !== generation.current) return;
        setNotice(problem(error));
      }
      timer = window.setTimeout(() => void poll(), pollIntervalMs);
    }

    timer = window.setTimeout(() => void poll(), pollIntervalMs);
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, [runningId]);

  async function runFixture() {
    if (!scenario || starting || runningId !== null) return;
    const ticket = ++generation.current;
    setStarting(true);
    setCancelling(false);
    setSnapshot(null);
    setNotice(null);

    try {
      const started = await startLabFixture(scenario);
      if (generation.current === ticket) setSnapshot(started);
    } catch (error) {
      if (generation.current === ticket) setNotice(problem(error));
    } finally {
      if (generation.current === ticket) setStarting(false);
    }
  }

  async function cancelFixture() {
    if (runningId === null || cancelling) return;
    const ticket = generation.current;
    setCancelling(true);
    setNotice(null);
    try {
      const update = await cancelLabRun(runningId);
      if (generation.current === ticket) setSnapshot((current) => advance(current, update));
    } catch (error) {
      if (generation.current === ticket) setNotice(problem(error));
    } finally {
      if (generation.current === ticket) setCancelling(false);
    }
  }

  const busy = starting || runningId !== null;
  const state = starting ? "Starting" : runningId !== null
    ? cancelling ? "Cancelling" : "Running"
    : snapshot ? "Finished" : fixtures ? "Ready" : notice ? "Unavailable" : "Loading scenarios";
  const result = snapshot?.run.result;

  return (
    <section className="execution-lab project-card" aria-labelledby="lab-heading">
      <h2 id="lab-heading">Execution Lab</h2>
      <p>Development fixtures owned by HAVOC. Imported project commands remain suggestions.</p>
      <div className="execution-controls">
        <label htmlFor="fixture-scenario">Fixture scenario</label>
        <select id="fixture-scenario" disabled={!fixtures || busy} value={scenario}
          onChange={(event) => setScenario(fixtures?.find((item) => item.id === event.target.value)?.id ?? "")}>
          {!fixtures && <option value="">Choose a scenario</option>}
          {fixtures?.map((item) => <option key={item.id} value={item.id}>{item.label}</option>)}
        </select>
        <button type="button" className="retry" disabled={!fixtures || busy || !scenario}
          onClick={() => void runFixture()}>Run Fixture</button>
        <button type="button" disabled={runningId === null || cancelling}
          onClick={() => void cancelFixture()}>Cancel Run</button>
      </div>
      <p role="status" aria-label="Execution state">{state}</p>
      {notice && <p role="alert" className="project-error">{notice}</p>}
      {snapshot && (
        <>
          {snapshot.outcome && <p role="status" aria-label="Fixture result" className="fixture-result">{outcomes[snapshot.outcome]}</p>}
          <dl className="execution-details">
            <div><dt>Elapsed</dt><dd>{snapshot.run.elapsedMs} ms</dd></div>
            {result && <ResultDetails result={result} />}
          </dl>
          {result?.error && <p className="project-error">{errors[result.error] ?? "The fixture run encountered an error."}</p>}
          <div className="execution-streams">
            {snapshot.run.output.map((output) => <Output key={output.stream} output={output} />)}
          </div>
        </>
      )}
    </section>
  );
}

function ResultDetails({ result }: { result: ExecutionResult }) {
  return (
    <>
      <div><dt>Exit code</dt><dd>{result.exitCode ?? "Unavailable"}</dd></div>
      <div><dt>Termination reason</dt><dd>{reasons[result.reason]}</dd></div>
      <div><dt>Process-tree cleanup</dt><dd>{cleanup[result.cleanup]}</dd></div>
    </>
  );
}

function Output({ output }: { output: StreamOutput }) {
  const label = output.stream === "stdout" ? "Standard output" : "Standard error";
  return (
    <div className="execution-stream">
      <h3>{label}</h3>
      {output.truncated && <p className="project-error">Output truncated</p>}
      <pre aria-label={label} tabIndex={0}>{output.text || "No output"}</pre>
    </div>
  );
}
