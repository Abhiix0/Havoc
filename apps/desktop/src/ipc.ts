import { invoke } from "@tauri-apps/api/core";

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
