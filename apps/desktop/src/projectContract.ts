import { array, boolean, nullable, oneOf, record, text, type Check } from "./ipcValidation";

export interface Evidence {
  path: string;
  detail: string;
}

export interface Indicator {
  name: string;
  basis: "observed" | "inferred";
  evidence: Evidence[];
}

export interface Manifest {
  path: string;
  name: string | null;
  version: string | null;
  dependencies: string[];
}

export interface Candidate {
  kind: "test" | "runtime";
  name: string;
  command: { executable: string; args: string[] } | null;
  workingDirectory: string;
  evidence: Evidence[];
  confidence: "uncertain" | "inferred" | "declared";
}

const warningCodes = [
  "inaccessible", "linkSkipped", "unsupportedName", "depthLimit", "entryLimit",
  "manifestLimit", "malformedManifest", "candidateLimit",
] as const;

export type WarningCode = (typeof warningCodes)[number];

export interface ProjectReport {
  projectId?: string | null;
  root: string;
  name: string;
  complete: boolean;
  entries: { path: string; kind: "file" | "directory" }[];
  warnings: { path: string; code: WarningCode }[];
  intelligence: {
    ecosystems: Indicator[];
    languages: Indicator[];
    packageManagers: Indicator[];
    frameworks: Indicator[];
    manifests: Manifest[];
    git: Evidence | null;
    candidates: Candidate[];
  };
}

const relative: Check<string> = (value): value is string =>
  text(value) && value.length <= 32_768 && !value.includes("\\") && !value.includes(":") &&
  (value === "." || value.split("/").every((part) => part !== "" && part !== "." && part !== ".."));

const evidence = record<Evidence>({ path: relative, detail: text });
const indicator = record<Indicator>({
  name: text, basis: oneOf("observed", "inferred"), evidence: array(evidence, 8),
});
const manifest = record<Manifest>({
  path: relative, name: nullable(text), version: nullable(text), dependencies: array(text, 128),
});
const candidate = record<Candidate>({
  kind: oneOf("test", "runtime"),
  name: text,
  command: nullable(record<NonNullable<Candidate["command"]>>({
    executable: text, args: array(text, 16),
  })),
  workingDirectory: relative,
  evidence: array(evidence, 8),
  confidence: oneOf("uncertain", "inferred", "declared"),
});

const projectReport = record<Omit<ProjectReport,"projectId">>({
  root: text,
  name: text,
  complete: boolean,
  entries: array(record<ProjectReport["entries"][number]>({ path: relative, kind: oneOf("file", "directory") }), 4096),
  warnings: array(record<ProjectReport["warnings"][number]>({ path: relative, code: oneOf(...warningCodes) }), 64),
  intelligence: record<ProjectReport["intelligence"]>({
    ecosystems: array(indicator, 16),
    languages: array(indicator, 16),
    packageManagers: array(indicator, 16),
    frameworks: array(indicator, 16),
    manifests: array(manifest, 64),
    git: nullable(evidence),
    candidates: array(candidate, 128),
  }),
});

export const isProjectReport: Check<ProjectReport> = (value): value is ProjectReport =>
  projectReport(value) && (!("projectId" in value) || value.projectId === null ||
    typeof value.projectId === "string" && /^[a-f0-9]{64}$/.test(value.projectId));
