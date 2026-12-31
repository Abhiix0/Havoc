import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Panel } from "./Ghost";
import { agentConfig, validAgent, type Agent } from "./agentContract";

export function useAgent(refresh: React.Dispatch<React.SetStateAction<number>>) {
  const [status, set] = useState<Agent>();
  const [busy, block] = useState(false);
  const [failed, fail] = useState(false);
  const [revision, reload] = useState(0);
  useEffect(() => {
    if (busy) return;
    let disposed = false;
    let timer: ReturnType<typeof setTimeout>;
    async function poll() {
      const result = await invoke<unknown>("mcp_connection_status").catch(() => undefined);
      if (disposed) return;
      const next = validAgent(result) ? result : undefined;
      set(old => JSON.stringify(old) === JSON.stringify(next) ? old : next);
      timer = setTimeout(poll, 1500);
    }
    void poll();
    return () => { disposed = true; clearTimeout(timer); };
  }, [busy, revision]);
  const operation = status?.operation;
  const previous = useRef(operation);
  useEffect(() => {
    if (operation || previous.current) refresh(n => n + 1);
    previous.current = operation;
  }, [operation, status?.review, refresh]);
  async function act(action: "enable"|"disable"|"pair"|"reject"|"revoke") {
    block(true);
    try {
      if (action === "enable" || action === "disable")
        await invoke("mcp_set_enabled", { enabled: action === "enable" });
      else await invoke("mcp_" + action, { id: status?.id });
      set(undefined);
      fail(false);
    } catch { fail(true); }
    finally { block(false); reload(n => n+1); }
  }
  return {status, busy, failed, act, retry: () => reload(n => n+1)};
}
export function AgentSettings({agent}: {agent: ReturnType<typeof useAgent>}) {
  const {status:s, act, busy, failed} = agent;
  const config=agentConfig(s?.executable ?? null);
  const [copy,setCopy]=useState("");
  async function copyConfig(value:string) {
    try { await navigator.clipboard.writeText(value); setCopy("Copied"); }
    catch { setCopy("Clipboard unavailable. Copy manually."); }
  }
  return <Panel title="AI Agent Connections">
    <p>Windows x64 - {s?.state ?? "Status unavailable"} - Off at launch</p>
    <p>Open a trusted project first. Pairing lets one local coding agent read project metadata, mutation locations, history and evidence. Its provider may receive this data. It can prepare plans and cancel its own work. You must authorize each plan and press Start in Ghost.</p>
    <p>Codex uses MCP. File access in your coding agent is separate. Other clients are unverified.</p>
    {s && !config && <p>Executable unavailable. Build <code>cargo build --locked --release -p havoc-mcp</code> in the same Cargo target directory as Ghost.</p>}
    {config && <><pre style={{whiteSpace:"pre-wrap",overflowWrap:"anywhere"}}>{config}</pre>
      <button onClick={()=>void copyConfig(config)}>Copy configuration</button>
      </>}
    {s?.state==="paired" && <button onClick={() => void copyConfig("Use havoc_project and havoc_discover_mutations. Prepare eligible edits with havoc_prepare_mutation and use havoc_request_review. Wait for my native decision. Do not authorize or start.")}>Copy starter prompt</button>}
    <span role="status">{copy}</span>
    {s?.id && <p>Local MCP client (untrusted) - {s.project} - {s.code ? "Match code " + s.code + " within two minutes" : "Expires after 15 minutes idle or one hour total"}</p>}
    {s?.operation && <p>{s.review ? "Review requested" : "Agent operation"} - {s.family} - {s.operation}</p>}
    {failed && <p role="alert">Request failed. Check the connection and selected project.</p>}
    <div className="row">
      {s?.state==="pending" && <><button disabled={busy} onClick={()=>void act("pair")}>Pair</button><button disabled={busy} onClick={()=>void act("reject")}>Reject</button></>}
      {s?.state==="paired" && <button disabled={busy} onClick={()=>void act("revoke")}>Revoke</button>}
      {s?.state === "failed" && <button disabled={busy} onClick={agent.retry}>Retry status</button>}
      {!s ? <button disabled={busy} onClick={agent.retry}>Retry status</button> : s.state==="disabled" ? <button disabled={busy} onClick={()=>void act("enable")}>Enable MCP</button> : <button disabled={busy} onClick={()=>void act("disable")}>Disable MCP</button>}
    </div>
  </Panel>;
}