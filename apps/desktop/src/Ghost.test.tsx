// @vitest-environment jsdom
import { expect, test, vi } from "vitest";
import { fireEvent, render } from "@testing-library/react";
import { Splitter } from "./Ghost";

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
