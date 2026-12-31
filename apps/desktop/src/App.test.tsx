// @vitest-environment jsdom
import { invoke } from "@tauri-apps/api/core";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { StrictMode } from "react";
import { App } from "./App";
import { preferences, defaults, tabId } from "./workspace";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const bridge = vi.mocked(invoke);
const info = { productName: "HAVOC Test Build", appVersion: "1.2.3", coreVersion: "4.5.6" };
const project = {
  root: "D:/Alpha",
  name: "Alpha",
  entries: [{ path: "a.py", kind: "file" as const }],
  warnings: [],
  complete: true,
  intelligence: {
    ecosystems: [],
    languages: [],
    packageManagers: [],
    frameworks: [],
    manifests: [],
    git: null,
    candidates: [],
  },
};
beforeEach(() => {
  bridge.mockReset();
  bridge.mockImplementation(async (command) => {
    if (command === "get_app_info") return info;
    if (command === "open_project") return project;
    if (command === "close_project") return null;
    throw "internal path and diagnostic";
  });
});
afterEach(() => {
  cleanup();
  localStorage.clear();
});

test("workspace landmarks and pending connection", () => {
  bridge.mockImplementation(() => new Promise(() => {}));
  render(<App />);
  expect(screen.getByRole("navigation", { name: "Workspace" })).toBeTruthy();
  expect(screen.getByRole("main").id).toBe("workspace");
  expect(screen.getByText("Connecting to Rust…")).toBeTruthy();
});
test("validated metadata and product versions", async () => {
  render(<App />);
  await screen.findByText("Connected to Rust");
  expect(bridge).toHaveBeenCalledWith("get_app_info");
  for (const value of Object.values(info)) expect(screen.getByText(value)).toBeTruthy();
});
test.each([null, { ...info, coreVersion: 123 }])(
  "failed or malformed connection safely retries",
  async (value) => {
    const original = bridge.getMockImplementation()!;
    let first = true;
    bridge.mockImplementation(async (cmd, args) => {
      if (first && cmd === "get_app_info") {
        first = false;
        return value;
      }
      return original(cmd, args);
    });
    render(<App />);
    const retry = await screen.findByRole("button", { name: "Retry connection" });
    expect(
      within(screen.getByRole("region", { name: "Backend information" })).queryByText(/internal path/),
    ).toBeNull();
    retry.focus();
    expect(document.activeElement).toBe(retry);
    fireEvent.click(retry);
    await screen.findByText("Connected to Rust");
  },
);
test("open defaults to Overview, repeated files deduplicate and close returns to Welcome", async () => {
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "Open Project" }));
  await screen.findByRole("heading", { name: "Overview" });
  const nav = within(screen.getByRole("navigation"));
  if (!screen.queryByRole("complementary", { name: "Explorer" }))
    fireEvent.click(nav.getByLabelText("Explorer"));
  const explorer = within(screen.getByRole("complementary", { name: "Explorer" }));
  fireEvent.click(explorer.getByText("a.py"));
  fireEvent.click(explorer.getByText("a.py"));
  expect(screen.getAllByLabelText("Close a.py")).toHaveLength(1);
  fireEvent.click(explorer.getByLabelText("Close Project"));
  await screen.findByRole("region", { name: "Backend information" });
  expect(screen.queryByLabelText("Close a.py")).toBeNull();
});
test("preferences are bounded and ignore unknown fields", () => {
  localStorage.setItem("havoc.ghost.1", "{");
  expect(preferences()).toEqual(defaults);
  localStorage.setItem("havoc.ghost.1", JSON.stringify({ left: 300, right: -1, inspector: "1", permit: true }));
  expect(preferences()).toEqual({ ...defaults, left: 300 });
});
test("observation identity includes experiment and kind", () => {
  const reference = { kind: "stage" as const, index: 0 };
  expect(tabId({ type: "Evidence", id: "a", reference })).not.toBe(
    tabId({ type: "Evidence", id: "b", reference }),
  );
});
test("recent projects are limited to five and reopening sends only an identity", async () => {
  const { rememberProject, recentProjects } = await import("./Overview");
  for (let i = 0; i < 7; i++) rememberProject({ ...project, root: "D:/" + i, projectId: String(i).repeat(64) });
  expect(recentProjects()).toHaveLength(5);
  render(<App />);
  fireEvent.click(screen.getByText("D:/6"));
  expect(bridge).toHaveBeenCalledWith("open_project", { expected: "6".repeat(64) });
});
test("history is never associated by display name", async () => {
  const { Overview } = await import("./Overview");
  const { experimentHistory } = await import("./ipc");
  bridge.mockResolvedValueOnce([]);
  render(<Overview coverage={vi.fn()} resilience={vi.fn()} project={{ ...project, projectId: "a".repeat(64) }} go={() => {}} findings={() => {}} />);
  await screen.findByText(/No investigation is associated/);
  expect(bridge).toHaveBeenCalledWith("experiment_history", {
    offset: 0, filter: { projectId: "a".repeat(64) },
  });
  expect(bridge).not.toHaveBeenCalledWith("investigation_report", expect.anything());
  await expect(experimentHistory(0)).rejects.toBeDefined();
});
test("shortcuts toggle panels, persist layout and never invoke execution", async () => {
  const { unmount } = render(<App />);
  await screen.findByText("Connected to Rust");
  const key = (key: string, shiftKey = false) => fireEvent.keyDown(window, { key, ctrlKey: true, shiftKey });
  key(",");
  expect(screen.getByRole("heading", { name: "Settings" })).toBeTruthy();
  fireEvent.click(screen.getByText("Workspace"));
  fireEvent.click(screen.getByText("Focus"));
  expect(preferences().explorer).toBe(false);
  expect(preferences().inspector).toBe(false);
  key("j");
  expect(screen.getByRole("group", { name: "Diagnostics" })).toBeTruthy();
  fireEvent.keyDown(window, { key: "Escape" });
  key("f", true);
  expect(screen.getByRole("heading", { name: "Findings" })).toBeTruthy();
  unmount();
  render(<App />);
  await screen.findByText("Connected to Rust");
  expect(screen.getByRole("group", { name: "Diagnostics" })).toBeTruthy();
  expect(bridge.mock.calls.some(([cmd]) => /^(prepare|authorize|start|cancel)_/.test(cmd))).toBe(false);
});
test("StrictMode discards obsolete diagnostics and failed refresh marks verified state stale", async () => {
  const original = bridge.getMockImplementation()!;
  const requests: Array<(value: unknown) => void> = [];
  const verified = {
    engine: { version: "current-engine", image: "test-image" }, issue: null, plan: null,
    authorization: "required", running: null, result: null, recoveryPending: false,
  };
  bridge.mockImplementation(async (name, args) => {
    if (name === "isolation_status") return new Promise(resolve => requests.push(resolve));
    if (name === "experiment_recovery") return { blocked: false, issue: null, blockers: [] };
    if (name === "recover_isolation") throw new Error("Unavailable");
    return original(name, args);
  });
  render(<StrictMode><App /></StrictMode>);
  expect(requests).toHaveLength(2);
  await act(async () => requests[1](verified));
  await act(async () => requests[0]({ ...verified, engine: null }));
  const status = within(document.querySelector("footer")!);
  expect(status.getByText("Last verified Docker current-engine")).toBeTruthy();
  fireEvent.click(status.getByText("Recovery clear"));
  fireEvent.click(screen.getByText("Recheck Docker and recover owned resources"));
  await status.findByText("Recovery status stale");
  expect(status.getByText("Docker status stale")).toBeTruthy();
  expect(status.queryByText("Recovery clear")).toBeNull();
});

