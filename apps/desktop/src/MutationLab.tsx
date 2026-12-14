import { useEffect, useRef, useState } from "react";
import {
  authorizeMutation, cancelMutation, discardMutation, discoverProjectMutations,
  listMutationFixtures, mutationStatus, prepareMutation, startMutation,
  prepareImportedMutation, type UnittestDiscovery,
} from "./ipc";
import {
  fixtures, operators, type Discovery, type Fixture, type FixtureOption,
  type Mutation, type MutationView, type Observation, type Operator, type Verdict,
} from "./mutationContract";

const fixtureName = { python: "Python", javaScript: "JavaScript", typeScript: "TypeScript" };
const operatorName = {
  comparison: "Comparison", arithmetic: "Arithmetic", boolean: "Boolean",
  negateCondition: "Condition negation", booleanReturn: "Boolean return",
};
const verdictName: Record<Verdict, string> = {
  passed: "Passed", testFailed: "Test failed", killed: "Killed", survived: "Survived", invalid: "Invalid",
  timedOut: "Timed out", cancelled: "Cancelled", inconclusive: "Inconclusive", notRun: "Not run",
};
type Filter = Operator | "all";

function errorMessage(error: unknown) {
  if (typeof error === "string") return error;
  return "Could not verify mutation lab data from the desktop backend.";
}

