import { useEffect, useState } from "react";
import {
  authorizeMutation,
  cancelMutation,
  discardMutation,
  listMutationFixtures,
  mutationStatus,
  prepareMutation,
  startMutation,
  prepareImportedMutation, prepareNodeMutation,
  type UnittestDiscovery,
} from "./ipc";
import {
  fixtures,
  operators,
  importRestrictionText,
  type DiscoveryScope,
  type ImportRestriction,
  type Fixture,
  type FixtureOption,
  type Mutation,
  type Observation,
  type Operator,
  type Verdict,
} from "./mutationContract";

const fixtureName = { python: "Python", javaScript: "JavaScript", typeScript: "TypeScript" };
const operatorName = {
  comparison: "Comparison",
  arithmetic: "Arithmetic",
  boolean: "Boolean",
  negateCondition: "Condition negation",
  booleanReturn: "Boolean return",
};
const verdictName: Record<Verdict, string> = {
  passed: "Passed",
  testFailed: "Test failed",
  killed: "Detected by tests (killed)",
  survived: "Missed by tests (survived)",
  invalid: "Invalid",
  timedOut: "Timed out",
  cancelled: "Cancelled",
  inconclusive: "Not enough evidence (inconclusive)",
  notRun: "Not run",
};
type Filter = Operator | "all";

import { useRun, Review, type Dock } from "./Run";
import { Diff } from "./Analysis";

