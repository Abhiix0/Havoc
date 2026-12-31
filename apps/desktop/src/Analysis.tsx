import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { Choices, Empty, Facts, Panel, words } from "./Ghost";
import { Capabilities } from "./Overview";
import { ProjectIntelligence } from "./ProjectIntelligence";
import type { ProjectReport } from "./projectContract";
import { isDiscoverableSource, type OpenTab } from "./workspace";
import { discoverProjectMutations, readSource } from "./ipc";
import { importRestrictionText, operators, type Discovery, type DiscoveryScope, type Mutation } from "./mutationContract";
import "./analysis.css";
import { Dependencies } from "./Dependencies";

export function Diff({ edit, projectId }: { edit: Mutation; projectId?: string | null }) {
  const [verified, store] = useState<{id: string; project: string; before: string; after: string}>();
  useEffect(() => {
    if (!projectId) return;
    let live = true;
    void readSource(projectId, edit.path).then(data => {
      if (!live || data.file.sha256 !== edit.sourceHash) return;
      const bytes = new TextEncoder().encode(data.content);
      const decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
      if (edit.range.end > bytes.length ||
          decoder.decode(bytes.subarray(edit.range.start, edit.range.end)) !== edit.original) return;
      const before = decoder.decode(bytes.subarray(0, edit.range.start)).split("\n").slice(-3).join("\n").slice(-600);
      const after = decoder.decode(bytes.subarray(edit.range.end)).split("\n").slice(0, 3).join("\n").slice(0, 600);
      store({id: edit.id, project: projectId, before, after});
    }).catch(() => { /* Stored expressions remain available when context cannot be verified. */ });
    return () => { live = false; };
  }, [edit, projectId]);
  const context = verified?.id === edit.id && verified.project === projectId ? verified : undefined;
  return (
    <div className="stack">
      <h2>
        {edit.path} · {edit.location.line}:{edit.location.column}
      </h2>
      <small>{context ? "Context from current source matching the recorded SHA-256." : "Stored mutation expressions. Surrounding source is unavailable."}</small>
      <div className="diff">
        <section aria-label="Original">
          <h3>Original</h3>
          <pre className="source-text"><code>{context?.before}<mark>{edit.original}</mark>{context?.after}</code></pre>
        </section>
        <section aria-label="Mutated">
          <h3>Mutated</h3>
          <pre className="source-text"><code>{context?.before}<mark>{edit.replacement}</mark>{context?.after}</code></pre>
        </section>
      </div>
      <Facts
        values={{
          Operator: words(edit.operator),
          Mutation: <code>{edit.id}</code>,
          "Source SHA-256": <code>{edit.sourceHash}</code>,
        }}
      />
    </div>
  );
}

