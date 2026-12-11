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

type Check<T> = (value: unknown) => value is T;

const text: Check<string> = (value): value is string => typeof value === "string";
const boolean: Check<boolean> = (value): value is boolean => typeof value === "boolean";

function record<T extends object>(fields: { [K in keyof T]: Check<T[K]> }): Check<T> {
  return (value): value is T => {
    if (typeof value !== "object" || value === null || Array.isArray(value)) return false;
    const data = value as Record<string, unknown>;
    return (Object.keys(fields) as (keyof T & string)[]).every(
      (key) => Object.hasOwn(data, key) && fields[key](data[key]),
    );
  };
}

function array<T>(check: Check<T>, limit: number): Check<T[]> {
  return (value): value is T[] => Array.isArray(value) && value.length <= limit && value.every(check);
}

function nullable<T>(check: Check<T>): Check<T | null> {
  return (value): value is T | null => value === null || check(value);
}

function oneOf<const T extends string>(...values: T[]): Check<T> {
  return (value): value is T => values.some((item) => item === value);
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

export const isProjectReport = record<ProjectReport>({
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
