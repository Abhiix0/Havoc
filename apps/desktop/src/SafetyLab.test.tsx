// @vitest-environment jsdom

import { invoke } from "@tauri-apps/api/core";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { IsolationView } from "./isolationContract";
import { SafetyLab } from "./SafetyLab";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const bridge = vi.mocked(invoke);
const id = "13572468-1234-4321-9876-123456abcdef";
const available: IsolationView = {
  engine: { version: "29.3.1", image: "fixture" }, issue: null, plan: null,
  authorization: "required", running: null, result: null, recoveryPending: false,
};
const prepared: IsolationView = {
  ...available,
  plan: {
    id, scope: { id, kind: "fixture" }, snapshot: { id, digest: "a".repeat(64) }, scenario: "verify",
    isolation: { mode: "linuxContainer", network: "disabled" },
    image: { id: "image", reference: "pinned-image" },
    executable: "fixture", arguments: [],
    limits: { cpuMillis: 500, memoryMib: 64, pids: 16, tmpMib: 16, timeoutMs: 1000, outputBytes: 16384 },
  },
};

beforeEach(() => { bridge.mockReset(); });
afterEach(cleanup);

test("shows unavailable isolation and refuses to prepare", async () => {
  bridge.mockResolvedValue({ ...available, engine: null, issue: "Start Docker Desktop." });
  render(<SafetyLab />);
  expect((await screen.findByRole("alert")).textContent).toContain("Start Docker Desktop.");
  expect(screen.getByRole("button", { name: "Prepare isolated fixture" })).toHaveProperty('disabled', true);
});

test("rejects a malformed plan response", async () => {
  bridge.mockResolvedValue({ ...prepared, plan: { id, executable: "other" } });
  render(<SafetyLab />);
  expect((await screen.findByRole("alert")).textContent).toContain("Could not read isolation status.");
  expect(screen.queryByRole("button", { name: "Start isolated fixture" })).toBeNull();
});

test("requires native authorization and reports cancellation with unresolved cleanup", async () => {
  const user = userEvent.setup();
  const approved: IsolationView = { ...prepared, authorization: "approved" };
  const running: IsolationView = { ...prepared, authorization: "consumed", running: id };
  bridge.mockImplementation(async (command) => {
    switch (command) {
      case "recover_isolation": return available;
      case "prepare_isolation": return prepared;
      case "authorize_isolation": return approved;
      case "start_isolation": return running;
      case "cancel_isolation": return {
        ...available, recoveryPending: true,
        result: { outcome: "cancelled", exitCode: null, stdout: "", stderr: "", truncated: false,
          cleanupVerified: false, error: "Cleanup could not be verified." },
      };
      default: return running;
    }
  });
  render(<SafetyLab />);
  const prepare = screen.getByRole("button", { name: "Prepare isolated fixture" });
  await waitFor(() => expect(prepare).toHaveProperty('disabled', false));
  await user.click(prepare);
  const start = await screen.findByRole("button", { name: "Start isolated fixture" });
  expect(start).toHaveProperty('disabled', true);
  await user.click(screen.getByRole("button", { name: "Request native approval" }));
  await waitFor(() => expect(start).toHaveProperty('disabled', false));
  await user.click(start);
  await user.click(await screen.findByRole("button", { name: "Cancel isolated fixture" }));
  expect(await screen.findByRole("heading", { name: "Cancelled" })).toBeTruthy();
  expect(screen.getByRole("alert").textContent).toContain("Cleanup could not be verified.");
  expect(prepare).toHaveProperty('disabled', true);
  expect(bridge).toHaveBeenCalledWith("cancel_isolation", { request: { id } });
});
