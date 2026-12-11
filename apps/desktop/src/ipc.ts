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