import { isDependencyView } from "./dependencyContract";
import { isFixtureOptions, isLabSnapshot, type FixtureOption, type LabSnapshot, type Scenario } from "./executionContract";
import { invoke } from "@tauri-apps/api/core";
import { runtimeReadiness, type ApplicationConfig, isRuntimeOptions, isRuntimeView, type Fault, type Fixture as RuntimeFixture, type RuntimeOptions, type RuntimeView } from "./runtimeContract";
import { isFixtureOptions as isMutationFixtureOptions, isMutationDiscovery, isMutationView, type Discovery, type DiscoveryScope, type Fixture, type FixtureOption as MutationFixtureOption, type MutationView } from "./mutationContract";
import { isProjectReport, type ProjectReport } from "./projectContract";
import { isExperimentDetail, isExperimentHistory, isRecoveryView } from "./experimentContract";
import { isFinding, isInvestigationReport, verifyEvidence, type EvidenceReference } from "./intelligenceContract";

export async function investigationReport(id: string) {
  const result = await invoke<unknown>("investigation_report", { request: { id } });
  if (!isInvestigationReport(result) || result.experimentId !== id) throw new Error("Invalid investigation report.");
  return result;
}

export async function investigationFinding(id: string, findingId: string) {
  const result = await invoke<unknown>("investigation_finding", { request: { id, findingId } });
  if (!isFinding(result) || result.experimentId !== id || result.id !== findingId) throw new Error("Invalid finding.");
  return result;
}

export async function investigationEvidence(id: string, reference: EvidenceReference) {
  const result = await invoke<unknown>("investigation_evidence", { request: { id, reference } });
  if (!verifyEvidence(result, id, reference)) throw new Error("Invalid investigation evidence.");
  return result;
}

export type HistoryFilter = {
  projectId?: string;
  identifier?: string;
  family?: string;
  workload?: string;
  cleanup?: string;
};

export async function experimentHistory(offset: number, filter?: HistoryFilter) {
  const response = await invoke<unknown>("experiment_history", { offset, filter });
  if (!isExperimentHistory(response)) throw new Error("Malformed experiment history.");
  return response;
}

export async function experimentDetail(id: string) {
  const response = await invoke<unknown>("experiment_detail", { request: { id } });
  if (!isExperimentDetail(response) || response.plan.id !== id) throw new Error("Malformed experiment record.");
  return response;
}

export async function experimentRecovery() {
  const response = await invoke<unknown>("experiment_recovery");
  if (!isRecoveryView(response)) throw new Error("Malformed experiment recovery status.");
  return response;
}

export interface AppInfo {
  productName: string;
  appVersion: string;
  coreVersion: string;
}

export async function getAppInfo(): Promise<AppInfo> {
  const info = await invoke<unknown>("get_app_info");

  if (
    typeof info !== "object" ||
    info === null ||
    !("productName" in info) ||
    typeof info.productName !== "string" ||
    !("appVersion" in info) ||
    typeof info.appVersion !== "string" ||
    !("coreVersion" in info) ||
    typeof info.coreVersion !== "string"
  ) {
    throw new Error("Unexpected application information response.");
  }

  return {
    productName: info.productName,
    appVersion: info.appVersion,
    coreVersion: info.coreVersion,
  };
}

const projectErrors = {
  busy: "Project change blocked. Finish inspection, discard the plan or resolve execution and recovery first.",
  noProject: "Open a project before refreshing.",
  nonLocalRoot: "Select a directory on a local Windows drive.",
  missingRoot: "The selected directory no longer exists.",
  notDirectory: "The selected path is not a directory.",
  linkedRoot: "The selected path contains a link or an unavailable filesystem entry.",
  inaccessibleRoot: "HAVOC could not access the selected directory.",
  differentProject: "That folder does not match the recent project. Use Open Project to choose a different folder.",
  inspectionFailed: "Could not inspect the selected project.",
};

