// @vitest-environment jsdom

import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { ExecutionLab } from "./ExecutionLab";
import type { LabSnapshot, Outcome, Scenario } from "./executionContract";
import { cancelLabRun, getLabRun, listLabFixtures, startLabFixture } from "./ipc";

vi.mock("./ipc", () => ({
  cancelLabRun: vi.fn(),
  getLabRun: vi.fn(),
  listLabFixtures: vi.fn(),
  startLabFixture: vi.fn(),
}));
const choices = vi.mocked(listLabFixtures);
const start = vi.mocked(startLabFixture);
const read = vi.mocked(getLabRun);
const cancel = vi.mocked(cancelLabRun);

function snapshot(id: number, text: string, scenario: Scenario = "success"): LabSnapshot {
  return {
    scenario,
    outcome: null,
    run: {
      id, state: "running", elapsedMs: 10, result: null,
      output: [
        { stream: "stdout", text, truncated: false },
        { stream: "stderr", text: "", truncated: false },
      ],
    },
  };
}

function finished(run: LabSnapshot, outcome: Outcome): LabSnapshot {
  return {
    ...run,
    outcome,
    run: {
      ...run.run, elapsedMs: 500, state: "finished",
      result: {
        reason: outcome === "cancelled" ? "cancelled" : "exited",
        exitCode: outcome === "cancelled" ? null : outcome === "failed" ? 7 : 0,
        cleanup: "verified", error: null,
      },
    },
  };
}

beforeEach(() => {
  vi.resetAllMocks();
  choices.mockResolvedValue([
    { id: "success", label: "Successful exit" },
    { id: "failure", label: "Nonzero exit" },
    { id: "delayed", label: "Delayed completion" },
  ]);
  read.mockImplementation(() => new Promise(() => {}));
});
afterEach(cleanup);

async function runFixture() {
  const user = userEvent.setup();
  await screen.findByRole("option", { name: "Successful exit" });
  await user.click(screen.getByRole("button", { name: "Run Fixture" }));
  return user;
}

test("loads fixture choices before enabling execution", async () => {
  let loaded: (items: Awaited<ReturnType<typeof listLabFixtures>>) => void = () => undefined;
  choices.mockImplementationOnce(() => new Promise((resolve) => { loaded = resolve; }));
  render(<ExecutionLab />);

  const button = screen.getByRole<HTMLButtonElement>("button", { name: "Run Fixture" });
  expect(button.disabled).toBe(true);
  expect(screen.getByRole("status", { name: "Execution state" }).textContent).toBe("Loading scenarios");
  await act(async () => { loaded([{ id: "success", label: "Successful exit" }]); });
  expect(button.disabled).toBe(false);
});

test("renders running output, polls the current ID and shows terminal details", async () => {
  start.mockResolvedValueOnce(snapshot(1, "Incremental stdout"));
  read.mockResolvedValueOnce(finished(snapshot(1, "Completed stdout"), "passed"));
  render(<ExecutionLab />);

  await runFixture();
  expect(screen.getByRole("status", { name: "Execution state" }).textContent).toBe("Running");
  expect(screen.getByLabelText("Standard output").textContent).toBe("Incremental stdout");
  const terminal = await screen.findByRole("status", { name: "Fixture result" });
  expect(terminal.textContent).toBe("Passed");
  expect(read).toHaveBeenCalledWith(1);
  expect(screen.getByLabelText("Standard output").textContent).toBe("Completed stdout");
  expect(screen.getByText("500 ms")).toBeTruthy();
  expect(screen.getByText("Process exited")).toBeTruthy();
});

test("requests cancellation for the current fixture only", async () => {
  const active = snapshot(2, "Waiting", "delayed");
  start.mockResolvedValueOnce(active);
  cancel.mockResolvedValueOnce(finished(active, "cancelled"));
  render(<ExecutionLab />);
  const user = userEvent.setup();
  await screen.findByRole("option", { name: "Delayed completion" });
  await user.selectOptions(screen.getByLabelText("Fixture scenario"), "delayed");
  await user.click(screen.getByRole("button", { name: "Run Fixture" }));
  await user.click(screen.getByRole("button", { name: "Cancel Run" }));

  expect(start).toHaveBeenCalledWith("delayed");
  expect(cancel).toHaveBeenCalledExactlyOnceWith(2);
  expect((await screen.findByRole("status", { name: "Fixture result" })).textContent).toBe("Cancelled");
});

test("displays native start errors and a separate nonzero fixture result", async () => {
  start.mockRejectedValueOnce(new Error("A fixture is already running."));
  start.mockResolvedValueOnce(finished(snapshot(3, "", "failure"), "failed"));
  render(<ExecutionLab />);

  const user = await runFixture();
  expect((await screen.findByRole("alert")).textContent).toBe("A fixture is already running.");
  await user.selectOptions(screen.getByLabelText("Fixture scenario"), "failure");
  await user.click(screen.getByRole("button", { name: "Run Fixture" }));
  expect((await screen.findByRole("status", { name: "Fixture result" })).textContent).toBe("Failed");
  expect(screen.getByText("7")).toBeTruthy();
  expect(screen.queryByRole("alert")).toBeNull();
});

test("ignores an old poll that resolves after a new run starts", async () => {
  const first = snapshot(4, "First");
  let oldPoll: (value: LabSnapshot) => void = () => undefined;
  read.mockImplementationOnce(() => new Promise((resolve) => { oldPoll = resolve; }));
  start.mockResolvedValueOnce(first).mockResolvedValueOnce(snapshot(5, "Second"));
  cancel.mockResolvedValueOnce(finished(first, "cancelled"));
  render(<ExecutionLab />);

  const user = await runFixture();
  await waitFor(() => expect(read).toHaveBeenCalledWith(4));
  await user.click(screen.getByRole("button", { name: "Cancel Run" }));
  await screen.findByText("Cancelled");
  await user.click(screen.getByRole("button", { name: "Run Fixture" }));
  await act(async () => { oldPoll(snapshot(4, "Stale")); });

  expect(screen.getByLabelText("Standard output").textContent).toBe("Second");
  expect(screen.queryByText("Stale")).toBeNull();
});

test("renders truncated output as text with a clear warning", async () => {
  const frame = snapshot(6, "<img src=x onerror=alert(1)>");
  frame.run.output[0].truncated = true;
  start.mockResolvedValueOnce(finished(frame, "passed"));
  const { container } = render(<ExecutionLab />);

  await runFixture();
  expect(await screen.findByText("Output truncated")).toBeTruthy();
  expect(screen.getByLabelText("Standard output").textContent).toBe("<img src=x onerror=alert(1)>");
  expect(container.querySelector("img")).toBeNull();
});
