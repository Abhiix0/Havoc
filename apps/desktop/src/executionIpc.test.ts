import { invoke } from "@tauri-apps/api/core";
import { beforeEach, expect, test, vi } from "vitest";
import { checkEnvironment, diagnosticReason, cancelLabRun, getLabRun, listLabFixtures, startLabFixture } from "./ipc";
import type { LabSnapshot } from "./executionContract";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const bridge = vi.mocked(invoke);

const running: LabSnapshot = {
  scenario: "success",
  run: {
    id: 11, state: "running", elapsedMs: 50, result: null,
    output: [
      { stream: "stdout", text: "fixture", truncated: false },
      { stream: "stderr", text: "", truncated: false },
    ],
  },
  outcome: null,
};

beforeEach(() => { bridge.mockReset(); });

test("lists only known fixture scenarios", async () => {
  bridge.mockResolvedValueOnce([{ id: "success", label: "Successful exit" }])
    .mockResolvedValueOnce([{ id: "project", label: "Imported project" }]);
  await expect(listLabFixtures()).resolves.toEqual([{ id: "success", label: "Successful exit" }]);
  await expect(listLabFixtures()).rejects.toThrow("fixture list is invalid");
});

test("starts a scenario by identifier without process configuration", async () => {
  bridge.mockResolvedValue(running);
  await expect(startLabFixture("success")).resolves.toEqual(running);
  expect(bridge).toHaveBeenCalledExactlyOnceWith("start_lab_fixture", { request: { scenario: "success" } });
  await expect(startLabFixture("failure")).rejects.toThrow("start response is invalid");
});

test("rejects stale IDs and mismatched terminal states", async () => {
  bridge.mockResolvedValueOnce(running)
    .mockResolvedValueOnce({ ...running, run: { ...running.run, state: "finished" } });
  await expect(getLabRun(12)).rejects.toThrow("run response is invalid");
  await expect(getLabRun(11)).rejects.toThrow("run response is invalid");
});

test("rejects excess output and stream mismatches", async () => {
  const output = [{ ...running.run.output[0], text: "x".repeat(64 * 1024 + 1) }, running.run.output[1]];
  bridge.mockResolvedValueOnce({ ...running, run: { ...running.run, output } })
    .mockResolvedValueOnce({ ...running, run: { ...running.run, output: [output[1], output[1]] } });
  await expect(getLabRun(11)).rejects.toThrow("run response is invalid");
  await expect(getLabRun(11)).rejects.toThrow("run response is invalid");
});

test("cancels only the supplied run ID and sanitizes transport errors", async () => {
  bridge.mockResolvedValueOnce(running).mockRejectedValueOnce("unknownRun").mockRejectedValueOnce("internal path");
  await expect(cancelLabRun(11)).resolves.toEqual(running);
  expect(bridge).toHaveBeenNthCalledWith(1, "cancel_lab_run", { request: { id: 11 } });
  await expect(cancelLabRun(12)).rejects.toThrow("no longer available");
  await expect(cancelLabRun(11)).rejects.toThrow("Could not complete the fixture request.");
});

test("fresh diagnostics preserve independent image states and reject missing checks", async () => {
  bridge.mockResolvedValueOnce([false, true]);
  await expect(checkEnvironment()).resolves.toEqual({python:false, node:true});
  expect(bridge).toHaveBeenCalledWith("check_environment", {request:{}});
  bridge.mockResolvedValueOnce([true]);
  await expect(checkEnvironment()).rejects.toThrow();
});

test("concurrent diagnostics share a single request and expose only safe guidance", async () => {
  bridge.mockResolvedValueOnce([true, false]);
  const first = checkEnvironment();
  expect(checkEnvironment()).toBe(first);
  expect(await first).toEqual({python:true, node:false});
  expect(diagnosticReason("Registry unavailable")).toContain("Recovery");
  expect(diagnosticReason("private path")).not.toContain("private path");
});
