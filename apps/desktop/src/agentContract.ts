export interface Agent {
  state: "disabled"|"failed"|"listening"|"pending"|"paired";
  id: string|null;
  code: string|null;
  executable: string|null;
  project: string|null;
  operation: string|null;
  family: "runtime"|"mutation"|null;
  review: boolean;
}
export function validAgent(value: unknown): value is Agent {
  if (!value || typeof value !== "object") return false;
  const a = value as Agent;
  const uuid = (s: unknown) => typeof s === "string" && /^[a-f0-9]{8}(-[a-f0-9]{4}){3}-[a-f0-9]{12}$/.test(s);
  const text = (s:unknown) => typeof s === "string" && s.length>0 && s.length<=32768 && !Array.from(s).some(c => c.charCodeAt(0)<32);
  const connected = a.state==="pending" || a.state==="paired";
  return Object.keys(a).length===8 && typeof a.state==="string" &&
    ["disabled","failed","listening","pending","paired"].includes(a.state) &&
    (connected ? uuid(a.id) && text(a.project) : a.id===null && a.project===null) &&
    (a.state==="pending" ? typeof a.code==="string" && /^\d{6}$/.test(a.code) : a.code===null) &&
    (a.executable===null || text(a.executable)) && typeof a.review==="boolean" &&
    (a.operation===null ? a.family===null && !a.review :
     a.state==="paired" && uuid(a.operation) && (a.family==="runtime"||a.family==="mutation"));
}
export function agentConfig(path: string | null) {
  if (!path || !/^[a-z]:\\(?:[^\\/:*?"<>|]+\\)*havoc-mcp\.exe$/i.test(path) ||
      path.split("\\").some(part => part === "." || part === ".." || /[. ]$/.test(part)) ||
      Array.from(path).some(c => c.charCodeAt(0)<32 || c.charCodeAt(0)===127)) return null;
  return "[mcp_servers.havoc]\ncommand = " + JSON.stringify(path);
}