async function invokeProject(command: "open_project" | "refresh_project" | "close_project", expected?: string): Promise<unknown> {
  try {
    return expected ? await invoke<unknown>(command,{expected}) : await invoke<unknown>(command);
  } catch (error) {
    const known = typeof error === "string" && Object.hasOwn(projectErrors, error)
      ? projectErrors[error as keyof typeof projectErrors]
      : "Could not communicate with the project inspector.";
    throw new Error(known);
  }
}

async function inspect(command: "open_project" | "refresh_project", expected?: string): Promise<ProjectReport | null> {
  const result = await invokeProject(command, expected);
  if (result === null) return null;
  if (!isProjectReport(result)) throw new Error("The project inspector returned invalid data.");
  return result;
}

export function openProject(expected?: string): Promise<ProjectReport | null> {
  return inspect("open_project",expected);
}

export function refreshProject(): Promise<ProjectReport | null> {
  return inspect("refresh_project");
}

export async function closeProject(): Promise<void> {
  const result = await invokeProject("close_project");
  if (result !== null && result !== undefined) throw new Error("The project inspector returned invalid data.");
}

async function invokeLab(command: string, request?: { scenario: Scenario } | { id: number }): Promise<unknown> {
  try {
    return await invoke<unknown>(command, request ? { request } : undefined);
  } catch (error) {
    const messages: Record<string, string> = {
      busy: "A fixture is already running.",
      unknownRun: "That fixture run is no longer available.",
      finished: "This fixture run has already finished.",
      shuttingDown: "HAVOC is shutting down.",
      unavailable: "The Execution Lab is unavailable.",
    };
    const message = typeof error === "string" && Object.hasOwn(messages, error)
      ? messages[error]
      : "Could not complete the fixture request.";
    throw new Error(message);
  }
}

export async function listLabFixtures(): Promise<FixtureOption[]> {
  const result = await invokeLab("list_lab_fixtures");
  if (!isFixtureOptions(result)) throw new Error("The fixture list is invalid.");
  return result;
}

export async function startLabFixture(scenario: Scenario): Promise<LabSnapshot> {
  const result = await invokeLab("start_lab_fixture", { scenario });
  if (!isLabSnapshot(result) || result.scenario !== scenario) throw new Error("The fixture start response is invalid.");
  return result;
}

async function readLabRun(command: "get_lab_run" | "cancel_lab_run", id: number): Promise<LabSnapshot> {
  const result = await invokeLab(command, { id });
  if (!isLabSnapshot(result) || result.run.id !== id) throw new Error("The fixture run response is invalid.");
  return result;
}

export function getLabRun(id: number): Promise<LabSnapshot> {
  return readLabRun("get_lab_run", id);
}

export function cancelLabRun(id: number): Promise<LabSnapshot> {
  return readLabRun("cancel_lab_run", id);
}
import { isIsolationView, type IsolationScenario, type IsolationView } from "./isolationContract";

async function readIsolation(command: string, request?: { id: string } | { scenario: IsolationScenario }): Promise<IsolationView> {
  const response = await invoke<unknown>(command, request ? { request } : undefined);
  if (!isIsolationView(response)) throw new Error("Unexpected isolation response.");
  return response;
}

export const isolationStatus = () => readIsolation("isolation_status");
export const recoverIsolation = () => readIsolation("recover_isolation");
export const prepareIsolation = (scenario: IsolationScenario) => readIsolation("prepare_isolation", { scenario });
export const authorizeIsolation = (id: string) => readIsolation("authorize_isolation", { id });
export const startIsolation = (id: string) => readIsolation("start_isolation", { id });
export const cancelIsolation = (id: string) => readIsolation("cancel_isolation", { id });

export async function discoverProjectMutations(projectId: string, scope: DiscoveryScope, preference?: "nodeTest"|"unittest"): Promise<Discovery | null> {
  const response = await invoke<unknown>("discover_project_mutations", { projectId, scope, ...(preference && {preference}) });
  if (response === null) return null;
  if (!isMutationDiscovery(response) || response.scope.kind !== scope.kind ||
      (scope.kind !== "project" && (!("path" in response.scope) || response.scope.path !== scope.path)) ||
      (response.restriction !== null && response.selectableIds.length !== 0) ||
      response.selectableIds.some(id => !response.candidates.some(candidate => candidate.id === id && (response.runner === "nodeTest" ? (candidate.language === "javaScript" || candidate.language === "typeScript") && !candidate.path.endsWith(".jsx") : candidate.language === "python")))) {
    throw new Error("Unexpected project mutation discovery.");
  }
  return response;
}

