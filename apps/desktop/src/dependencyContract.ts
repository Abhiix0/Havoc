const stages = ["preparing", "review", "authorized", "expired", "provisioning", "published", "verified", "failed", "recovery"] as const;
export type DependencyView = {
  id: string;
  projectId: string;
  stage: typeof stages[number];
  remainingMs: number | null;
  message: string | null;
  review: null | {
    resource: string;
    project: string;
    manifest_sha256: string;
    lock_sha256: string;
    ecosystem: "python" | "npm";
    version: string;
    mapping: string|null;
    image: string;
    image_id: string;
    platform: string;
    roots: string[];
    artifacts: Record<string,string>;
    expanded_bytes: number;
    input_digest: string;
  };
};
function object(value: unknown): value is Record<string,unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}
const digest = (value: unknown) => typeof value === "string" && /^[a-f0-9]{64}$/.test(value);
export function isDependencyView(value: unknown, project: string): value is DependencyView {
  if (!object(value) || !digest(project) || value.projectId !== project ||
      typeof value.id !== "string" || !/^[a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12}$/.test(value.id) ||
      !stages.some(stage => stage === value.stage) ||
      !(value.message === null || typeof value.message === "string")) return false;
  const pending = ["review","authorized","expired"].some(stage => stage === value.stage);
  if (pending ? typeof value.remainingMs !== "number" || !Number.isInteger(value.remainingMs) ||
      value.remainingMs < 0 || value.remainingMs > 120000 || (value.remainingMs === 0) !== (value.stage === "expired")
      : value.remainingMs !== null) return false;
  const r = value.review;
  if (r === null) return ["preparing","failed","recovery"].some(stage => stage === value.stage);
  return object(r) && r.project === project && r.resource === value.id &&
    digest(r.input_digest) && digest(r.manifest_sha256) && digest(r.lock_sha256) &&
    typeof r.version === "string" && /^\d+\.\d+\.\d+$/.test(r.version) && r.platform === "linux/amd64" &&
    typeof r.image === "string" && ((r.ecosystem==="python" && r.mapping===null && /^docker\.io\/library\/python@sha256:[a-f0-9]{64}$/.test(r.image)) ||
      (r.ecosystem==="npm" && digest(r.mapping) && /^docker\.io\/library\/node@sha256:[a-f0-9]{64}$/.test(r.image))) &&
    typeof r.image_id === "string" && /^sha256:[a-f0-9]{64}$/.test(r.image_id) &&
    typeof r.expanded_bytes === "number" && Number.isInteger(r.expanded_bytes) && r.expanded_bytes > 0 && r.expanded_bytes <= 33554432 &&
    Array.isArray(r.roots) && r.roots.length > 0 && r.roots.length <= 64 &&
    r.roots.every(pin => typeof pin === "string" && /^[a-z0-9_.-]+==[0-9.]+$/.test(pin)) &&
    object(r.artifacts) && Object.keys(r.artifacts).length > 0 && Object.keys(r.artifacts).length <= 64 &&
    Object.entries(r.artifacts).every(([name,hash]) => (r.ecosystem==="npm" ? /^[a-z0-9_.-]+\.tgz$/.test(name) : /^[a-z0-9_]+-[0-9.]+-py3-none-any\.whl$/.test(name)) && digest(hash));
}
