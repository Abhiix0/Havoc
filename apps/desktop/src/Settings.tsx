import {AgentSettings,type useAgent} from "./AgentSettings";
import { useEffect, useState, type ReactNode } from "react";
import { checkEnvironment, type AppInfo } from "./ipc";
import { Brand, Choices, Facts, Panel } from "./Ghost";
import { defaults, type Preferences } from "./workspace";
import { recentProjects, rememberProject } from "./Overview";

const tabs = ["Appearance", "Workspace", "Execution & Safety", "Environment", "Local Data", "MCP Integration", "About"] as const;
const layouts = ["Default", "Focus", "Split"] as const;
export function Settings({
  initialTab,
  recover,
  dependencies,
  agent,
  prefs: p,
  change,
  info,
  environment,
  check,
  disabled,
}: {
  initialTab?: (typeof tabs)[number];
  recover: () => void;
  dependencies?: () => void;
  agent: ReturnType<typeof useAgent>;
  prefs: Preferences;
  change: (patch: Partial<Preferences>) => void;
  info?: AppInfo | null;
  environment: ReactNode;
  check: () => void;
  disabled: boolean;
}) {
  const [tab, set] = useState<(typeof tabs)[number]>(initialTab ?? "Appearance");
  const [count, recount] = useState(() => recentProjects().length);
  const recent = (
    <div className="row">
      <label>
        <input
          type="checkbox"
          checked={p.remember}
          onChange={(e) => {
            change({ remember: e.target.checked });
            if (!e.target.checked) {
              rememberProject();
              recount(0);
            }
          }}
        />
        Remember recent projects
      </label>
      <button
        disabled={!count}
        onClick={() => {
          if (!window.confirm("Forget recent paths? Your files and history will remain.")) return;
          rememberProject();
          recount(recentProjects().length);
        }}
      >
        Clear recent list ({count})
      </button>
    </div>
  );
  return (
    <div className="stack">
      <Choices label="Settings sections" items={tabs} value={tab} onChange={set} />
      {tab === "Appearance" && (
        <Panel title="Ghost">
          <label className="appearance-control">
            Interface scale
            <select value={p.scale} onChange={(e) => change({ scale: Number(e.target.value) })}>
              {[...new Set([90, 100, 110, 115, 125, p.scale])].sort((a,b) => a-b).map((x) => (
                <option key={x} value={x}>
                  {x}%
                </option>
              ))}
            </select>
          </label>
          <label className="appearance-control">
            Source font size
            <input
              type="range"
              min={11}
              max={24}
              value={p.font}
              onChange={(e) => change({ font: Number(e.target.value) })}
            />
            {p.font}px
          </label>
          <pre className="fontPreview" aria-label="Example comparison diff">{"1  - value > 10\n1  + value >= 10"}</pre>
          <button onClick={() => change({scale:defaults.scale, font:defaults.font, reduced:defaults.reduced})}>Reset appearance</button>
          <label>
            <input
              type="checkbox"
              checked={p.reduced}
              onChange={(e) => change({ reduced: e.target.checked })}
            />
            Reduce motion
          </label>
        </Panel>
      )}
      {tab === "Workspace" && (
        <Panel title="Layout">
          <Choices
            label="Layout mode"
            items={layouts}
            value={p.explorer ? "Default" : p.inspector ? "Split" : "Focus"}
            onChange={(x) => change({ explorer: x === "Default", inspector: x !== "Focus" })}
          />
          <label><input type="checkbox" checked={p.autoOutput} onChange={e => change({autoOutput:e.target.checked})}/>Expand output during execution</label>
          <p className="muted">Panels collapse when available space is limited.</p>
          {(["explorer", "inspector", "output"] as const).map((key) => (
            <label key={key}>
              <input type="checkbox" checked={p[key]} onChange={(e) => change({ [key]: e.target.checked })} />
              Show {key}
            </label>
          ))}
          <button
            onClick={() =>
              change({
                left: defaults.left,
                right: defaults.right,
                bottom: defaults.bottom,
                explorer: true,
                inspector: true,
                output: false,
                autoOutput: true,
              })
            }
          >
            Reset layout
          </button>
          {recent}
        </Panel>
      )}
      {tab === "Execution & Safety" && (
        <Panel title="Enforced policy · read only">
          <Facts
            values={{
              Authorization:
                "Default deny · native approval · single use within 45 seconds · plans expire after 120 seconds",
              Concurrency: "One active project and one experiment",
              Sources: "Read-only inspection · 64 files · up to 128 KiB per file and 1 MiB total",
              Mutation:
                "Up to six single-edit mutants. Imported execution requires trusted Python unittest with optional verified wheels or node:test with optional verified npm tarballs.",
              Runtime: "Owned fixtures or trusted HTTP entry points with one synthetic dependency and fixed schedules",
              Isolation:
                "Pinned Linux images · read-only snapshots · external network disabled. Review CPU, memory, process, output and time limits on the plan.",
              Recovery: "Unverified cleanup blocks execution. Reconcile owned resources in Recovery.",
            }}
          />
        </Panel>
      )}
      {tab === "Environment" && (
        <Panel title="Local environment">
          {environment}
          <p>
            Mutation fixtures · Python, JavaScript and TypeScript. Imported runs use unittest or node:test. Runtime
            fixtures · Defensive and Fragile.
          </p>
          <Diagnostics disabled={disabled} check={check}/>
          <button onClick={recover}>Inspect Recovery</button>
        </Panel>
      )}
      {tab === "Local Data" && (
        <Panel title="Local storage">
          <p>SQLite registry, experiment history and recorded evidence</p>
          <code>%LOCALAPPDATA%\\com.abhiix0.havoc\\isolation-v1\\resources.sqlite3</code>
          <p>
            Layout, appearance and up to five recent project paths are stored in this WebView profile. Clearing
            the list leaves history and project files intact.
          </p>
          <p>History and recovery records are retained. Only idle verified dependency payloads can be removed through Tests & Setup.</p>
          {dependencies ? <button onClick={dependencies}>Manage offline dependencies</button> : <p>Open a project to manage dependencies.</p>}
          {recent}
        </Panel>
      )}
      {tab==="MCP Integration" && <AgentSettings agent={agent}/>}
      {tab === "About" && (
        <Panel title="About HAVOC">
          <Brand />
          <Facts
            values={{
              Version: info?.appVersion,
              Core: info?.coreVersion,
              License: "MIT · © 2026 Abhiix0",
              Repository: "https://github.com/Abhiix0/Havoc",
              Documentation: "https://github.com/Abhiix0/Havoc#readme",
              Issues: "https://github.com/Abhiix0/Havoc/issues",
              Desktop: "Tauri · React · SQLite · Docker",
              Typography: "Fraunces, Inter and JetBrains Mono · SIL Open Font License 1.1",
            }}
          />
        </Panel>
      )}
    </div>
  );
}