type Preview = {
  file: {path: string; language: "python" | "javaScript" | "typeScript" | "tsx" | null; bytes: number; sha256: string};
  content: string;
};

const sourceErrors = {
  missingFile: "This file no longer exists. Refresh Explorer to update the file list.",
  excludedFile: "This path is excluded because it may contain sensitive or generated files.",
  unsupportedFormat: "This file format is not supported for read-only inspection.",
  binaryText: "This file contains binary data or uses an unsupported text encoding.",
  oversizedFile: "This file exceeds the 128 KiB inspection limit.",
  unsafePath: "This path is unsafe for inspection. Links and special files are excluded.",
  busy: "A project operation is in progress. Try again when it finishes.",
  differentProject: "The selected project changed. Open the file from the active project.",
  noProject: "The project was closed. Open a project to inspect its files.",
  readFailed: "HAVOC could not read this file. Check access and try again.",
} as const;

export async function readSource(projectId: string, path: string): Promise<Preview> {
  if (!/^[a-f0-9]{64}$/.test(projectId)) throw new Error(sourceErrors.differentProject);
  if (path.length > 4096 || /[\\:\0]/.test(path) || path.split("/").some(s => !s || s === "." || s === "..")) {
    throw new Error(sourceErrors.unsafePath);
  }
  let data: unknown;
  try {
    data = await invoke<unknown>("read_source", { request: { projectId, path } });
  } catch (error) {
    const message = typeof error === "string" && Object.hasOwn(sourceErrors, error)
      ? sourceErrors[error as keyof typeof sourceErrors]
      : sourceErrors.readFailed;
    throw new Error(message);
  }
  if (!data || typeof data !== "object" || !("content" in data) || typeof data.content !== "string" ||
    data.content.length > 131072 || !("file" in data) || !data.file || typeof data.file !== "object" ||
    !("path" in data.file) || data.file.path !== path ||
    !("bytes" in data.file) || data.file.bytes !== new TextEncoder().encode(data.content).length ||
    data.file.bytes > 131072 || !("sha256" in data.file) || typeof data.file.sha256 !== "string" ||
    !/^[a-f0-9]{64}$/.test(data.file.sha256) || !("language" in data.file) ||
    !(data.file.language === null || (typeof data.file.language === "string" &&
      ["python", "javaScript", "typeScript", "tsx"].includes(data.file.language)))) {
    throw new Error("The file inspection response was invalid. Try again.");
  }
  return data as Preview;
}

export async function listMutationFixtures(): Promise<MutationFixtureOption[]> {
  const response = await invoke<unknown>("list_mutation_fixtures");
  if (!isMutationFixtureOptions(response)) throw new Error("Unexpected mutation fixture options.");
  return response;
}

async function readMutation(command: string, request?: { id: string } | { fixture: Fixture; selected: string[]; unittest?: UnittestDiscovery; runner?: "nodeTest"; project_id?: string; source_scope?: DiscoveryScope }): Promise<MutationView> {
  const response = await invoke<unknown>(command, request ? { request } : undefined);
  if (!isMutationView(response)) throw new Error("Unexpected mutation response.");
  return response;
}

export const mutationStatus = () => readMutation("mutation_status");
export const prepareMutation = (fixture: Fixture, selected: string[]) => readMutation("prepare_mutation", { fixture, selected });
export type UnittestDiscovery = "projectRoot" | "testsDirectory";
export const prepareImportedMutation = (
  unittest: UnittestDiscovery, selected: string[], projectId: string, scope: DiscoveryScope,
) => readMutation("prepare_mutation", {
  fixture: "python", unittest, selected, project_id: projectId, source_scope: scope,
});
export const prepareNodeMutation = (selected:string[],projectId:string,scope:DiscoveryScope) =>
  readMutation("prepare_mutation",{fixture:"javaScript", runner:"nodeTest", selected, project_id:projectId, source_scope:scope});
