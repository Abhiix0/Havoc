import { isFixtureOptions, isLabSnapshot, type FixtureOption, type LabSnapshot, type Scenario } from "./executionContract";
import { invoke } from "@tauri-apps/api/core";
import { isProjectReport, type ProjectReport } from "./projectContract";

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
  busy: "A project inspection is already in progress.",
  noProject: "Open a project before refreshing.",
  nonLocalRoot: "Select a directory on a local Windows drive.",
  missingRoot: "The selected directory no longer exists.",
  notDirectory: "The selected path is not a directory.",
  linkedRoot: "The selected path contains a link or an unavailable filesystem entry.",
  inaccessibleRoot: "HAVOC could not access the selected directory.",
  inspectionFailed: "Could not inspect the selected project.",
};

async function invokeProject(command: "open_project" | "refresh_project" | "close_project"): Promise<unknown> {
  try {
    return await invoke<unknown>(command);
  } catch (error) {
    const known = typeof error === "string" && Object.hasOwn(projectErrors, error)
      ? projectErrors[error as keyof typeof projectErrors]
      : "Could not communicate with the project inspector.";
    throw new Error(known);
  }
}

async function inspect(command: "open_project" | "refresh_project"): Promise<ProjectReport | null> {
  const result = await invokeProject(command);
  if (result === null) return null;
  if (!isProjectReport(result)) throw new Error("The project inspector returned invalid data.");
  return result;
}

export function openProject(): Promise<ProjectReport | null> {
  return inspect("open_project");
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