function Diagnostics({disabled, check}: {disabled:boolean; check:()=>void}) {
  const [busy, wait] = useState(false);
  const [images, show] = useState<Awaited<ReturnType<typeof checkEnvironment>>>();
  const [error, fail] = useState(false);
  useEffect(() => {
    if (!images) return;
    const timer = window.setTimeout(() => show(undefined), 30000);
    return () => window.clearTimeout(timer);
  }, [images]);
  async function probe() {
    wait(true);
    show(undefined);
    fail(false);
    try { show(await checkEnvironment()); check(); }
    catch { fail(true); }
    finally { wait(false); }
  }
  const image = (verified:boolean) => verified ? "Verified" : "Could not verify. Check the local pinned image.";
  return <>
    <button disabled={disabled || busy} onClick={probe}>{busy ? "Checking…" : "Check again"}</button>
    {error && <p role="alert">Cannot verify Docker. Check Docker Desktop Linux mode and retry when idle.</p>}
    {!images && !busy && !error && <p>Fresh checks unavailable. Check again to verify the engine and pinned images.</p>}
    {images && <Facts values={{"Linux engine at last check":"Verified", "Pinned Python":image(images.python), "Pinned Node":image(images.node)}}/>}
    <small>Checks do not clear recovery. Use Recovery to recheck admission and reconcile owned resources.</small>
  </>;
}
