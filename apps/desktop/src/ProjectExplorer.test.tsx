// @vitest-environment jsdom

import { invoke } from "@tauri-apps/api/core";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { ProjectExplorer } from "./ProjectExplorer";
import type { ProjectReport } from "./projectContract";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const bridge = vi.mocked(invoke);

const report: ProjectReport = {
  name: "example-project", root: "C:\\local\\example-project", complete: true, warnings: [],
  entries: [{ path: "src", kind: "directory" }, { path: "src/index.ts", kind: "file" }],
  intelligence: {
    ecosystems: [{
      name: "JavaScript / TypeScript", basis: "inferred",
      evidence: [{ path: "package.json", detail: "Recognized filename" }],
    }],
    languages: [], packageManagers: [], frameworks: [], git: null,
    manifests: [{ path: "package.json", name: "example", version: "1.0.0", dependencies: ["vitest"] }],
    candidates: [{
      name: "Package test script", kind: "test", workingDirectory: ".", confidence: "declared",
      command: { executable: "npm", args: ["run", "test"] },
      evidence: [{ path: "package.json", detail: "Declares scripts.test" }],
    }],
  },
};

beforeEach(() => { bridge.mockReset(); });
afterEach(cleanup);

test("opens a project and presents directory contents and sourced suggestions", async () => {
  const user = userEvent.setup();
  bridge.mockResolvedValue(report);
  render(<ProjectExplorer />);

  await user.tab();
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Open Project" }));
  await user.keyboard("{Enter}");

  expect(await screen.findByRole("heading", { name: "example-project" })).toBeTruthy();
  expect(screen.getByText(report.root)).toBeTruthy();
  const summary = screen.getByText("src", { selector: "summary" });
  expect(summary.closest("details")?.open).toBe(false);
  await user.click(summary);
  expect(summary.closest("details")?.open).toBe(true);
  expect(screen.getByText("index.ts")).toBeTruthy();
  expect(screen.getByText("Declared dependencies vitest")).toBeTruthy();
  expect(screen.getByText("Declares scripts.test", { exact: false })).toBeTruthy();
  expect(screen.getByText("Suggested, unexecuted command", { exact: false })).toBeTruthy();
  expect(screen.queryByRole("button", { name: /run/i })).toBeNull();
});

test("gives explicit empty, unsupported and incomplete feedback, then clears it on close", async () => {
  const user = userEvent.setup();
  bridge.mockResolvedValueOnce({
    ...report, entries: [], complete: false,
    warnings: [{ path: "package.json", code: "malformedManifest" }],
    intelligence: { ...report.intelligence, ecosystems: [], candidates: [], manifests: [] },
  }).mockResolvedValueOnce(null);
  render(<ProjectExplorer />);

  await user.click(screen.getByRole("button", { name: "Open Project" }));
  expect(await screen.findByText(/No files or directories/)).toBeTruthy();
  expect(screen.getByText(/No supported ecosystem/)).toBeTruthy();
  expect(screen.getByText(/Scan incomplete/)).toBeTruthy();
  expect(screen.getByText(/Could not parse this manifest/)).toBeTruthy();

  await user.click(screen.getByRole("button", { name: "Close Project" }));
  expect(await screen.findByText(/Open a local folder/)).toBeTruthy();
  expect(screen.queryByText(report.root)).toBeNull();
  expect(screen.queryByText(/Scan incomplete/)).toBeNull();
});

test("shows loading and replaces it with a directory error", async () => {
  const user = userEvent.setup();
  let fail: (reason: string) => void = () => undefined;
  bridge.mockImplementationOnce(() => new Promise((_, reject) => { fail = reject; }));
  render(<ProjectExplorer />);

  const open = screen.getByRole<HTMLButtonElement>("button", { name: "Open Project" });
  await user.click(open);
  expect(screen.getByRole("status").textContent).toBe("Opening project…");
  expect(open.disabled).toBe(true);
  fail("linkedRoot");

  expect((await screen.findByRole("alert")).textContent).toContain("contains a link");
  expect(open.disabled).toBe(false);
});
