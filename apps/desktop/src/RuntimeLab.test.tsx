// @vitest-environment jsdom

import { invoke } from "@tauri-apps/api/core";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { RuntimeLab } from "./RuntimeLab";
import type { RuntimeView } from "./runtimeContract";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const bridge = vi.mocked(invoke);
const id = "01234567-1234-4321-9876-123456abcdef";
const digest = "b".repeat(64);
const empty: RuntimeView = { plan: null, authorization: "required", progress: null, result: null, recoveryPending: false };
const prepared: RuntimeView = { ...empty, plan: {
  id, fixture: "defensive", baseline: { id, digest }, faultSnapshot: { id, digest },
  image: { id: digest, reference: "pinned" }, network: "disabled", topology: "single container",
  schedule: { fault: "latency", requests: [2], delayMs: 200, restoreService: false },
  observationRequests: 5, totalMs: 28000,
  limits: { cpuMillis: 500, memoryMib: 64, pids: 16, tmpMib: 16, timeoutMs: 8000, outputBytes: 16384 },
} };

beforeEach(() => { bridge.mockReset(); });
afterEach(cleanup);

test("malformed responses leave preparation unavailable", async () => {
  bridge.mockResolvedValue({ plan: { id } });
  render(<RuntimeLab />);
  expect((await screen.findByRole("alert")).textContent).toContain("Could not verify");
  expect(screen.getByRole("button", { name: "Prepare runtime plan" })).toHaveProperty("disabled", true);
});

test("surfaces unavailable isolation before a plan can be approved", async () => {
  const user = userEvent.setup();
  bridge.mockImplementation(async (command) => {
    if (command === "list_runtime_fixtures") return { fixtures: ["defensive", "fragile"], faults: ["latency"] };
    if (command === "prepare_runtime") throw "Start Docker Desktop with the Linux engine selected.";
    return empty;
  });
  render(<RuntimeLab />);
  const prepare = screen.getByRole("button", { name: "Prepare runtime plan" });
  await waitFor(() => expect(prepare).toHaveProperty("disabled", false));
  await user.click(prepare);
  expect((await screen.findByRole("alert")).textContent).toContain("Start Docker Desktop");
  expect(screen.queryByRole("button", { name: "Start runtime experiment" })).toBeNull();
});

test("does not start without approval and shows cancelled results without fabricated evidence", async () => {
  const user = userEvent.setup();
  let requests = 0;
  bridge.mockImplementation(async (command) => {
    switch (command) {
      case "list_runtime_fixtures": return { fixtures: ["defensive", "fragile"], faults: ["latency"] };
      case "prepare_runtime": return prepared;
      case "authorize_runtime": return ++requests === 1 ? prepared : { ...prepared, authorization: "approved" };
      case "start_runtime": return { ...prepared, authorization: "consumed", progress: "baseline" };
      case "cancel_runtime": return { ...empty, result: { id, fixture: "defensive",
        schedule: prepared.plan?.schedule, recovery: "unverified", cleanupVerified: true,
        baseline: { verdict: "cancelled", timeline: null, metrics: null, cleanupVerified: true },
        fault: { verdict: "notRun", timeline: null, metrics: null, cleanupVerified: null },
      } };
      default: return empty;
    }
  });
  render(<RuntimeLab />);
  const prepare = screen.getByRole("button", { name: "Prepare runtime plan" });
  await waitFor(() => expect(prepare).toHaveProperty("disabled", false));
  await user.click(prepare);
  const approve = await screen.findByRole("button", { name: "Request runtime approval" });
  const start = screen.getByRole("button", { name: "Start runtime experiment" });
  await user.click(approve);
  await waitFor(() => expect(approve).toHaveProperty("disabled", false));
  expect(start).toHaveProperty("disabled", true);
  await user.click(approve);
  await waitFor(() => expect(start).toHaveProperty("disabled", false));
  await user.click(start);
  await user.click(await screen.findByRole("button", { name: "Cancel runtime experiment" }));
  expect(await screen.findByText("cancelled")).toBeTruthy();
  expect(screen.getByText("Cleanup: Verified")).toBeTruthy();
  expect(screen.queryByText(/successful \/.*attempts/)).toBeNull();
});
