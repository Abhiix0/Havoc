// @vitest-environment jsdom
import { invoke } from "@tauri-apps/api/core";
import { render, screen, fireEvent, cleanup } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { readSource } from "./ipc";
import { App } from "./App";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
afterEach(cleanup);
const bridge = vi.mocked(invoke);
const projectId = "a".repeat(64);
test("source rejects traversal, different files and oversized returns", async () => {
  await expect(readSource(projectId, "../x.py")).rejects.toThrow();
  expect(bridge).not.toHaveBeenCalled();
  bridge.mockResolvedValueOnce({ file: { path: "b.py" }, content: "x" });
  await expect(readSource(projectId, "a.py")).rejects.toThrow();
  bridge.mockResolvedValueOnce({ file: { path: "a.py" }, content: "x".repeat(131073) });
  await expect(readSource(projectId, "a.py")).rejects.toThrow();
});
test("visible selection stops at six and transfers without preparing", async () => {
  const candidates = Array.from({ length: 7 }, (_, i) => ({
    id: String(i).repeat(64),
    sourceHash: projectId,
    operator: "comparison",
    language: "python",
    path: "app.py",
    range: { start: i, end: i + 1 },
    location: { line: i + 1, column: 1 },
    original: "<",
    replacement: ">",
  }));
  bridge.mockImplementation(async (name) => {
    if (name === "open_project")
      return {
        projectId,
        name: "Demo",
        root: "D:/Demo",
        complete: true,
        warnings: [],
        entries: [],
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
    if (name === "discover_project_mutations")
      return { candidates, truncated: false, source: { files: [], warnings: [], incomplete: false } };
    throw "unavailable";
  });
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "Open Project" }));
  fireEvent.click(await screen.findByText("Open Analysis"));
  fireEvent.click(screen.getByText("Mutations"));
  fireEvent.click(screen.getByRole("button", { name: "Discover project mutations" }));
  fireEvent.click(await screen.findByText(/Select visible/));
  expect(screen.getByText("6 / 6 selected")).toBeTruthy();
  fireEvent.click(screen.getByText("Configure Experiment"));
  expect(screen.getByRole("heading", { name: "Experiments" })).toBeTruthy();
  expect(bridge.mock.calls.some(([name]) => name.startsWith("prepare_"))).toBe(false);
});
