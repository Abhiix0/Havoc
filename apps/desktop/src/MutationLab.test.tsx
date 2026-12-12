// @vitest-environment jsdom

import { invoke } from "@tauri-apps/api/core";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { MutationLab } from "./MutationLab";
import type { Mutation, MutationView, Observation } from "./mutationContract";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const bridge = vi.mocked(invoke);
const id = "01234567-1234-4321-9876-123456abcdef";
const digest = "a".repeat(64);
const edit: Mutation = {
  id: digest, operator: "comparison", language: "python", path: "subject.py", sourceHash: digest,
  range: { start: 42, end: 44 }, location: { line: 2, column: 18 }, original: ">=", replacement: ">",
};
const empty: MutationView = { plan: null, authorization: "required", progress: null, result: null, recoveryPending: false };
const prepared: MutationView = {
  ...empty,
  plan: {
    id, fixture: "python", scope: { id, kind: "fixture" }, baseline: { id, digest },
    tests: {
      image: { id: digest, reference: "pinned-fixture" }, executable: "python3", arguments: ["check.py"],
      limits: { cpuMillis: 500, memoryMib: 64, pids: 16, tmpMib: 16, timeoutMs: 5000, outputBytes: 16384 },
      network: "disabled",
    },
    mutants: [{ diff: { mutation: edit, changedHash: digest }, snapshot: { id, digest } }],
    maxMutants: 6, maxTotalMs: 35000,
  },
};
const observation: Observation = {
  verdict: "passed", reason: "Verified assertions.", evidence: "HAVOC:passed",
  durationMs: 14, exitCode: 0, cleanupVerified: true,
};
const discovery = { candidates: [], source: { files: [], warnings: [], incomplete: false }, truncated: false };
const project = { root: "C:/owned-project", name: "Selected project" };
const options = [{ fixture: "python", candidates: [edit] }];

beforeEach(() => { bridge.mockReset(); });
afterEach(cleanup);

test("loads fixture data and keeps controls disabled for malformed responses", async () => {
  bridge.mockImplementation(() => new Promise(() => {}));
  const { unmount } = render(<MutationLab project={null} />);
  expect(screen.getByRole("status").textContent).toContain("Loading mutation fixtures");
  unmount();

  bridge.mockResolvedValue({ authorization: true });
  render(<MutationLab project={null} />);
  expect((await screen.findByRole("alert")).textContent).toContain("Could not verify");
  expect(screen.getByRole("button", { name: "Prepare mutation plan" })).toHaveProperty("disabled", true);
});

test("shows an unsupported project and drops a stale scan after project switching", async () => {
  const user = userEvent.setup();
  let finish: (response: unknown) => void = () => {};
  bridge.mockImplementation(async (command) => {
    if (command === "list_mutation_fixtures") return options;
    if (command === "discover_project_mutations") return new Promise((resolve) => { finish = resolve; });
    return empty;
  });
  const { rerender } = render(<MutationLab project={project} />);
  await user.click(screen.getByRole("button", { name: "Discover project mutations" }));
  expect(screen.getByText("Parsing eligible project sources…")).toBeTruthy();
  rerender(<MutationLab project={{ root: "C:/other", name: "New project" }} />);
  await act(async () => { finish({ ...discovery, candidates: [edit] }); });
  expect(screen.getAllByText("subject.py:2:18 · Comparison")).toHaveLength(1);
  expect(screen.queryByText("Selected project · discovery only")).toBeNull();
  await user.click(screen.getByRole("button", { name: "Discover project mutations" }));
  await act(async () => { finish(discovery); });
  expect(await screen.findByText("No supported source files parsed.")).toBeTruthy();
});

test("requires native approval and renders cancellation results without inventing a score", async () => {
  const user = userEvent.setup();
  let approval = 0;
  let current = empty;
  const running: MutationView = { ...prepared, authorization: "consumed", progress: { baselineFinished: true, finished: 0, total: 1 } };
  bridge.mockImplementation(async (command) => {
    switch (command) {
      case "list_mutation_fixtures": return options;
      case "prepare_mutation": return prepared;
      case "authorize_mutation": return ++approval === 1 ? prepared : { ...prepared, authorization: "approved" };
      case "start_mutation": current = running; return current;
      case "cancel_mutation": current = {
        ...empty,
        result: {
          id, fixture: "python", baseline: observation,
          mutants: [{ diff: { mutation: edit, changedHash: digest }, observation: { ...observation, verdict: "notRun", evidence: null } }],
          score: { percent: null, denominator: 0, counts: { killed: 0, survived: 0, invalid: 0, timedOut: 0, cancelled: 0, inconclusive: 0, notRun: 1 } },
          stop: "cancelled", cleanupVerified: true,
        },
      }; return current;
      default: return current;
    }
  });
  render(<MutationLab project={null} />);
  const prepare = screen.getByRole("button", { name: "Prepare mutation plan" });
  await waitFor(() => expect(prepare).toHaveProperty("disabled", false));
  await user.click(prepare);
  const approve = await screen.findByRole("button", { name: "Request mutation approval" });
  const start = screen.getByRole("button", { name: "Start mutation experiment" });
  await user.click(approve);
  await waitFor(() => expect(approve).toHaveProperty("disabled", false));
  expect(start).toHaveProperty("disabled", true);
  await user.click(approve);
  await waitFor(() => expect(start).toHaveProperty("disabled", false));
  await user.click(start);
  await user.click(await screen.findByRole("button", { name: "Cancel mutation experiment" }));
  expect(await screen.findByText(/Unavailable.*0 conclusive/)).toBeTruthy();
  expect(screen.getByText("Cleanup: Verified")).toBeTruthy();
  expect(bridge).toHaveBeenCalledWith("cancel_mutation", { request: { id } });
});