test("Docker unavailable permits read-only inspection and blocks preparation", async () => {
  const original = bridge.getMockImplementation()!;
  bridge.mockImplementation(async (name, args) => {
    if (name === "isolation_status")
      return {
        engine: null,
        issue: "Docker is unavailable",
        plan: null,
        authorization: "required",
        running: null,
        result: null,
        recoveryPending: false,
      };
    if (name === "experiment_recovery") return { blocked: false, issue: null, blockers: [] };
    return original(name, args);
  });
  render(<App />);
  await screen.findByText("Docker is unavailable");
  fireEvent.click(screen.getByRole("button", { name: "Open Project" }));
  fireEvent.click(await screen.findByText("Open Analysis"));
  expect(screen.getByRole("button", { name: "Project" })).toBeTruthy();
  fireEvent.click(screen.getByLabelText("Experiments"));
  expect(screen.getByText("Prepare Experiment")).toHaveProperty("disabled", true);
});

test.each(["pair","reject","revoke"] as const)("MCP %s uses the displayed connection only",async action=>{
 const id="12345678-0000-0000-0000-000000000000";
 const paired=action==="revoke";
 const original=bridge.getMockImplementation()!;
 bridge.mockImplementation(async (name,args)=>{
  if(name==="mcp_connection_status")return {id,state:paired?"paired":"pending",code:paired?null:"012345",project:"Alpha",operation:null,review:false,family:null,executable:null};
  if(name==="mcp_"+action)return;
  return original(name,args);
 });
 render(<App/>);
 fireEvent.click(await screen.findByText(paired?"Agent connected":"Compare pairing code"));
 expect(screen.getByRole("button",{name:"AI Agent Connections"}).getAttribute("aria-pressed")).toBe("true");
 expect(bridge).not.toHaveBeenCalledWith("mcp_"+action,{id});
 fireEvent.click(screen.getByRole("button",{name:action.charAt(0).toUpperCase()+action.slice(1)}));
 expect(bridge).toHaveBeenCalledWith("mcp_"+action,{id});
 expect(bridge.mock.calls.some(([name])=>/^(start|authorize)_/.test(name))).toBe(false);
});

test("Check again independently verifies images without requesting recovery", async () => {
  const original = bridge.getMockImplementation()!;
  bridge.mockImplementation(async (cmd,args) => cmd === "check_environment" ? [true,false] : original(cmd,args));
  render(<App/>);
  await screen.findByText("Connected to Rust");
  fireEvent.click(screen.getByLabelText("Settings"));
  fireEvent.click(screen.getByRole("button", {name:"Environment"}));
  fireEvent.click(screen.getByText("Check again"));
  expect(await screen.findByText(/Could not verify. Check the local pinned image/)).toBeTruthy();
  expect(bridge.mock.calls.filter(([cmd]) => cmd === "check_environment")).toHaveLength(1);
  expect(bridge.mock.calls.some(([cmd]) => cmd === "recover_isolation")).toBe(false);
});
