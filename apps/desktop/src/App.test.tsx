// @vitest-environment jsdom

import { invoke } from "@tauri-apps/api/core";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { App } from "./App";

vi.mock("./RuntimeLab", () => ({ RuntimeLab: () => null }));
vi.mock("./MutationLab", () => ({ MutationLab: () => null }));
vi.mock("./SafetyLab", () => ({ SafetyLab: () => null }));
vi.mock("./ExecutionLab", () => ({ ExecutionLab: () => null }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const invokeMock = vi.mocked(invoke);
const response = { productName: "HAVOC Test Build", appVersion: "1.2.3", coreVersion: "4.5.6" };

beforeEach(() => {
  invokeMock.mockReset();
});
afterEach(cleanup);

test("shows a pending connection before metadata arrives", () => {
  invokeMock.mockImplementation(() => new Promise(() => {}));

  render(<App />);

  expect(screen.getByRole("status").textContent).toBe("Connecting to Rust…");
  expect(screen.queryByText("Application version")).toBeNull();
});

test("invokes get_app_info and displays the returned product and versions", async () => {
  invokeMock.mockResolvedValue(response);

  render(<App />);

  expect(await screen.findByText("Connected to Rust")).toBeTruthy();
  expect(invokeMock).toHaveBeenCalledExactlyOnceWith("get_app_info");
  for (const value of Object.values(response)) {
    expect(screen.getByText(value)).toBeTruthy();
  }
});

test("shows a safe error when invocation fails", async () => {
  invokeMock.mockRejectedValue("internal path and diagnostic");

  render(<App />);

  expect((await screen.findByRole("alert")).textContent).toBe(
    "Could not read application information from the desktop backend.",
  );
  expect(screen.queryByText(/internal path/)).toBeNull();
  expect(screen.queryByText("Application version")).toBeNull();
});

test("retries a failed request and replaces the error with returned data", async () => {
  invokeMock.mockRejectedValueOnce("bridge unavailable").mockResolvedValueOnce(response);

  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: "Retry connection" }));

  expect(screen.getByRole("status").textContent).toBe("Connecting to Rust…");
  expect(await screen.findByText(response.coreVersion)).toBeTruthy();
  expect(invokeMock).toHaveBeenCalledTimes(2);
  expect(screen.queryByRole("alert")).toBeNull();
});

test("reports malformed native data as a failed connection", async () => {
  invokeMock.mockResolvedValue({ ...response, coreVersion: 123 });

  render(<App />);

  expect(await screen.findByRole("alert")).toBeTruthy();
  expect(screen.queryByText("Connected to Rust")).toBeNull();
});

test("shows the workspace landmarks while the backend connects", () => {
  invokeMock.mockImplementation(() => new Promise(() => {}));
  render(<App />);

  const nav = screen.getByRole("navigation", { name: "Workspace" });
  expect(nav.querySelector("a")?.getAttribute("href")).toBe("#workspace");
  expect(screen.getByRole("main").id).toBe("workspace");
  expect(screen.getByRole("heading", { name: "Welcome to HAVOC" })).toBeTruthy();
  expect(screen.getByRole("region", { name: "Backend information" })).toBeTruthy();
});

test("can reach and activate retry with only the keyboard", async () => {
  const user = userEvent.setup();
  invokeMock.mockRejectedValueOnce("bridge unavailable").mockResolvedValueOnce(response);
  render(<App />);
  const retry = await screen.findByRole("button", { name: "Retry connection" });

  await user.tab();
  expect(document.activeElement).toBe(screen.getByRole("link", { name: "Welcome" }));
  await user.tab();
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Open Project" }));
  await user.tab();
  expect(document.activeElement).toBe(retry);
  await user.keyboard("{Enter}");

  expect(await screen.findByText("Connected to Rust")).toBeTruthy();
  expect(invokeMock).toHaveBeenCalledTimes(2);
});
