// @vitest-environment jsdom
import { expect, test, vi } from "vitest";
import { fireEvent, render } from "@testing-library/react";
import { BrowserPreview, Splitter, displayTerm } from "./Ghost";

test("inspector resizing is directional and bounded", () => {
  const change = vi.fn();
  const { getByRole } = render(
    <Splitter label="Inspector" edge="right" min={260} max={480} value={476} onChange={change} />,
  );
  const handle = getByRole("separator", { name: "Inspector" });
  fireEvent.keyDown(handle, { key: "ArrowLeft" });
  fireEvent.keyDown(handle, { key: "Home" });
  expect(change.mock.calls).toEqual([[480], [260]]);
});

test("presentation keeps unknown outcomes distinct", () => {
  expect(displayTerm("killed")).toBe("Detected by tests");
  expect(displayTerm("inconclusive")).toBe("Not enough evidence");
  expect(displayTerm("completed")).toBe("completed");
});

import { recentProjects, Welcome } from "./Overview";

test("legacy recents require native confirmation and can be forgotten", () => {
  const id = "a".repeat(64);
  localStorage.setItem("havoc.recent.1", JSON.stringify([{id, root:"sample"}, {id, root:5}]));
  expect(recentProjects()).toHaveLength(1);
  const reopen = vi.fn();
  const view = render(<Welcome opener={null} environment={null} fixtures={vi.fn()} disabled={false} remember reopen={reopen}/>);
  fireEvent.click(view.getByTitle("sample"));
  expect(reopen).toHaveBeenCalledWith(id);
  fireEvent.click(view.getByText("Remove"));
  expect(recentProjects()).toEqual([]);
  view.unmount();
});

import { preferences } from "./workspace";

test("layout preserves explicit run preferences and bounded source sizes", () => {
  localStorage.setItem("havoc.ghost.1", JSON.stringify({font:24,autoOutput:false}));
  expect(preferences()).toMatchObject({font:24, autoOutput:false});
  localStorage.setItem("havoc.ghost.1", JSON.stringify({font:25,autoOutput:"false"}));
  expect(preferences()).toMatchObject({font:13, autoOutput:true});
  localStorage.removeItem("havoc.ghost.1");
});

test("browser preview offers no privileged controls or recent paths", () => {
  localStorage.setItem("havoc.recent.1", JSON.stringify([{id:"b".repeat(64), root:"private"}]));
  const view = render(<BrowserPreview/>);
  expect(view.getByText("Open Project")).toHaveProperty("disabled", true);
  expect(view.container.querySelector("button:enabled")).toBeNull();
  expect(view.container.textContent).not.toContain("private");
  view.unmount();
  localStorage.removeItem("havoc.recent.1");
});