function syntax(line: string) {
  const tokens = line.split(
    /(#.*|\/\/.*|"[^"]*"|'[^']*'|\b(?:def|class|const|function|let|return|export|async|await|import|from|if|else|elif|for|in|while|try|except|throw|true|false|True|False|None|assert|\d+)\b)/g,
  );
  return tokens.map((token, i) =>
    i % 2 ? (
      <span
        key={i}
        className={/^(#|\/\/)/.test(token) ? "muted" : /^["'0-9]/.test(token) ? "attention" : "recovery"}
      >
        {token}
      </span>
    ) : (
      token
    ),
  );
}
export function Source({
  project,
  path,
  scan,
  open,
}: {
  project: ProjectReport;
  path: string;
  scan?: Discovery;
  open: OpenTab;
}) {
  const [attempt, retry] = useState(0);
  const projectId = project.projectId ?? "";
  const requestKey = JSON.stringify([projectId, path, attempt]);
  const [result, setResult] = useState<{
    key: string;
    data?: Awaited<ReturnType<typeof readSource>>;
    error?: string;
  }>();
  const current = result?.key === requestKey ? result : undefined;
  const data = current?.data;
  const [query, search] = useState("");
  const [page, paginate] = useState(0);
  const [note, notify] = useState("");
  useEffect(() => {
    let live = true;
    void readSource(projectId, path).then(
      (data) => {
        if (live) setResult({ key: requestKey, data });
      },
      (error: unknown) => {
        if (live) setResult({
          key: requestKey,
          error: error instanceof Error ? error.message : "File inspection failed.",
        });
      },
    );
    return () => {
      live = false;
    };
  }, [projectId, path, requestKey]);
  const edits = scan?.candidates.filter((m) => m.path === path) ?? [];
  if (!data)
    return (
      <div className="stack">
        <h2>{path}</h2>
        {current?.error ? (
          <>
            <p role="alert">{current.error}</p>
            <button onClick={() => retry(n => n + 1)}>Retry inspection</button>
          </>
        ) : (
          <p role="status">Loading read-only source…</p>
        )}
      </div>
    );
  const lines = data.content.split("\n");
  const pageSize = 500;
  const needle = query.toLowerCase();
  const matches = lines.map((line, i) => ({ line, n: i + 1 }))
    .filter(({ line }) => line.toLowerCase().includes(needle));
  const currentPage = Math.min(page, Math.max(0, Math.ceil(matches.length / pageSize) - 1));
  const visible = matches.slice(currentPage * pageSize, (currentPage + 1) * pageSize);
  return (
    <div className="stack">
      <h2>{path}</h2>
      <div className="row">
        <input
          type="search"
          placeholder="Find in source"
          aria-label="Find in source"
          value={query}
          onChange={(e) => { search(e.target.value); paginate(0); }}
        />
        <button
          onClick={() =>
            void navigator.clipboard.writeText(data.content).then(
              () => notify("Copied"),
              () => notify("Copy unavailable"),
            )
          }
        >
          Copy source
        </button>
        <small>
          {matches.length} {query ? "matching lines" : "lines"} · {data.file.bytes} bytes · Read only {note}
        </small>
      </div>
      {matches.length > pageSize && (
        <div className="row" aria-label="Source page">
          <button disabled={currentPage === 0} onClick={() => paginate(currentPage - 1)}>Previous lines</button>
          <span>Page {currentPage + 1} of {Math.ceil(matches.length / pageSize)}</span>
          <button disabled={(currentPage + 1) * pageSize >= matches.length}
            onClick={() => paginate(currentPage + 1)}>Next lines</button>
        </div>
      )}
      {edits.some((m) => m.sourceHash !== data.file.sha256) && (
        <p className="attention">Discovery is stale. Rediscover to refresh markers.</p>
      )}
      <div className="source">
        {visible.map(({ line, n }) => (
          <div key={n}>
            <span className="gutter">{n}</span>
            <code>{data.file.language ? syntax(line) : line}</code>
            {edits
              .filter((m) => m.sourceHash === data.file.sha256 && m.location.line === n)
              .map((m) => (
                <button key={m.id} onClick={() => open({ type: "Diff", edit: m })}>
                  {words(m.operator)} · {m.location.column}
                </button>
              ))}
          </div>
        ))}
      </div>
      {!visible.length && <Empty>No matching lines.</Empty>}
    </div>
  );
}

export const sections = ["Intelligence", "Source", "Test Candidates", "Mutations"] as const;
export type Section = (typeof sections)[number];
export function Analysis({
  project,
  section,
  choose,
  scan,
  scope,
  changeScope,
  discovered,
  selected,
  select,
  open,
  transfer,
  inspect,
  locked,
  recoveryBlocked = false,
}: {
  project: ProjectReport;
  section: Section;
  choose: (value: Section) => void;
  scan?: Discovery;
  scope: DiscoveryScope;
  changeScope: (value: DiscoveryScope) => void;
  discovered: (value?: Discovery) => void;
  selected: Mutation[];
  select: (value: Mutation[]) => void;
  open: OpenTab;
  transfer: () => void;
  inspect: (node: ReactNode) => void;
  locked: boolean;
  recoveryBlocked?: boolean;
}) {
  const [busy, wait] = useState(false);
  const [error, fail] = useState("");
  const [filter, filterBy] = useState("");
  const [query, search] = useState("");
  const [source, find] = useState("");
  const tests = project.intelligence.candidates.filter((c) => c.kind === "test");
  const files = project.entries.filter(
    (e) =>
      e.kind === "file" && e.path.toLowerCase().includes(source.toLowerCase()),
  );
  const visible =
    scan?.candidates.filter(
      (m) =>
        (!filter || m.operator === filter) &&
        [m.path, m.id, m.original, m.replacement].join(" ").toLowerCase().includes(query.toLowerCase()),
    ) ?? [];
  const ids = new Set(selected.map((m) => m.id));
  const eligible = new Set(scan?.selectableIds);
  const selectable = visible.filter((m) => eligible.has(m.id) && !ids.has(m.id));
  const projectRestriction = scan?.restriction ? importRestrictionText[scan.restriction] : "";
  const operationRestriction = locked ? "An experiment or prepared plan is active."
    : recoveryBlocked ? "Resolve pending resource recovery before preparing another experiment." : "";
  const configureReason = operationRestriction || projectRestriction ||
    (!selected.length ? "Select eligible mutations from the current scope." : "");
  const bulkReason = operationRestriction || projectRestriction ||
    (selected.length >= 6 ? "The six-mutation selection limit has been reached."
      : !selectable.length ? "No additional eligible candidates are visible." : "");
  const request = useRef(0);
  useLayoutEffect(() => {
    wait(false);
    fail("");
    return () => { request.current += 1; };
  }, [project, scope]);
  async function discover(preference?: "unittest"|"nodeTest") {
    const generation = ++request.current;
    discovered();
    wait(true);
    fail("");
    try {
      const value = await discoverProjectMutations(project.projectId ?? "", scope, preference);
      if (generation !== request.current) return;
      if (value) discovered(value);
      else fail("The project changed during discovery. Select a scope and retry.");
    } catch (reason) {
      if (generation === request.current) {
        fail(reason === "busy"
          ? "A project operation is still running. Retry this scope when it finishes."
          : reason === "differentProject"
            ? "The selected project changed. Select a scope in the active project."
            : "This scope could not be discovered. Check the selected path and retry.");
      }
    } finally {
      if (generation === request.current) wait(false);
    }
  }
  return (
    <div className="stack">
      <Choices label="Analysis sections" items={sections} value={section} onChange={choose} />
      {section === "Intelligence" && (
        <>
          <Capabilities project={project} />
          <ProjectIntelligence report={project} />
        </>
      )}
      {section === "Source" && (
        <>
          <input
            type="search"
            aria-label="Filter source files"
            placeholder="Filter source files"
            value={source}
            onChange={(e) => find(e.target.value)}
          />
          {files.map((file) => (
            <button
              className="file quiet"
              key={file.path}
              onClick={() => open({ type: "Source", path: file.path })}
            >
              {file.path}
            </button>
          ))}
          {!files.length && <Empty>No matching supported file names in the scanned tree.</Empty>}
        </>
      )}
      {section === "Test Candidates" && (
        <>
          <p>
            Detection is unverified. Python unittest with no dependencies or verified offline wheels and test_*.py at the root or in
            tests/ can be prepared for Linux containers with external networking disabled. node:test supports JS and erasable TypeScript without JSX.
          </p>
          <p>For HTTP applications, select Imported application in Experiments under Runtime Chaos. No test suite is required.</p>
          {project.projectId && <Dependencies invalidate={() => { request.current++; wait(false); discovered(); }} key={project.projectId} projectId={project.projectId} locked={locked} />}
          {!tests.length && <Empty>No candidate detected.</Empty>}
          {tests.map((c, i) => (
            <Panel key={i} title={c.name + " · " + c.confidence}>
              {c.evidence.map((e, j) => (
                <p key={j}>
                  <code>{e.path}</code> · {e.detail}
                </p>
              ))}
            </Panel>
          ))}
        </>
      )}
      {section === "Mutations" && (
        <>
          <label className="row">
            Discovery scope
            <select disabled={locked} value={scope.kind === "project" ? "" : scope.path}
              onChange={(event) => {
                const entry = project.entries.find(({path}) => path === event.target.value);
                changeScope(entry ? {kind: entry.kind === "directory" ? "directory" : "file", path: entry.path} : {kind: "project"});
              }}>
              <option value="">Entire project</option>
              {project.entries.filter(e => e.kind === "directory" || isDiscoverableSource(e.path)).map(e => (
                <option key={e.path} value={e.path}>{e.kind === "directory" ? "Directory" : "File"} · {e.path}</option>
              ))}
            </select>
          </label>
          <div className="row selectionTools">
            <button className="primary" disabled={busy || locked} onClick={() => void discover()}>
              {scope.kind === "project" ? "Discover project mutations" : "Discover " + scope.kind + " mutations"}
            </button>
            <span>{selected.length} / 6 selected</span>
            <button
              disabled={Boolean(configureReason)}
              aria-describedby={configureReason ? "configure-mutation-reason" : undefined}
              onClick={transfer}
            >
              Review experiment
            </button>
          </div>
          <small>
            Selectable mutations can be configured for preparation. Rust checks the full execution snapshot and revalidates each selection.
          </small>
          {configureReason && <small id="configure-mutation-reason">{configureReason}</small>}
          {busy && <progress aria-label="Parsing eligible project sources" />}
          {error && <p role="alert">{error}</p>}
          {scan && (
            <>
              <p>
                {scan.scope.kind === "project" ? "Project" : words(scan.scope.kind) + " · " + scan.scope.path}
                {" · "}{scan.source.attemptedFiles} attempted · {scan.source.files.length} parsed
                {" · "}{scan.source.skippedFiles} skipped · {scan.source.bytesInspected} bytes inspected
                {" · "}{scan.candidates.length} valid candidates retained
              </p>
              {scan.profiles?.map(p => {
                const active = p.runner === (scan.runner ? "node:test" : "unittest");
                return <div key={p.runner}>
                  <strong>{p.runner}{active && " (selected)"}</strong> {words(p.state)} {p.extensions} {p.reason}
                  {p.evidence.map(path => <code key={path}> {path} </code>)}
                  {p.action === "dependencies" && <button onClick={() => choose("Test Candidates")}>Set up dependencies</button>}
                  {!active && p.action === "select" && <button disabled={locked || busy} onClick={() => discover(p.runner === "node:test" ? "nodeTest" : "unittest")}>Use {p.runner}</button>}
                </div>;
              })}
              {scan.truncated && <p className="attention">Candidate list truncated. Additional valid candidates were confirmed.</p>}
              {scan.source.exhausted.length > 0 && (
                <p className="attention">Coverage unknown. Limits reached for {scan.source.exhausted.map(words).join(", ")}.</p>
              )}
              {scan.source.rejected && <p className="attention">Partial coverage. Some entries could not be inspected.</p>}
              {!scan.source.incomplete && <p>Source scan complete within the selected scope.</p>}
              {!scan.candidates.length && <Empty>No valid mutation candidates retained for this scope.</Empty>}
              {scan.source.warnings.map((w, i) => (
                <p key={i} className="attention">
                  {w.path} · {w.issue.kind === "parse" ? w.issue.detail.kind : w.issue.kind}
                </p>
              ))}
              <div className="row">
                <input
                  type="search"
                  aria-label="Find mutations"
                  placeholder="Path, ID or expression"
                  value={query}
                  onChange={(e) => search(e.target.value)}
                />
                <select aria-label="Operator" value={filter} onChange={(e) => filterBy(e.target.value)}>
                  <option value="">All operators</option>
                  {operators.map((o) => (
                    <option key={o} value={o}>
                      {words(o)}
                    </option>
                  ))}
                </select>
                <button
                  disabled={Boolean(bulkReason)}
                  aria-describedby={bulkReason ? "select-visible-reason" : undefined}
                  onClick={() => select([...selected, ...selectable].slice(0, 6))}
                >
                  Select visible (up to 6)
                </button>
                <button disabled={Boolean(bulkReason)}
                  onClick={() => select([...selected, ...recommend(selectable)].slice(0, 6))}>
                  Recommend up to 3 (variety, not risk)
                </button>
                <button disabled={locked || !selected.length} onClick={() => select([])}>
                  Clear
                </button>
              </div>
              {bulkReason && <small id="select-visible-reason">{bulkReason}</small>}
              {!visible.length && <Empty>No matching candidates.</Empty>}
              {visible.map((edit) => {
                const reason = operationRestriction ||
                  (!eligible.has(edit.id) && edit.language !== "python" ? "Inspectable only. This candidate requires a compatible verified runner." :
                    !eligible.has(edit.id) ? projectRestriction || "Rediscover this candidate in the active scope." :
                    !ids.has(edit.id) && selected.length >= 6 ? "The six-mutation selection limit has been reached." : "");
                return (
                <div key={edit.id} className="row candidate">
                  <input
                    type="checkbox"
                    aria-label={`Select ${edit.path}:${edit.location.line}:${edit.location.column} (${edit.id})`}
                    checked={ids.has(edit.id)}
                    disabled={Boolean(reason)}
                    aria-describedby={reason ? "eligibility-" + edit.id : undefined}
                    onChange={(e) =>
                      select(e.target.checked ? [...selected, edit] : selected.filter((m) => m.id !== edit.id))
                    }
                  />
                  <button className="quiet file" onClick={() => inspect(<Diff edit={edit} projectId={project.projectId} />)}>
                    {question(edit)}<br />{edit.path}:{edit.location.line}:{edit.location.column} · {words(edit.operator)}
                    <code>
                      {edit.original} → {edit.replacement}
                    </code>
                  </button>
                  <button onClick={() => open({ type: "Diff", edit })}>View diff</button>
                  {reason && <small id={"eligibility-" + edit.id}>{reason}</small>}
                </div>
                );
              })}
            </>
          )}
        </>
      )}
    </div>
  );
}

function question(edit: Mutation) {
  switch (edit.operator) {
    case "comparison": return /[<>]/.test(edit.original) ? "Do tests check this boundary?" : "Do tests catch a different comparison?";
    case "arithmetic": return "Would tests catch a wrong calculation?";
    case "boolean": return "Would tests catch a changed truth value?";
    case "negateCondition": return "Would tests catch the opposite decision?";
    case "booleanReturn": return "Would tests catch an unexpected return value?";
    default: return "Would tests catch this change?";
  }
}

export function recommend(items: Mutation[]) {
  const pool = [...new Map(items.map(m => [m.id, m])).values()].sort((a,b) =>
    a.path.localeCompare(b.path, "en") || a.range.start - b.range.start || a.id.localeCompare(b.id, "en"));
  const picks: Mutation[] = [];
  const variety = (m: Mutation) => Number(!picks.some(p => p.operator === m.operator)) +
    Number(!picks.some(p => p.path === m.path));
  while (pool.length && picks.length < 3) {
    const next = pool.reduce((a,b) => variety(b) > variety(a) ? b : a);
    picks.push(next);
    pool.splice(pool.indexOf(next), 1);
  }
  return picks;
}