export function MutationLab({ project }: { project: { root: string; name: string } | null }) {
  const [options, setOptions] = useState<FixtureOption[]>([]);
  const [fixture, setFixture] = useState<Fixture>("python");
  const [filter, setFilter] = useState<Filter>("all");
  const [selection, setSelection] = useState<string[]>([]);
  const [view, setView] = useState<MutationView>();
  const [busy, setBusy] = useState(false);
  const [importPreparing, setImportPreparing] = useState(false);
  const [preparationId, setPreparationId] = useState<string>();
  const [error, setError] = useState("");
  const generation = useRef(0);

  useEffect(() => {
    if (!importPreparing) return;
    let live = true;
    const timer = window.setInterval(() => {
      void mutationStatus().then((next) => {
        if (live && next.preparing) setPreparationId(next.preparing);
      }, () => {});
    }, 120);
    return () => { live = false; window.clearInterval(timer); };
  }, [importPreparing]);

  useEffect(() => {
    let live = true;
    void Promise.all([listMutationFixtures(), mutationStatus()]).then(([available, initial]) => {
      if (!live) return;
      setOptions(available);
      setSelection(available.find((option) => option.fixture === "python")?.candidates.map((edit) => edit.id) ?? []);
      setView(initial);
    }, (failure: unknown) => { if (live) setError(errorMessage(failure)); });
    return () => { live = false; generation.current += 1; };
  }, []);

  async function update(action: () => Promise<MutationView>) {
    const token = ++generation.current;
    setBusy(true);
    setError("");
    try {
      const next = await action();
      if (token === generation.current) setView(next);
    } catch (failure) {
      if (token === generation.current) setError(errorMessage(failure));
      try {
        const current = await mutationStatus();
        if (token === generation.current) setView(current);
      } catch {
        // Preserve the last verified state when the backend is unreachable.
      }
    } finally {
      if (token === generation.current) setBusy(false);
    }
  }

  useEffect(() => {
    if (!view?.progress || busy) return;
    let live = true;
    const token = generation.current;
    const timer = window.setTimeout(() => {
      void mutationStatus().then(
        (next) => { if (live && token === generation.current) setView(next); },
        (failure: unknown) => {
          if (!live || token !== generation.current) return;
          setError(errorMessage(failure));
          setView({ ...view });
        },
      );
    }, 400);
    return () => { live = false; window.clearTimeout(timer); };
  }, [view, busy]);

  const plan = view?.plan;
  const progress = view?.progress;
  const result = view?.result;
  const candidates = options.find((option) => option.fixture === fixture)?.candidates ?? [];
  const locked = busy || Boolean(progress);

  return (
    <section className="backend" aria-labelledby="mutation-heading">
      <h2 id="mutation-heading">Mutation Lab</h2>
      {project
        ? <ProjectMutations key={project.root} name={project.name} locked={locked || !view || Boolean(view.recoveryPending)}
          prepare={async (discovery, ids) => {
            setPreparationId(undefined);
            setImportPreparing(true);
            await update(() => prepareImportedMutation(discovery, ids));
            setImportPreparing(false);
          }} />
        : <p>Open a project to discover supported mutation candidates. Imported-project discovery is read-only.</p>}
      <h3>Isolated HAVOC fixtures</h3>
      <p>Run the built-in assertions against a baseline and selected single-edit mutants.</p>
      {error && <p role="alert">{error}</p>}
      {!view && !error && <p role="status">Loading mutation fixtures…</p>}
      {view?.recoveryPending && <p role="alert">Cleanup requires recovery. Use the Safety Lab to recover owned resources.</p>}
      <label htmlFor="mutation-fixture">Fixture </label>
      <select id="mutation-fixture" value={fixture} disabled={locked || options.length === 0}
        onChange={({ target }) => {
          const next = fixtures.find((option) => option === target.value);
          if (!next) return;
          setFixture(next);
          setSelection(options.find((option) => option.fixture === next)?.candidates.map((edit) => edit.id) ?? []);
        }}>
        {fixtures.map((option) => <option key={option} value={option}>{fixtureName[option]}</option>)}
      </select>
      <p><OperatorFilter id="fixture-operator" value={filter} onChange={setFilter} /></p>
      {candidates.filter((edit) => filter === "all" || edit.operator === filter).map((edit) => (
        <div key={edit.id}>
          <label><input type="checkbox" checked={selection.includes(edit.id)} disabled={locked}
            onChange={({ target }) => setSelection((prior) => target.checked ? [...prior, edit.id] : prior.filter((id) => id !== edit.id))} />
            {" "}{operatorName[edit.operator]} at {edit.path}:{edit.location.line}
          </label>
          <EditPreview edit={edit} />
        </div>
      ))}
      <button type="button" disabled={locked || !view || view.recoveryPending || selection.length === 0}
        onClick={() => void update(() => prepareMutation(fixture, selection))}>Prepare mutation plan</button>
      {busy && <p role="status">Updating mutation lab…</p>}
      {importPreparing && preparationId && <button type="button" onClick={() => {
        void cancelMutation(preparationId).catch((failure: unknown) => setError(errorMessage(failure)));
      }}>Cancel preparation</button>}
      {plan && (
        <>
          <h3>{plan.scope.kind === "imported" ? "Imported Python unittest" : fixtureName[plan.fixture]} experiment plan</h3>
          <dl className="versions">
            <div><dt>Mutants</dt><dd>{plan.mutants.length} selected, limit {plan.maxMutants}</dd></div>
            <div><dt>Baseline snapshot</dt><dd><code>{plan.baseline.id}</code></dd></div>
            <div><dt>Image</dt><dd style={{ overflowWrap: "anywhere" }}><code>{plan.tests.image.reference}</code></dd></div>
            <div><dt>Test command</dt><dd><code>{plan.scope.kind === "imported"
              ? `${plan.tests.executable} · HAVOC unittest runner · ${plan.tests.arguments.at(-1)}/test_*.py`
              : [plan.tests.executable, ...plan.tests.arguments].join(" ")}</code></dd></div>
            <div><dt>Network</dt><dd>Disabled</dd></div>
            <div><dt>Limits</dt><dd>{plan.tests.limits.cpuMillis} millicores, {plan.tests.limits.memoryMib} MiB memory,
              {" "}{plan.tests.limits.pids} processes, {plan.tests.limits.tmpMib} MiB temporary storage,
              {" "}{plan.tests.limits.outputBytes} bytes per stream, {plan.tests.limits.timeoutMs} ms per test,
              {" "}{plan.maxTotalMs} ms per batch</dd></div>
            <div><dt>Authorization</dt><dd>{view.authorization}</dd></div>
          </dl>
          <ul>{plan.mutants.map(({ diff }) => <li key={diff.mutation.id}><EditPreview edit={diff.mutation} /></li>)}</ul>
          <button type="button" disabled={locked} onClick={() => void update(() => authorizeMutation(plan.id))}>Request mutation approval</button>
          {" "}
          <button type="button" disabled={locked || view.authorization !== "approved"}
            onClick={() => void update(() => startMutation(plan.id))}>Start mutation experiment</button>
          {" "}
          <button type="button" disabled={locked} onClick={() => void update(() => discardMutation(plan.id))}>Discard mutation plan</button>
          {progress && <p role="status">
            {progress.baselineFinished ? `${progress.finished} of ${progress.total} mutants processed` : "Running isolated baseline"}
            {" "}<button type="button" disabled={busy} onClick={() => void update(() => cancelMutation(plan.id))}>Cancel mutation experiment</button>
          </p>}
        </>
      )}
      {result && (
        <div aria-label="Mutation experiment results">
          <h3>Baseline</h3>
          <Result observation={result.baseline} />
          {result.stop && <p>Batch stopped: {result.stop.replace(/[A-Z]/g, (letter) => ` ${letter.toLowerCase()}`)}.</p>}
          <h3>Mutation score</h3>
          <p>{result.score.percent === null ? "Unavailable" : `${result.score.percent.toFixed(1)}%`}
            {" "}({result.score.counts.killed} killed / {result.score.denominator} conclusive)</p>
          <p>Excluded: {result.score.counts.invalid} invalid, {result.score.counts.timedOut} timed out,
            {" "}{result.score.counts.cancelled} cancelled, {result.score.counts.inconclusive} inconclusive,
            {" "}{result.score.counts.notRun} not run.</p>
          <p>Cleanup: {result.cleanupVerified ? "Verified" : "Recovery required"}</p>
          <p>Surviving mutants may be equivalent or may reveal limitations in the assertions.</p>
          <ul>
            {result.mutants.map(({ diff, observation }) => (
              <li key={diff.mutation.id}>
                <EditPreview edit={diff.mutation} />
                <Result observation={observation} />
              </li>
            ))}
          </ul>
        </div>
      )}
    </section>
  );
}

