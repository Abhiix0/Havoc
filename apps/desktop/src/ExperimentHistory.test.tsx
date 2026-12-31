// @vitest-environment jsdom

import { invoke } from "@tauri-apps/api/core";
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { ExperimentHistory } from "./ExperimentHistory";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const bridge = vi.mocked(invoke);
const id = "01234567-1234-4321-9876-123456abcdef";
const entry = {
  plan: { id, selection: { family: "runtimeFault", fixture: "defensive", fault: "latency" },
    fingerprint: `sha256:${"a".repeat(64)}`, schemaVersion: 1 },
  createdAt: 100, completedAt: 200, conclusion: null, interrupted: true, unresolvedResources: 1,
};

beforeEach(() => { bridge.mockReset(); });
afterEach(cleanup);

test("opens interrupted history and shows pending recovery without a workload verdict", async () => {
  bridge.mockImplementation(async (command) => {
    if (command === "experiment_history") return [entry];
    if (command === "experiment_detail") return { ...entry, observations: [], transitions: [] };
    if (command === "experiment_recovery") return { blocked: true, blockers: [], issue: null };
    throw new Error("Unexpected command");
  });
  const user = userEvent.setup();
  render(<ExperimentHistory />);
  await user.click(screen.getByRole("button", { name: "Load history" }));
  await user.click(await screen.findByRole("button", { name: /Runtime fault/ }));
  const detail = within(await screen.findByRole("region", { name: "Experiment details" }));
  expect(detail.getByText("Interrupted. No application verdict was recorded.")).toBeTruthy();
  expect(detail.getByText("1 resource records still require cleanup.")).toBeTruthy();
  expect(screen.getByRole("button", { name: "Retry safe recovery" })).toBeTruthy();
  expect(bridge).toHaveBeenCalledWith("experiment_detail", { request: { id } });
  await user.click(screen.getByText("Refresh history"));
  expect(await screen.findByRole("region", {name:"Experiment details"})).toBeTruthy();
  expect(bridge.mock.calls.filter(([command]) => command === "experiment_detail")).toHaveLength(2);
});

test("queries persisted history with project and outcome filters", async () => {
  const projectId = "a".repeat(64);
  bridge.mockImplementation(async (command) => command === "experiment_history"
    ? []
    : { blocked: false, blockers: [], issue: null });
  const user = userEvent.setup();
  render(<ExperimentHistory projectId={projectId} />);
  await user.click(screen.getByRole("button", { name: "Load history" }));
  await user.selectOptions(screen.getByRole("combobox", { name: "Workload outcome" }), "interrupted");
  expect(bridge).toHaveBeenLastCalledWith("experiment_history", {
    offset: 0, filter: {projectId, workload: "interrupted"},
  });
  expect(await screen.findByText("No investigations match these filters.")).toBeTruthy();
});

test("rejects malformed history responses", async () => {
  bridge.mockImplementation(async (command) => command === "experiment_history"
    ? [{ ...entry, plan: { ...entry.plan, schemaVersion: 99 } }]
    : { blocked: false, blockers: [], issue: null });
  const user = userEvent.setup();
  render(<ExperimentHistory />);
  await user.click(screen.getByRole("button", { name: "Load history" }));
  expect(await screen.findByRole("alert")).toBeTruthy();
  expect(screen.queryByRole("button", { name: /Runtime fault/ })).toBeNull();
});

test("rejects unrelated project rows and keeps recovery inspection available", async () => {
  bridge.mockImplementation(async command => command === "experiment_history"
    ? [{...entry, projectId:"b".repeat(64)}]
    : {blocked:true, blockers:[], issue:null});
  const recover = vi.fn();
  const user = userEvent.setup();
  render(<ExperimentHistory projectId={"a".repeat(64)} locked recover={recover}/>);
  await user.click(screen.getByText("Load history"));
  expect(await screen.findByRole("alert")).toBeTruthy();
  expect(screen.queryByText(/01234567/)).toBeNull();
  await user.click(screen.getByText("Inspect Recovery"));
  expect(recover).toHaveBeenCalledOnce();
});
