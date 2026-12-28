import { useEffect, useState } from "react";
import { Panel } from "./Ghost";
import { dependencyStatus, dependencyAction, type DependencyAction } from "./ipc";
import type { DependencyView } from "./dependencyContract";

export function Dependencies({projectId, locked, invalidate}: {projectId:string; locked:boolean; invalidate?:()=>void}) {
  const [view, show] = useState<DependencyView|null>(null);
  const [error, report] = useState("");
  const [busy, setBusy] = useState(false);
  const [revision, refresh] = useState(0);
  useEffect(() => {
    if (busy) return;
    let current = true;
    let timer: ReturnType<typeof setTimeout>;
    async function read() {
      try {
        const data = await dependencyStatus(projectId);
        if (!current) return;
        show(data);
        if (data && ["preparing","provisioning","review","authorized"].includes(data.stage))
          timer = setTimeout(read, 750);
      } catch (reason) {
        if (current) report(String(reason));
      }
    }
    void read();
    return () => { current = false; clearTimeout(timer); };
  }, [projectId, busy, revision]);
  async function run(action: DependencyAction,profile:"python"|"npm"="python") {
    invalidate?.();
    setBusy(true);
    report("");
    try { await dependencyAction(action, projectId, view?.id,profile); }
    catch (reason) { report(String(reason)); }
    finally { setBusy(false); refresh(n => n+1); }
  }
  const r = view?.review;
  const stage = view?.stage ?? "idle";
  return <Panel title="Offline dependencies">
    <p>Choose havoc-wheels.lock.json with Python wheels or havoc-npm.lock.json with local tarballs for npm lock v3. No lifecycle scripts. No network access. Only approve publishers you trust. Hashes verify identity only.</p>
    {view && <p role="status">{stage} {view.remainingMs !== null && ` / ${Math.ceil(view.remainingMs/1000)} seconds left`} {view.message}</p>}
    {r && <details open={stage === "review"}>
      <summary>{r.ecosystem} / {r.version} / {r.platform} / {Object.keys(r.artifacts).length} artifacts / {r.expanded_bytes} bytes</summary>
      <p>{r.roots.join(", ")}</p>
      <div style={{overflowWrap:"anywhere"}}>
        <p>{r.image} / {r.image_id}</p>
        <p>Manifest {r.manifest_sha256}</p><p>Lock {r.lock_sha256}</p>{r.mapping && <p>Mapping {r.mapping}</p>}<p>Input {r.input_digest}</p>
        {Object.entries(r.artifacts).map(([name, hash]) => <p key={name}>{name} / {hash}</p>)}
      </div>
      <small>128 MiB staging reservation / 32 MiB payload / 256 MiB total storage</small>
    </details>}
    {error && <p role="alert">{error}</p>}
    {stage === "verified" && <button disabled={busy || locked} onClick={() => run("remove_dependency_payload")}>Remove cached payload</button>}
    {stage === "review" && <button disabled={busy} onClick={() => run("authorize_dependencies")}>Authorize dependencies</button>}
    {stage === "authorized" && <button disabled={busy} onClick={() => run("start_dependencies")}>Provision</button>}
    {["review","authorized","expired"].includes(stage) ?
      <button disabled={busy} onClick={() => run("discard_dependencies")}>Discard</button> :
      ["preparing","provisioning"].includes(stage) ?
      <button disabled={busy} onClick={() => run("cancel_dependencies")}>Cancel</button> :
      <><button disabled={busy || locked} onClick={() => run("prepare_dependencies")}>Choose wheel folder</button>
      <button disabled={busy || locked} onClick={() => run("prepare_dependencies","npm")}>Choose npm tarball folder</button></>}
  </Panel>;
}