function OperatorFilter({ id, value, onChange }: { id: string; value: Filter; onChange: (filter: Filter) => void }) {
  return <><label htmlFor={id}>Operator filter </label>
    <select id={id} value={value} onChange={({ target }) => onChange(operators.find((operator) => operator === target.value) ?? "all")}>
      <option value="all">All operators</option>
      {operators.map((operator) => <option key={operator} value={operator}>{operatorName[operator]}</option>)}
    </select></>;
}

function ProjectMutations({ name, locked, prepare }: {
  name: string; locked: boolean;
  prepare: (discovery: UnittestDiscovery, ids: string[]) => Promise<void>;
}) {
  const [report, setReport] = useState<Discovery>();
  const [filter, setFilter] = useState<Filter>("all");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [selected, setSelected] = useState<string[]>([]);
  const [configuration, setConfiguration] = useState<UnittestDiscovery>("projectRoot");
  const generation = useRef(0);
  useEffect(() => () => { generation.current += 1; }, []);

  async function discover() {
    const ticket = ++generation.current;
    setReport(undefined);
    setSelected([]);
    setError("");
    setBusy(true);
    try {
      const next = await discoverProjectMutations();
      if (ticket === generation.current && next) setReport(next);
    } catch (failure) {
      if (ticket === generation.current) setError(errorMessage(failure));
    } finally {
      if (ticket === generation.current) setBusy(false);
    }
  }

  return (
    <div>
      <h3>{name} · local project</h3>
      <button type="button" disabled={busy} onClick={() => void discover()}>Discover project mutations</button>
      {busy && <p role="status">Parsing eligible project sources…</p>}
      {error && <p role="alert">{error}</p>}
      {report && <>
        <p>{report.source.files.length ? `${report.source.files.length} supported files parsed.` : "No supported source files parsed."}
          {" "}{report.source.incomplete || report.truncated ? "Discovery was incomplete or reached a limit." : ""}</p>
        <OperatorFilter id="project-operator" value={filter} onChange={setFilter} />
        {report.candidates.length === 0 && <p>No supported mutations found.</p>}
        <ul>{report.candidates.filter((edit) => filter === "all" || edit.operator === filter)
          .map((edit) => <li key={edit.id}>
            {edit.language === "python" && <label><input type="checkbox" checked={selected.includes(edit.id)}
              disabled={locked || selected.length >= 6 && !selected.includes(edit.id)}
              onChange={({ target }) => setSelected((prior) => target.checked ? [...prior, edit.id] : prior.filter((id) => id !== edit.id))} />
              {" "}Select {edit.path}:{edit.location.line}:{edit.location.column}
            </label>}
            <EditPreview edit={edit} />
          </li>)}</ul>
        {report.candidates.some((edit) => edit.language === "python") && <>
          <label htmlFor="unittest-discovery">Unittest discovery </label>
          <select id="unittest-discovery" value={configuration} disabled={locked}
            onChange={({ target }) => setConfiguration(target.value === "testsDirectory" ? "testsDirectory" : "projectRoot")}>
            <option value="projectRoot">Project root (test_*.py)</option>
            <option value="testsDirectory">tests/ (test_*.py)</option>
          </select>
          <p>Use trusted, dependency-free Python development code.</p>
          <button type="button" disabled={locked || selected.length === 0 || report.source.incomplete}
            onClick={() => void prepare(configuration, selected)}>Prepare imported Python experiment</button>
        </>}
        {report.source.warnings.length > 0 && (
          <details><summary>Discovery warnings</summary>
            <ul>{report.source.warnings.map((warning, index) => (
              <li key={`${warning.path}-${index}`}>{warning.path || "Project root"}: {warning.issue.kind === "parse" ?
                warning.issue.detail.kind : warning.issue.kind}</li>
            ))}</ul>
          </details>
        )}
      </>}
    </div>
  );
}

function EditPreview({ edit }: { edit: Mutation }) {
  return (
    <details>
      <summary>{edit.path}:{edit.location.line}:{edit.location.column} · {operatorName[edit.operator]}</summary>
      <pre><code>{`- ${edit.original}\n+ ${edit.replacement}`}</code></pre>
    </details>
  );
}

function Result({ observation }: { observation: Observation }) {
  return (
    <p><strong>{verdictName[observation.verdict]}</strong> · {observation.reason}
      {observation.durationMs === null ? "" : ` ${observation.durationMs} ms.`}
      {observation.exitCode === null ? "" : ` Exit ${observation.exitCode}.`}
      {observation.evidence && <> <code>{observation.evidence}</code></>}
      {observation.cleanupVerified === false && " Cleanup requires recovery."}
    </p>
  );
}