export const authorizeMutation = (id: string) => readMutation("authorize_mutation", { id });
export const startMutation = (id: string) => readMutation("start_mutation", { id });
export const cancelMutation = (id: string) => readMutation("cancel_mutation", { id });
export const discardMutation = (id: string) => readMutation("discard_mutation", { id });

export async function listRuntimeFixtures(): Promise<RuntimeOptions> {
  const response = await invoke<unknown>("list_runtime_fixtures");
  if (!isRuntimeOptions(response)) throw new Error("Unexpected runtime fixture options.");
  return response;
}

async function readRuntime(command: string, request?: { id: string } | { fixture: RuntimeFixture; fault: Fault } | {application:ApplicationConfig;fault:Fault}): Promise<RuntimeView> {
  const response = await invoke<unknown>(command, request ? { request } : undefined);
  if (!isRuntimeView(response)) throw new Error("Unexpected runtime response.");
  return response;
}

export async function runtimeCompatibility(projectId:string,application?:ApplicationConfig){
  const value=await invoke<unknown>("runtime_compatibility",{projectId,application:application??null});
  if(!runtimeReadiness(value)||value.projectId!==projectId)throw new Error("Unexpected runtime compatibility.");
  return value;
}
export const prepareApplication=(application:ApplicationConfig,fault:Fault)=>readRuntime("prepare_runtime",{application,fault});
export const runtimeStatus = () => readRuntime("runtime_status");
export const prepareRuntime = (fixture: RuntimeFixture, fault: Fault) => readRuntime("prepare_runtime", { fixture, fault });
export const authorizeRuntime = (id: string) => readRuntime("authorize_runtime", { id });
export const startRuntime = (id: string) => readRuntime("start_runtime", { id });
export const cancelRuntime = (id: string) => readRuntime("cancel_runtime", { id });
export const discardRuntime = (id: string) => readRuntime("discard_runtime", { id });

export async function dependencyStatus(projectId: string) {
  const result = await invoke<unknown>("dependency_status", { request: { projectId } });
  if (result === null || isDependencyView(result,projectId)) return result;
  throw new Error("Invalid dependency status.");
}
export type DependencyAction = "prepare_dependencies" | "authorize_dependencies" | "start_dependencies" | "cancel_dependencies" | "discard_dependencies" | "remove_dependency_payload";
export function dependencyAction(action: DependencyAction, projectId: string, id?: string, profile:"python"|"npm"="python") {
  return invoke<void>(action,{request: action === "prepare_dependencies" ? {projectId,profile} : {projectId,id}});
}

type ImageChecks = { python: boolean; node: boolean };
let pendingEnvironment: Promise<ImageChecks> | undefined;

export function checkEnvironment(): Promise<ImageChecks> {
  pendingEnvironment ??= readEnvironment().finally(() => { pendingEnvironment = undefined; });
  return pendingEnvironment;
}

const diagnosticReasons = new Map([
  ["Install or repair Docker Desktop at its standard Windows location.", "Cannot verify the standard Docker Desktop executable. Check its installation and access."],
  ["Start Docker Desktop with the Linux engine selected.", "Cannot reach Docker Desktop. Check Linux engine mode and local access."],
  ["The Linux engine must support built-in seccomp and cgroup v2 CPU, memory and PID limits.", "Unsupported engine. Check Linux x64, seccomp and cgroup v2 resource controls."],
  ["Another isolation operation is in progress.", "An isolation operation is busy. Retry when it finishes."],
  ["Registry unavailable", "The local registry is unavailable. Inspect Recovery."],
]);

export function diagnosticReason(cause: unknown) {
  return (typeof cause === "string" && diagnosticReasons.get(cause)) ||
    "Cannot verify Docker. Check Docker Desktop Linux mode and retry when idle.";
}

async function readEnvironment() {
  const result = await invoke<unknown>("check_environment", { request: {} });
  if (!Array.isArray(result) || result.length !== 2 ||
      typeof result[0] !== "boolean" || typeof result[1] !== "boolean")
    throw new Error("Invalid environment response");
  return { python: result[0], node: result[1] };
}
