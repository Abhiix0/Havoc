// @vitest-environment jsdom
import { invoke } from "@tauri-apps/api/core";
import { act, render, screen, fireEvent, cleanup } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { readSource } from "./ipc";
import { App } from "./App";
import { Diff, Source } from "./Analysis";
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
test("shows typed errors and retries with inert text", async () => {
  bridge.mockRejectedValueOnce("oversizedFile");
  const content = "<button>inert</button>";
  bridge.mockResolvedValueOnce({
    file: { path: "a.html", language: null, sha256: projectId, bytes: content.length },
    content,
  });
  render(<Source project={{projectId} as Parameters<typeof Source>[0]["project"]} path="a.html" open={vi.fn()} />);
  expect((await screen.findByRole("alert")).textContent).toContain("128 KiB");
  fireEvent.click(screen.getByRole("button", { name: "Retry inspection" }));
  expect(await screen.findByText(content)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "inert" })).toBeNull();
});

test("source search locates a line beyond the initial render page", async () => {
  const content = "\n".repeat(6000) + "later match";
  bridge.mockResolvedValueOnce({
    file: { path: "a.txt", language: null, sha256: projectId, bytes: content.length }, content,
  });
  render(<Source project={{projectId} as Parameters<typeof Source>[0]["project"]} path="a.txt" open={vi.fn()} />);
  const search = await screen.findByRole("searchbox", {name: "Find in source"});
  expect(screen.queryByText("later match")).toBeNull();
  fireEvent.change(search, {target: {value: "later match"}});
  expect(screen.getByText("later match")).toBeTruthy();
  expect(screen.getByText("6001")).toBeTruthy();
});

test("diff shows stored expressions and adds only hash-matched context", async () => {
  const edit = {
    id: projectId, path: "a.py", language: "python", operator: "arithmetic",
    original: "+", replacement: "-", range: {start: 10, end: 11}, location: {line: 2, column: 2},
    sourceHash: projectId,
  } as const;
  const content = "# context\na+b";
  const actual = {...edit, range: {start: 11, end: 12}};
  const {rerender, unmount} = render(<Diff edit={actual} />);
  expect(screen.getByRole("region", {name: "Original"})).toBeTruthy();
  expect(screen.getByRole("region", {name: "Mutated"})).toBeTruthy();
  expect(screen.queryByText(/# context/)).toBeNull();
  bridge.mockResolvedValueOnce({
    file: {path: "a.py", language: "python", sha256: "b".repeat(64), bytes: content.length}, content,
  });
  rerender(<Diff edit={actual} projectId={projectId} />);
  await act(async () => {});
  expect(screen.queryByText(/# context/)).toBeNull();
  unmount();
  bridge.mockResolvedValueOnce({
    file: {path: "a.py", language: "python", sha256: projectId, bytes: content.length}, content,
  });
  render(<Diff edit={actual} projectId={projectId} />);
  expect(await screen.findByText(/matching the recorded SHA-256/)).toBeTruthy();
});

test("late responses cannot overwrite another project or file", async () => {
  const pending: Array<(value: unknown) => void> = [];
  bridge.mockImplementation(() => new Promise(resolve => pending.push(resolve)));
  const makeView = (id: string, path: string) =>
    <Source project={{projectId: id} as Parameters<typeof Source>[0]["project"]} path={path} open={vi.fn()} />;
  const {rerender} = render(makeView(projectId, "a.txt"));
  rerender(makeView(projectId, "b.txt"));
  rerender(makeView("b".repeat(64), "b.txt"));
  const preview = (path: string, content: string) => ({
    file: { path, language: null, sha256: projectId, bytes: content.length },
    content,
  });
  await act(async () => { pending[2](preview("b.txt", "current content")); });
  await screen.findByText("current content");
  await act(async () => {
    pending[1](preview("b.txt", "old project"));
    pending[0](preview("a.txt", "old file"));
  });
  expect(screen.getByText("current content")).toBeTruthy();
  expect(screen.queryByText("old project")).toBeNull();
  expect(screen.queryByText("old file")).toBeNull();
});

test("visible selection stops at six and transfers without preparing", async () => {
  const candidates = Array.from({ length: 7 }, (_, i) => ({
    id: String(i).repeat(64),
    sourceHash: projectId,
    operator: "comparison",
    language: i === 6 ? "typeScript" : "python",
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
      return { scope: {kind: "project"}, restriction: null, selectableIds: candidates.filter(m => m.language === "python").map(m => m.id), candidates, truncated: false, source: {
        files: [], warnings: [], incomplete: false, rejected: false, attemptedFiles: 0,
        skippedFiles: 0, bytesInspected: 0, exhausted: [],
      } };
    throw "unavailable";
  });
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "Open Project" }));
  fireEvent.click(await screen.findByText("Open Analysis"));
  fireEvent.click(screen.getByText("Testing Opportunities"));
  fireEvent.click(screen.getByRole("button", { name: "Discover project mutations" }));
  fireEvent.click(await screen.findByText(/Recommend up to 3/));
  expect(screen.getByText("3 / 6 selected")).toBeTruthy();
  fireEvent.click(screen.getByText(/Select visible/));
  expect(screen.getByText("6 / 6 selected")).toBeTruthy();
  expect(screen.getByText(/Inspectable only/)).toBeTruthy();
  expect(screen.getByRole("checkbox", {name: "Select " + candidates[6].id})).toHaveProperty("disabled", true);
  expect(screen.getAllByRole("button", {name: "View diff"})).toHaveLength(7);
  fireEvent.click(screen.getByText("Review experiment"));
  expect(screen.getByRole("heading", { name: "Experiments" })).toBeTruthy();
  expect(bridge.mock.calls.some(([name]) => name.startsWith("prepare_"))).toBe(false);
});

test("switches scopes while discovery is pending and renders only current metadata", async () => {
  const pending: Array<(response: unknown) => void> = [];
  const intelligence = {
    ecosystems: [], languages: [], packageManagers: [], frameworks: [],
    manifests: [], git: null, candidates: [],
  };
  bridge.mockImplementation(async (name) => {
    if (name === "open_project") return {
      projectId, name: "Demo", root: "D:/Demo", complete: true, warnings: [], intelligence,
      entries: [
        { kind: "directory", path: "src" },
        { kind: "file", path: "src/app.py" },
      ],
    };
    if (name === "discover_project_mutations") return new Promise(resolve => pending.push(resolve));
    throw "unavailable";
  });
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "Open Project" }));
  fireEvent.click(await screen.findByText("Open Analysis"));
  fireEvent.click(screen.getByText("Testing Opportunities"));
  fireEvent.click(screen.getByRole("button", { name: "Discover project mutations" }));
  fireEvent.change(screen.getByLabelText("Discovery scope"), {target: {value: "src"}});
  fireEvent.click(screen.getByRole("button", { name: "Discover directory mutations" }));
  const source = { files: [], warnings: [], rejected: false, incomplete: false,
    attemptedFiles: 2, skippedFiles: 2, bytesInspected: 24, exhausted: [] };
  await act(async () => {
    pending[1]({scope: {kind: "directory", path: "src"}, source, restriction: null, selectableIds: [], candidates: [], truncated: false});
  });
  expect(await screen.findByText(/Directory.*src.*2 attempted/)).toBeTruthy();
  await act(async () => {
    pending[0]({scope: {kind: "project"}, source: {...source, attemptedFiles: 96}, restriction: null, selectableIds: [], candidates: [], truncated: false});
  });
  expect(screen.queryByText(/96 attempted/)).toBeNull();
  expect(screen.getByText(/Directory.*src.*2 attempted/)).toBeTruthy();
});
