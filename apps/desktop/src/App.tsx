import {useAgent} from "./AgentSettings";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { getAppInfo, experimentRecovery, isolationStatus, recoverIsolation, type AppInfo } from "./ipc";
import type { RecoveryView } from "./experimentContract";
import type { IsolationView } from "./isolationContract";
import { Brand, Choices, Empty, Facts, Splitter } from "./Ghost";
import { Icon, screens, tabId, tabName, Tree, useLayout, type DocumentTab, type Screen } from "./workspace";
import { useProject } from "./useProject";
import { Analysis, Source, Diff, type Section } from "./Analysis";
import type { Discovery, DiscoveryScope, Mutation } from "./mutationContract";
import { MutationLab } from "./MutationLab";
import { RuntimeLab } from "./RuntimeLab";
import { ExperimentHistory } from "./ExperimentHistory";
import { Overview, Welcome, rememberProject } from "./Overview";
import type { Activity } from "./Run";
import { Evidence, InvestigationReport } from "./InvestigationReport";
import { Settings } from "./Settings";
import "./shell.css";

const panels = ["Output", "Problems", "Lifecycle", "Recovery"] as const;
type Bottom = (typeof panels)[number];
const activities = screens.filter((s) => s !== "Welcome");

export function App() {
  const { prefs: p, change, width, error: prefError } = useLayout();
  const [settingsTarget, targetSettings] = useState<"Environment" | "MCP Integration">();
  const [screen, show] = useState<Screen>("Welcome");
  const [tabs, setTabs] = useState<DocumentTab[]>([]);
  const [active, activate] = useState("");
  const current = tabs.find((t) => tabId(t) === active);
  const [bottom, selectBottom] = useState<Bottom>("Output");
  const [info, connect] = useState<AppInfo | null>();
  const [attempt, retry] = useState(0);
  const [isolation, setIsolation] = useState<IsolationView>();
  const [recovery, setRecovery] = useState<RecoveryView>();
  const [issue, setIssue] = useState("");
  const [checking, check] = useState(false);
  const diagnostics = useRef(0);
  const project = useProject();
  const { state } = project;
  const [lastReport, retain] = useState(state.report);
  const report = state.status === "idle" || state.status === "error" ? null : (state.report ?? lastReport);
  const [peek, setPeek] = useState<"explorer" | "inspector">();
  const [history, readHistory] = useState<ReactNode>();
  const [reading, readFinding] = useState<ReactNode>();
  const [context, inspect] = useState<ReactNode>();
  const [section, choose] = useState<Section>("Intelligence");
  const [scope, setScope] = useState<DiscoveryScope>({kind: "project"});
  function changeScope(value: DiscoveryScope) {
    setScope(value);
    discovered();
  }
  function exploreScope(value: DiscoveryScope) {
    changeScope(value);
    choose("Mutations");
    go("Analysis");
  }
  const [scan, setScan] = useState<Discovery>();
  const [selected, select] = useState<Mutation[]>([]);
  function discovered(value?: Discovery) {
    setScan(value);
    select([]);
    inspect(undefined);

  }
  const [investigation, selectInvestigation] = useState<string>();
  const [latest, setLatest] = useState<string>();
  function findings(id: string) {
    selectInvestigation(id);
    go("Findings");
  }
  const [mutation, publishMutation] = useState<Activity>();
  const [runtime, publishRuntime] = useState<Activity>();
  const modes = ["Source Mutation", "Runtime Chaos"] as const;
  const [mode, setMode] = useState<(typeof modes)[number]>("Source Mutation");
  const [reset, draft] = useState(0);
  const job = mutation?.locked
    ? mutation
    : runtime?.locked
      ? runtime
      : mode === "Source Mutation"
        ? mutation
        : runtime;
  useEffect(() => {
    if (mutation?.locked) setMode("Source Mutation");
    else if (runtime?.locked) setMode("Runtime Chaos");
  }, [mutation?.locked, runtime?.locked]);
  const running = !!job?.running;
  const locked = !!job?.locked;
  const status = job && (locked || job.result) ? job.status : "";
  const output =
    job?.id || job?.error ? (
      <>
        <p>
          {job.id} {job.status}
        </p>
        {job.error && <p className="failure">{job.error}</p>}
        {job.detail?.observations.map((o) => (
          <p key={o.stage}>
            {o.evidenceId} ·{" "}
            {o.evidence.family === "sourceMutation" ? o.evidence.verdict : o.evidence.observation.verdict} ·{" "}
            {o.evidence.completeness}
          </p>
        ))}
      </>
    ) : undefined;
  const lifecycle = job?.detail?.transitions.map((t) => (
    <p key={t.sequence}>
      {t.sequence} · {t.lifecycle.state} · {t.lifecycle.outcome} · Cleanup {t.lifecycle.cleanup}
    </p>
  ));
  function configure(name: typeof mode = mode) {
    if (!locked) {
      setMode(name);
      draft((n) => n + 1);
    }
    go("Experiments");
  }
  function results(id: string, again: () => void) {
    return (
      <div className="row">
        <button className="primary" onClick={() => findings(id)}>
          Inspect Findings
        </button>
        <button onClick={() => open({ type: "Evidence", id, reference: { kind: "stage", index: 0 } })}>
          Inspect Evidence
        </button>
        <button onClick={() => go("History")}>Open History</button>
        <details>
          <summary>Improve with AI</summary>
          <p>Inspect Findings and copy an investigation prompt for the change you want to investigate. Review any test edits in your editor. Rediscover the same changes and request fresh approval before starting again.</p>
        </details>
        <button onClick={again}>Configure Another Experiment</button>
        {job?.recovery && <button onClick={() => reveal("Recovery")}>Inspect Recovery</button>}
      </div>
    );
  }
  const [revision, refreshed] = useState(0);
  const agent=useAgent(refreshed);
  const [notice, notify] = useState("");
  useEffect(() => {
    if (!notice) return;
    const timer = window.setTimeout(() => notify(""), 2800);
    return () => window.clearTimeout(timer);
  }, [notice]);
  const dock = {
    results,
    reset,
    refresh: revision,
    blocked: !!recovery?.blocked || !!job?.recovery || !!(isolation && !isolation.engine),
  };
  useEffect(() => {
    if (running) selectBottom("Output");
    if (job?.result) {
      setLatest(job.result);

    }
    if (job?.recovery && !locked) reveal("Recovery");
    if (!locked && (job?.result || job?.recovery)) void diagnose();
  }, [running, job?.result, job?.recovery, locked]);
  const busy =
    locked || Boolean(recovery?.blocked) || ["opening", "closing", "refreshing"].includes(state.status);

  const [visits, visit] = useState<Partial<Record<Screen, boolean>>>({});
  function go(next: Screen) {
    if (next === "Findings" || next === "History") visit((old) => ({ ...old, [next]: true }));
    show(next);
    activate("");
    setPeek(undefined);
  }
  function open(tab: DocumentTab) {
    setTabs((old) => (old.some((t) => tabId(t) === tabId(tab)) ? old : [...old, tab]));
    activate(tabId(tab));
  }
  function close(id: string) {
    setTabs((old) => old.filter((t) => tabId(t) !== id));
    if (active === id) {
      activate("");
      requestAnimationFrame(() => document.getElementById("workspace")?.focus());
    }
  }
  function reveal(name: Bottom) {
    hideOutput(false);
    selectBottom(name);
    change({ output: true });
  }
  async function diagnose(reconcile = false) {
    const request = ++diagnostics.current;
    check(true);
    try {
      const env = await (reconcile ? recoverIsolation() : isolationStatus());
      if (request !== diagnostics.current) return;
      const view = await experimentRecovery();
      if (request !== diagnostics.current) return;
      setIsolation(env);
      setRecovery(view);
      if (reconcile) refreshed((n) => n + 1);
      setIssue("");
      if (view.blocked) reveal("Recovery");
    } catch {
      if (request === diagnostics.current) setIssue("Isolation or recovery status unavailable.");
    } finally {
      if (request === diagnostics.current) check(false);
    }
  }
  useEffect(() => {
    let live = true;
    void getAppInfo().then(
      (data) => {
        if (live) connect(data);
      },
      () => {
        if (live) connect(null);
      },
    );
    void diagnose();
    return () => {
      live = false;
      diagnostics.current += 1;
    };
  }, [attempt]);
  useEffect(() => {
    if (state.status === "ready" && state.report === lastReport) return;
    if (state.status === "ready" || state.status === "idle") {
      retain(state.report);
      notify(state.report ? "Project inspection complete" : "");
      visit({});
      readHistory(undefined);
      readFinding(undefined);
      setTabs([]);
      draft((n) => n + 1);
      setLatest(undefined);
      changeScope({kind: "project"});
      activate("");
      choose("Intelligence");
      inspect(undefined);
      selectInvestigation(undefined);
      if (p.remember && state.report) rememberProject(state.report);
      go(state.report ? "Overview" : "Welcome");
      if (state.report?.warnings.length) reveal("Problems");
    }
    if (state.status === "error") {
      retain(null);
      notify("");
      visit({});
      readHistory(undefined);
      readFinding(undefined);
      setTabs([]);
      changeScope({kind: "project"});
      activate("");
      go("Welcome");
      reveal("Problems");
    }
  }, [state]);
  const welcome = screen === "Welcome" && !current;
  const room = width - 50;
  const right =
    !welcome && (peek === "inspector" || (!peek && p.inspector && width >= 1024 && room - p.right >= 560));
  const left =
    !welcome &&
    (peek === "explorer" ||
      (!running && !peek && p.explorer && width >= 1280 && room - p.left - (right ? p.right : 0) >= 560));
  const [collapseOutput, hideOutput] = useState(false);
  useEffect(() => {
    hideOutput(false);
  }, [running]);
  useEffect(() => {
    if (screen === "Experiments" && !current) document.querySelector("main")?.scrollTo?.(0, 0);
  }, [running, job?.id, job?.result, mode]);
  useEffect(() => {
    document.querySelector('aside[aria-label="Inspector"]')?.scrollTo?.(0, 0);
  }, [active, screen, history, reading, context]);
  const expanded = running && p.autoOutput ? !collapseOutput : p.output;
  function toggleBottom() {
    if (running && p.autoOutput) hideOutput(expanded);
    else change({ output: !expanded });
  }
  useEffect(() => {
    document
      .querySelector(".tabs [aria-pressed=true]")
      ?.scrollIntoView?.({ block: "nearest", inline: "nearest" });
    document.querySelector("main")?.scrollTo?.(0, 0);
  }, [screen, active]);
  useEffect(() => {
    function keys(event: KeyboardEvent) {
      const key = event.key.toLowerCase();
      if (event.defaultPrevented || event.isComposing || event.altKey || event.metaKey) return;
      const el = event.target instanceof HTMLElement ? event.target : undefined;
      if (key === "escape") {
        if (el?.matches('input[type="search"]')) el.blur();
        else if (peek) setPeek(undefined);
        else if (el?.closest("details")) el.closest("details")?.removeAttribute("open");
        return;
      }
      if (!event.ctrlKey || event.repeat) return;
      if (el?.matches("input,textarea,select,[contenteditable=true]") && !["f", "tab"].includes(key)) return;
      if (event.shiftKey && key === "e") toggle("inspector");
      else if (event.shiftKey && key === "f") go("Findings");
      else if (event.shiftKey && key !== "tab") return;
      else if (key === "o") {
        if (!busy) void project.open();
      } else if (key === "b") toggle("explorer");
      else if (key === "j") toggleBottom();
      else if (key === ",") go("Settings");
      else if (key === "w") {
        if (current) close(active);
      } else if (key === "tab") {
        const list = [...activities, ...tabs.map(tabId)];
        const index = list.indexOf(active || screen);
        const next = list[(index + (event.shiftKey ? -1 : 1) + list.length) % list.length];
        if (screens.includes(next as Screen)) go(next as Screen);
        else activate(next);
      } else if (key === "f") {
        const box = Array.from(document.querySelectorAll<HTMLInputElement>('main input[type="search"]')).find(
          (item) => item.getClientRects().length,
        );
        if (!box) return;
        box.focus();
        box.select();
      } else return;
      event.preventDefault();
    }
    window.addEventListener("keydown", keys);
    return () => window.removeEventListener("keydown", keys);
  });
  function toggle(side: "explorer" | "inspector") {
    const visible = side === "explorer" ? left : right;
    if (welcome) go(report ? "Overview" : "Analysis");
    if (running && side === "explorer") {
      setPeek(visible ? undefined : side);
      return;
    }
    if (width < 1280 || room - p.left - p.right < 560) setPeek(visible ? undefined : side);
    else setPeek(undefined);
    change({ [side]: !visible });
  }
  const opener = (
    <button
      className="primary"
      disabled={busy}
      title="Open Project (Ctrl+O)"
      onClick={() => void project.open()}
    >
      Open Project
    </button>
  );
  const connection = info ? "Connected to Rust" : info === null ? "Disconnected" : "Connecting to Rust…";
  const environmentState = checking ? "loading"
    : issue ? (isolation && recovery ? "stale" : "unavailable")
      : isolation && recovery ? "current" : "loading";
  const recoveryStatus = environmentState === "loading" ? "Checking recovery…"
    : environmentState === "stale" ? "Recovery status stale"
      : environmentState === "unavailable" ? "Recovery status unavailable"
        : recovery?.blocked ? "Recovery required" : "Recovery clear";
  const docker = environmentState === "loading" ? "Checking Docker…"
    : environmentState === "stale" ? "Docker status stale"
      : environmentState === "unavailable" ? "Docker status unavailable"
        : isolation?.engine
    ? "Last verified Docker " + isolation.engine.version
    : isolation
      ? "Docker admission unavailable"
      : "Docker unknown";
  const problems = (
    <>
      {job?.error && <p>{job.error}</p>}
      {state.status === "error" && <p role="alert">{state.message}</p>}
      {report?.warnings.map((w, i) => (
        <p key={i}>
          {w.code} · {w.path}
        </p>
      ))}
      {issue ||
        isolation?.issue ||
        (!job?.error && !report?.warnings.length && state.status !== "error" ? "No diagnostics reported." : "")}
    </>
  );
  const environment = (
    <section aria-label="Backend information">
      {info && (
        <Facts
          values={{
            Application: info.productName,
            "Application version": info.appVersion,
            "Core version": info.coreVersion,
            Isolation: docker,
          }}
        />
      )}
      {info === null && (
        <>
          <p role="alert">Could not read application information from the desktop backend.</p>
          <button
            onClick={() => {
              connect(undefined);
              retry((n) => n + 1);
            }}
          >
            Retry connection
          </button>
        </>
      )}
      {isolation?.issue && <p className="attention">{isolation.issue}</p>}
      {issue && <p className="attention">{issue}</p>}
    </section>
  );
  const file = current?.type === "Source" ? scan?.source.files.find((f) => f.path === current.path) : undefined;
  const details =
    current?.type === "Source" ? (
      <>
        <h2>{current.path}</h2>
        <small>Read only</small>
        {file && (
          <Facts
            values={{
              Language: file.language,
              Bytes: file.bytes,
              "Discovered SHA-256": <code>{file.sha256}</code>,
            }}
          />
        )}
        {scan?.candidates
          .filter((m) => m.path === current.path)
          .map((m) => (
            <button key={m.id} onClick={() => open({ type: "Diff", edit: m })}>
              {m.operator} · {m.location.line}:{m.location.column}
            </button>
          ))}
      </>
    ) : current?.type === "Diff" ? (
      <Diff edit={current.edit} projectId={report?.projectId} />
    ) : current ? (
      <Facts values={{ View: current.type, Identity: tabId(current) }} />
    ) : (
      screen === "History" ? (history ?? <Empty>Select a history record.</Empty>)
      : screen === "Findings" ? (reading ?? <Empty>Select a finding.</Empty>)
      : screen === "Experiments" ? (job?.inspector ?? <Empty>No plan or result selected.</Empty>)
      : screen === "Settings" ? <Empty>No item selected.</Empty>
      : screen === "Analysis" && section === "Mutations" && context ? context
      : report ? (
        <>
          <Facts
            values={{ Project: report.name, Entries: report.entries.length, Warnings: report.warnings.length }}
          />
          <small>Project root</small>
          <code>{report.root}</code>
        </>
      ) : environment
    );
  return (
    <div
      className="ide"
      data-reduced={p.reduced}
      style={{ ...{ "--source-size": p.font + "px" }, zoom: p.scale / 100, height: 10000 / p.scale + "vh" }}
    >
      <header className="top">
        <button className="quiet" title="Welcome" aria-label="Welcome" onClick={() => go("Welcome")}>
          <Brand />
        </button>
        <span className="crumb">{report?.name ?? "Local workspace"}</span>
        <span aria-live="polite" className="muted">{status || notice}</span>
        <button
          className="quiet"
          title="Toggle bottom panel (Ctrl+J)"
          aria-label="Bottom panel"
          aria-pressed={expanded}
          onClick={toggleBottom}
        >
          <Icon name="Panel" />
        </button>
        <button
          className="quiet"
          title="Toggle inspector (Ctrl+Shift+E)"
          aria-label="Inspector"
          aria-pressed={right}
          onClick={() => toggle("inspector")}
        >
          <Icon name="Inspector" />
        </button>
        <button className="primary" disabled={locked} onClick={() => configure()}>
          ＋ New Experiment
        </button>
      </header>
      <div className="body">
        <nav aria-label="Workspace">
          <button
            title="Explorer (Ctrl+B)"
            aria-label="Explorer"
            aria-pressed={left}
            onClick={() => toggle("explorer")}
          >
            <Icon name="Explorer" />
          </button>
          {activities.map((name) => (
            <button
              key={name}
              title={name + (name === "Settings" ? " (Ctrl+,)" : name === "Findings" ? " (Ctrl+Shift+F)" : "")}
              aria-label={name}
              aria-current={screen === name ? "page" : undefined}
              onClick={() => go(name)}
            >
              <Icon name={name} />
            </button>
          ))}
        </nav>
        {left && (
          <>
            <aside style={{ width: p.left }} aria-label="Explorer">
              <div className="dockTitle">
                <h2>Explorer</h2>
                <button aria-label="Collapse Explorer" onClick={() => toggle("explorer")}>
                  ×
                </button>
              </div>
              <div className="row tools">
                {opener}
                {report && (
                  <>
                    <button
                      title="Refresh project"
                      aria-label="Refresh"
                      disabled={busy}
                      onClick={() => void project.refresh()}
                    >
                      ↻
                    </button>
                    <button
                      title="Close Project"
                      aria-label="Close Project"
                      disabled={busy}
                      onClick={() => void project.close()}
                    >
                      ×
                    </button>
                  </>
                )}
              </div>
              {report ? <Tree project={report} open={open} chooseScope={locked ? undefined : exploreScope} /> : <Empty>No project selected.</Empty>}
            </aside>
            <Splitter
              label="Explorer width"
              edge="left"
              min={180}
              max={360}
              value={p.left}
              onChange={(left) => change({ left })}
            />
          </>
        )}
        <div className="center">
          {!welcome && (
            <div className="tabs">
              {activities.map((name) => (
                <button key={name} aria-pressed={!current && name === screen} onClick={() => go(name)}>
                  {name}
                </button>
              ))}
              {tabs.map((t) => (
                <span key={tabId(t)}>
                  <button
                    aria-pressed={active === tabId(t)}
                    title={tabId(t)}
                    onClick={() => activate(tabId(t))}
                  >
                    {tabName(t)}
                  </button>
                  <button aria-label={"Close " + tabName(t)} onClick={() => close(tabId(t))}>
                    ×
                  </button>
                </span>
              ))}
            </div>
          )}
          <main id="workspace" tabIndex={-1}>
            {agent.status?.review && screen !== "Experiments" && (
              <div className="row" role="status">
                Agent review requested <code>{agent.status.operation}</code>
                <button onClick={() => configure(agent.status?.family === "runtime" ? "Runtime Chaos" : "Source Mutation")}>Open review</button>
              </div>
            )}
            {welcome && (
              <Welcome
                opener={opener}
                environment={environment}
                reopen={(id) => void project.open(id)}
                disabled={busy}
                fixtures={() => configure("Runtime Chaos")}
                remember={p.remember}
              />
            )}
            {state.status === "error" && !expanded && <p role="alert">{state.message}</p>}
            {["opening", "closing", "refreshing"].includes(state.status) && (
              <p aria-live="polite">Project · {state.status}…</p>
            )}
            {!current && !welcome && <h1>{screen}</h1>}
            {!current &&
              screen === "Overview" &&
              (report ? (
                <Overview scan={scan}
                  coverage={() => { choose("Mutations"); go("Analysis"); }}
                  resilience={() => configure("Runtime Chaos")}
                  key={report.projectId ?? report.root}
                  project={report}
                  go={go}
                  latest={latest}
                  findings={findings}
                  blocked={
                    recovery?.blocked
                      ? "Recovery required."
                      : isolation && !isolation.engine
                        ? "Execution prerequisites unverified."
                        : undefined
                  }
                />
              ) : (
                <Empty>{opener}</Empty>
              ))}
            <div hidden={!!current || screen !== "Analysis"}>
              {report ? (
                <Analysis
                  key={report.root}
                  project={report}
                  section={section}
                  choose={choose}
                  scan={scan}
                  scope={scope}
                  changeScope={changeScope}
                  discovered={discovered}
                  selected={selected}
                  select={select}
                  open={open}
                  transfer={() => configure("Source Mutation")}
                  inspect={inspect}
                  recoveryBlocked={Boolean(recovery?.blocked || job?.recovery)}
                  locked={locked}
                />
              ) : (
                <Empty>{opener}</Empty>
              )}
            </div>
            <div hidden={!!current || screen !== "Experiments"}>
              <div className="stack">
                <Choices
                  items={modes}
                  value={mode}
                  label="Experiment mode"
                  onChange={setMode}
                  disabled={locked}
                />
                <div className="steps" aria-label="Experiment phases">
                  {["Configure", "Execution", "Results"].map((stage, i) => (
                    <span
                      key={stage}
                      aria-current={(running ? 1 : job?.result ? 2 : 0) === i ? "step" : undefined}
                    >
                      {stage}
                    </span>
                  ))}
                </div>
                {isolation && !isolation.engine && (
                  <p className="attention">
                    Execution prerequisites unverified. Check Environment, then open Recovery to recheck admission.
                  </p>
                )}
                <div hidden={mode !== "Source Mutation"}>
                  <MutationLab
                    project={report}
                    selected={selected}
                    sourceScope={scan?.scope}
                    restriction={scan?.restriction}
                    edit={() => {
                      choose("Mutations");
                      go("Analysis");
                    }}
                    dock={{ ...dock, publish: publishMutation }}
                  />
                </div>
                <div hidden={mode !== "Runtime Chaos"}>
                  <RuntimeLab projectId={report?.projectId??undefined} projectName={report?.name}
                    dependencies={()=>{choose("Test Candidates");go("Analysis");}} dock={{ ...dock, publish: publishRuntime }} />
                </div>
              </div>
            </div>
            {visits.History && (
              <div hidden={!!current || screen !== "History"}>
                <ExperimentHistory
                  key={report?.projectId ?? "local"}
                  projectId={report?.projectId}
                  open={open}
                  inspect={readHistory}
                  inline={!right}
                  findings={findings}
                  recover={() => reveal("Recovery")}
                  repeat={runtime => {
                    if (runtime) configure("Runtime Chaos");
                    else { choose("Mutations"); go("Analysis"); }
                  }}
                  locked={locked || !!recovery?.blocked}
                />
              </div>
            )}
            {!current && screen === "Settings" && (
              <Settings agent={agent}
                key={settingsTarget}
                initialTab={settingsTarget}
                recover={() => reveal("Recovery")}
                dependencies={report ? () => { choose("Test Candidates"); go("Analysis"); } : undefined}
                prefs={p}
                change={change}
                info={info}
                environment={environment}
                check={() => void diagnose()}
                disabled={checking || locked}
              />
            )}
            {visits.Findings && (
              <div hidden={!!current || screen !== "Findings"}>
                <InvestigationReport
                  key={JSON.stringify([report?.projectId ?? report?.root, investigation ?? latest])}
                  experimentId={investigation ?? (report ? undefined : latest)}
                  projectId={report ? (report.projectId ?? null) : undefined}
                  open={open}
                  inspect={readFinding}
                  inline={!right}
                />
              </div>
            )}
            {tabs.map((tab) => (
              <div key={tabId(tab)} hidden={current !== tab}>
                {tab.type === "Source" && report && (
                  <Source project={report} path={tab.path} scan={scan} open={open} />
                )}
                {tab.type === "Diff" && <Diff edit={tab.edit} projectId={report?.projectId} />}
                {tab.type === "Evidence" && <Evidence id={tab.id} reference={tab.reference} />}
                {tab.type === "Report" && <InvestigationReport experimentId={tab.id} document open={open} />}
              </div>
            ))}
          </main>
          {expanded && (
            <>
              <Splitter
                edge="bottom"
                label="Panel height"
                min={120}
                max={400}
                value={p.bottom}
                onChange={(bottom) => change({ bottom })}
              />
              <section className="bottom" style={{ height: p.bottom }}>
                <div className="row">
                  <Choices items={panels} label="Diagnostics" value={bottom} onChange={selectBottom} />
                  <button className="quiet" aria-label="Collapse panel" onClick={toggleBottom}>
                    ×
                  </button>
                </div>
                <div className="diagnostics">
                  {bottom === "Problems" ? (
                    problems
                  ) : bottom === "Output" ? (
                    (output ?? "No output received.")
                  ) : bottom === "Lifecycle" ? (
                    (lifecycle ?? "No experiment selected.")
                  ) : (
                    <>
                      <p>
                        {recoveryStatus}
                      </p>
                      {issue || isolation?.issue || recovery?.issue}
                      {environmentState === "current" && recovery?.blockers.map((b) => (
                        <p key={b.resource}>
                          {b.experiment} · {b.resource} · {b.lastKnownStage} · {b.reason} · {b.action}
                        </p>
                      ))}
                      <button disabled={checking || locked} onClick={() => void diagnose(true)}>
                        Recheck Docker and recover owned resources
                      </button>
                    </>
                  )}
                </div>
              </section>
            </>
          )}
        </div>
        {right && (
          <>
            <Splitter
              label="Inspector width"
              edge="right"
              min={260}
              max={480}
              value={p.right}
              onChange={(right) => change({ right })}
            />
            <aside style={{ width: p.right }} aria-label="Inspector">
              <div className="dockTitle">
                <h2>Inspector</h2>
                <button aria-label="Collapse inspector" onClick={() => toggle("inspector")}>
                  ×
                </button>
              </div>
              <div className="stack inset">{details}</div>
            </aside>
          </>
        )}
      </div>
      <footer>
        <button onClick={() => go(report ? "Overview" : "Welcome")}>{report?.name ?? "No project"}</button>
        {agent.status?.review && <button title={agent.status.operation ?? undefined} onClick={()=>configure(agent.status?.family==="runtime"?"Runtime Chaos":"Source Mutation")}>Review agent experiment</button>}
        <button onClick={() => { targetSettings("MCP Integration"); go("Settings"); }}>
          {agent.status?.state === "paired" ? "Agent connected" :
            agent.status?.state === "pending" ? "Compare pairing code" :
            agent.status?.state === "listening" ? "Ready to pair" :
            agent.status?.state === "disabled" ? "Agent disconnected" : "Agent status unavailable"}
        </button>
        <button role="status" onClick={() => { targetSettings("Environment"); go("Settings"); }}>
          {connection}
        </button>
        <button onClick={() => { targetSettings("Environment"); go("Settings"); }}>{docker}</button>
        <button onClick={() => go("Experiments")}>{status || "Experiments"}</button>
        {latest && latest !== investigation && (screen !== "Experiments" || !!current) && (
          <button onClick={() => findings(latest)}>Inspect latest result</button>
        )}
        <button className={recovery?.blocked ? "recovery" : ""} onClick={() => reveal("Recovery")}>
          {recoveryStatus}
        </button>
        {prefError && <span>Preferences unavailable</span>}
      </footer>
    </div>
  );
}
