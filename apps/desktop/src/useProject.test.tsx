// @vitest-environment jsdom

import { invoke } from "@tauri-apps/api/core";
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { openProject } from "./ipc";
import type { ProjectReport } from "./projectContract";
import { useProject } from "./useProject";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const bridge = vi.mocked(invoke);

const alpha: ProjectReport = {
  root: "C:\\Example\\alpha", name: "alpha", complete: true, entries: [],
  warnings: [], intelligence: {
    ecosystems: [], languages: [], packageManagers: [], frameworks: [],
    manifests: [], git: null, candidates: [],
  },
};
const beta = { ...alpha, root: "C:\\Example\\beta", name: "beta" };

beforeEach(() => { bridge.mockReset(); });
afterEach(cleanup);

test("opens through a native picker command without a caller-supplied path", async () => {
  bridge.mockResolvedValue(alpha);

  const { result } = renderHook(useProject);
  await act(async () => { await result.current.open(); });

  expect(bridge).toHaveBeenCalledExactlyOnceWith("open_project");
  expect(result.current.state).toEqual({ status: "ready", report: alpha });
});

test("canceling a new selection restores the existing report", async () => {
  bridge.mockResolvedValueOnce(alpha).mockResolvedValueOnce(null);

  const { result } = renderHook(useProject);
  await act(async () => { await result.current.open(); });
  await act(async () => { await result.current.open(); });

  expect(result.current.state).toEqual({ status: "ready", report: alpha });
});

test("shows a safe directory error without retaining stale project data", async () => {
  bridge.mockResolvedValueOnce(alpha).mockRejectedValueOnce("missingRoot");

  const { result } = renderHook(useProject);
  await act(async () => { await result.current.open(); });
  await act(async () => { await result.current.open(); });

  expect(result.current.state).toEqual({
    status: "error", report: null, message: "The selected directory no longer exists.",
  });
});

test("closing and switching invalidates an older refresh response", async () => {
  let completeRefresh: (report: ProjectReport) => void = () => {
    throw new Error("The refresh never started.");
  };
  bridge.mockResolvedValueOnce(alpha).mockImplementationOnce(() => new Promise((resolve) => {
    completeRefresh = resolve;
  })).mockResolvedValueOnce(null).mockResolvedValueOnce(beta);

  const { result } = renderHook(useProject);
  await act(async () => { await result.current.open(); });
  let pending: Promise<void> | undefined;
  act(() => { pending = result.current.refresh(); });
  expect(result.current.state).toEqual({ status: "refreshing", report: null });
  await act(async () => { await result.current.close(); });
  expect(result.current.state).toEqual({ status: "idle", report: null });
  await act(async () => { await result.current.open(); });
  await act(async () => {
    completeRefresh(alpha);
    await pending;
  });

  expect(result.current.state).toEqual({ status: "ready", report: beta });
  expect(bridge.mock.calls.map(([command]) => command)).toEqual([
    "open_project", "refresh_project", "close_project", "open_project",
  ]);
});

test("rejects paths that escape the report and malformed nested candidate data", async () => {
  bridge.mockResolvedValueOnce({ ...alpha, entries: [{ path: "../outside", kind: "file" }] });
  await expect(openProject()).rejects.toThrow("returned invalid data");

  const candidate = {
    kind: "test", name: "test", confidence: "declared", evidence: [],
    workingDirectory: ".", command: { executable: "npm", args: ["test", 1] },
  };
  bridge.mockResolvedValueOnce({
    ...alpha, intelligence: { ...alpha.intelligence, candidates: [candidate] },
  });
  await expect(openProject()).rejects.toThrow("returned invalid data");
});

test("redacts unexpected transport errors", async () => {
  bridge.mockRejectedValueOnce("internal path and diagnostic");
  await expect(openProject()).rejects.toThrow("Could not communicate with the project inspector.");
});