export function MutationLab({
  project,
  selected = [],
  sourceScope,
  restriction,
  edit,
  dock = {},
}: {
  project: { name: string; root: string; projectId?: string | null } | null;
  selected?: Mutation[];
  sourceScope?: DiscoveryScope;
  restriction?: ImportRestriction | null;
  edit?: () => void;
  dock?: Dock;
}) {
  const { view, result, busy, canPrepare, action, message, fail, again } = useRun(
    mutationStatus,
    discardMutation,
    cancelMutation,
    dock,
  );
  const plan = view?.plan,
    progress = view?.progress;
  const [options, setOptions] = useState<FixtureOption[]>([]);
  const [fixture, setFixture] = useState<Fixture>("python");
  const [filter, setFilter] = useState<Filter>("all");
  const [selection, setSelection] = useState<string[]>([]);
  const [config, configure] = useState<UnittestDiscovery>("projectRoot");
  useEffect(() => {
    let live = true;
    void listMutationFixtures().then(
      (values) => {
        if (!live) return;
        setOptions(values);
        setSelection(
          values
            .find((v) => v.fixture === "python")
            ?.candidates.slice(0, 6)
            .map((m) => m.id) ?? [],
        );
      },
      (e) => {
        if (live) fail(e);
      },
    );
    return () => {
      live = false;
    };
  }, []);
  const candidates = options.find((o) => o.fixture === fixture)?.candidates ?? [];
  useEffect(() => {
    configure("projectRoot");
  }, [project?.root]);
  const locked = !!busy;
  const node = selected.some(m => m.language === "javaScript" || m.language === "typeScript");
  const prepareReason = restriction ? importRestrictionText[restriction]
    : view?.recoveryPending ? "Recover pending isolation resources first."
    : !canPrepare ? "Preparation is unavailable while another operation is active or the isolation provider is unavailable."
    : !selected.length || !project?.projectId || !sourceScope
      ? "Select eligible mutations from the active discovery scope." : "";
  return (
    <section className="stack">
      {message}
      {!view && <p role="status">Loading mutation fixtures…</p>}
      {!plan && !result && (
        <>
          <h2>Configure · Test coverage</h2>
          <p>Linux containers · pinned image · no external network or original source mounts.</p>
          {project ? (
            <>
              <code>{project.root}</code>
              {sourceScope && <p>Mutation discovery scope {sourceScope.kind === "project" ? "· Entire project" : "· " + sourceScope.path}</p>}
              {node ? <p>node:test runs the detected test files in one isolated container per stage. Trusted tests share the runner process. TypeScript types are stripped without type checking.</p> : <>
              <p>
                Use trusted Python code and approved wheel publishers. Project code shares the runner interpreter. A baseline must verify comparable unittest
                execution.
              </p>
              <label>
                Unittest discovery
                <select
                  disabled={locked}
                  value={config}
                  onChange={(e) =>
                    configure(e.target.value === "projectRoot" ? "projectRoot" : "testsDirectory")
                  }
                >
                  <option value="projectRoot">Project root (test_*.py)</option>
                  <option value="testsDirectory">tests/ (test_*.py)</option>
                </select>
              </label></>}
              <div className="row">
                {selected.length} selected
                <button disabled={locked} onClick={edit}>
                  Edit Selection
                </button>
                <button
                  className="primary"
                  disabled={Boolean(prepareReason)}
                  aria-describedby={prepareReason ? "prepare-imported-reason" : undefined}
                  onClick={() => {
                    if (!project.projectId || !sourceScope || prepareReason) return;
                    const id = project.projectId;
                    void action("Preparing", () => node ? prepareNodeMutation(selected.map(m=>m.id),id,sourceScope) : prepareImportedMutation(config, selected.map(m => m.id), id, sourceScope));
                  }}
                >
                  Prepare Experiment
                </button>
              </div>
              {prepareReason && <small id="prepare-imported-reason">{prepareReason}</small>}
              {selected.map((m) => (
                <EditPreview key={m.id} edit={m} />
              ))}
            </>
          ) : (
            <>
              <h3>HAVOC diagnostic fixtures</h3>
              <label htmlFor="mutation-fixture">Fixture </label>
              <select
                id="mutation-fixture"
                value={fixture}
                disabled={locked || options.length === 0}
                onChange={({ target }) => {
                  const next = fixtures.find((option) => option === target.value);
                  if (!next) return;
                  setFixture(next);
                  setSelection(
                    options
                      .find((option) => option.fixture === next)
                      ?.candidates.slice(0, 6)
                      .map((edit) => edit.id) ?? [],
                  );
                }}
              >
                {fixtures.map((option) => (
                  <option key={option} value={option}>
                    {fixtureName[option]}
                  </option>
                ))}
              </select>
              <p>
                <OperatorFilter id="fixture-operator" value={filter} onChange={setFilter} />
              </p>
              {candidates
                .filter((edit) => filter === "all" || edit.operator === filter)
                .map((edit) => (
                  <div key={edit.id}>
                    <label>
                      <input
                        type="checkbox"
                        checked={selection.includes(edit.id)}
                        disabled={locked || (selection.length >= 6 && !selection.includes(edit.id))}
                        onChange={({ target }) =>
                          setSelection((prior) =>
                            target.checked ? [...prior, edit.id] : prior.filter((id) => id !== edit.id),
                          )
                        }
                      />{" "}
                      {operatorName[edit.operator]} at {edit.path}:{edit.location.line}
                    </label>
                    <EditPreview edit={edit} />
                  </div>
                ))}
              <button
                type="button"
                className="primary"
                disabled={!canPrepare || !selection.length || selection.length > 6}
                onClick={() => void action("Preparing", () => prepareMutation(fixture, selection))}
              >
                Prepare mutation plan
              </button>
            </>
          )}
        </>
      )}
      {plan && (
        <>
          <Review plan={plan} authorization={view.authorization} />
          <h3>
            {plan.node ? "Imported node:test" : plan.scope.kind === "imported" ? "Imported Python unittest" : fixtureName[plan.fixture]} experiment
            plan
          </h3>
          <dl className="facts">
            <div>
              <dt>Mutants</dt>
              <dd>
                {plan.mutants.length} selected, limit {plan.maxMutants}
              </dd>
            </div>
            <div>
              <dt>Baseline snapshot</dt>
              <dd>
                <code>{plan.baseline.id}</code>
              </dd>
            </div>
            <div>
              <dt>Image</dt>
              <dd style={{ overflowWrap: "anywhere" }}>
                <code>{plan.tests.image.reference}</code>
                {plan.wheels && <>
                  <p>Runtime {plan.wheels.version} / {plan.wheels.adapter}</p>
                  <p>Manifest {plan.wheels.manifest}</p>
                  <p>Lock {plan.wheels.lock}</p>
                  <p>Input {plan.wheels.identity.inputDigest}</p>
                  <p>Read-only payload {plan.wheels.identity.payloadDigest}</p>
                </>}
              </dd>
            </div>
            <div>
              <dt>Test command</dt>
              <dd>
                <code>
                  {plan.node ? "node:test / " + plan.node.files.join(", ") : plan.scope.kind === "imported"
                    ? `${plan.tests.executable} · HAVOC unittest runner · ${plan.tests.arguments.at(-1)}/test_*.py`
                    : [plan.tests.executable, ...plan.tests.arguments].join(" ")}
                </code>
              </dd>
            </div>
            <div>
              <dt>Network</dt>
              <dd>Disabled</dd>
            </div>
            <div>
              <dt>Limits</dt>
              <dd>
                {plan.tests.limits.cpuMillis} millicores, {plan.tests.limits.memoryMib} MiB memory,{" "}
                {plan.tests.limits.pids} processes, {plan.tests.limits.tmpMib} MiB temporary storage,{" "}
                {plan.tests.limits.outputBytes} bytes per stream, {plan.tests.limits.timeoutMs} ms per test,{" "}
                {plan.maxTotalMs} ms per batch
              </dd>
            </div>
            <div>
              <dt>Authorization</dt>
              <dd>{view.authorization}</dd>
            </div>
          </dl>
          {plan.mutants.map(({ diff }) => (
            <Diff key={diff.mutation.id} edit={diff.mutation} />
          ))}
          {!progress && (
            <div className="row">
              <button
                disabled={!!busy || view?.authorization === "approved"}
                onClick={() => void action("Authorizing", () => authorizeMutation(plan.id))}
              >
                Request mutation approval
              </button>
              <button
                className="primary"
                disabled={!!busy || view?.authorization !== "approved" || dock.blocked}
                onClick={() => void action("Starting", () => startMutation(plan.id))}
              >
                Start mutation experiment
              </button>
              <button
                disabled={!!busy}
                onClick={() => void action("Discarding", () => discardMutation(plan.id))}
              >
                Discard mutation plan
              </button>
            </div>
          )}
        </>
      )}
      {result && (
        <>
          <h2>Results · Test coverage</h2>
          <code>{result.id}</code>
          {dock.results?.(result.id, again)}
          <div className="stack" aria-label="Mutation experiment results">
            <h3>Original code check</h3>
            <Result observation={result.baseline} />
            {result.stop && (
              <p>Batch stopped: {result.stop.replace(/[A-Z]/g, (letter) => ` ${letter.toLowerCase()}`)}.</p>
            )}
            <h3>Mutation detection rate</h3><small>Measures detection of selected changes, not line or branch coverage.</small>
            <p>
              {!result.score.denominator || result.score.percent === null ? "Unavailable" : `${result.score.percent.toFixed(1)}%`} (
              {result.score.counts.killed} detected / {result.score.denominator} conclusive)
            </p>
            <p>{result.score.counts.survived} missed</p>
            <p>
              Excluded: {result.score.counts.invalid} invalid, {result.score.counts.timedOut} timed out,{" "}
              {result.score.counts.cancelled} cancelled, {result.score.counts.inconclusive} inconclusive,{" "}
              {result.score.counts.notRun} not run.
            </p>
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
        </>
      )}
    </section>
  );
}
function OperatorFilter({
  id,
  value,
  onChange,
}: {
  id: string;
  value: Filter;
  onChange: (filter: Filter) => void;
}) {
  return (
    <>
      <label htmlFor={id}>Operator filter </label>
      <select
        id={id}
        value={value}
        onChange={({ target }) => onChange(operators.find((operator) => operator === target.value) ?? "all")}
      >
        <option value="all">All operators</option>
        {operators.map((operator) => (
          <option key={operator} value={operator}>
            {operatorName[operator]}
          </option>
        ))}
      </select>
    </>
  );
}

function EditPreview({ edit }: { edit: Mutation }) {
  return (
    <details>
      <summary>
        {edit.path}:{edit.location.line}:{edit.location.column} · {operatorName[edit.operator]}
      </summary>
      <pre className="source-text">
        <code>{`- ${edit.original}\n+ ${edit.replacement}`}</code>
      </pre>
    </details>
  );
}

function Result({ observation }: { observation: Observation }) {
  return (
    <p>
      <strong>{verdictName[observation.verdict]}</strong> · {observation.reason}
      {observation.durationMs === null ? "" : ` ${observation.durationMs} ms.`}
      {observation.exitCode === null ? "" : ` Exit ${observation.exitCode}.`}
      {observation.evidence && (
        <>
          {" "}
          <code>{observation.evidence}</code>
        </>
      )}
      {observation.cleanupVerified === false && " Cleanup requires recovery."}
    </p>
  );
}
