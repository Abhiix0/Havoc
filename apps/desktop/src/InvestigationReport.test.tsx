// @vitest-environment jsdom

import { invoke } from "@tauri-apps/api/core";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { InvestigationReport } from "./InvestigationReport";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const bridge = vi.mocked(invoke);
const id = "01234567-1234-4321-9876-123456abcdef";
const selection = { family: "sourceMutation", fixture: "python" };
const finding = {
  id: "a".repeat(64), experimentId: id, selection, rule: "cleanupPending", ruleVersion: 1,
  category: "safetyAndCleanup", severity: "blocking", confidence: "limited", completeness: "partial",
  title: "Owned resources require reconciliation", observed: "One pending resource.", interpretation: "Independent of workload.",
  limitation: "Limited to this run.", location: null, evidence: [{ kind: "transition", index: 0 }],
  guidance: { investigate: "Check status", why: "Cleanup is required", verify: "Reopen report", resolved: "Registry confirms cleanup" },
};
const report = {
  experimentId: id, ruleSetVersion: 1, selection, recordedConclusion: null, executionOutcome: "completed",
  completeness: "partial", cleanup: "recoveryRequired", unresolvedResources: 1,
  mutationScore: null, findings: [finding], omitted: 0, limitations: ["Limited evidence"],
};
beforeEach(() => { bridge.mockReset(); });
afterEach(cleanup);

test("opens a blocker and resolves its supporting transition", async () => {
  bridge.mockImplementation(async (command) => {
    if (command === "investigation_report") return report;
    if (command === "investigation_finding") return finding;
    if (command === "investigation_evidence") return {
      sequence: 0, observedAt: 1, lifecycle: { state: "terminal", outcome: "completed", cleanup: "recoveryRequired" },
    };
    throw new Error("unexpected command");
  });
  const user = userEvent.setup();
  render(<InvestigationReport experimentId={id} />);
  await user.click(screen.getByRole("button", { name: "Generate report" }));
  await user.click(await screen.findByRole("button", { name: finding.title }));
  await user.click(await screen.findByRole("button", { name: "Open evidence transition 0" }));
  expect((await screen.findByLabelText("Supporting evidence")).textContent).toContain("recoveryRequired");
  await user.click(screen.getByRole("button", {name:"Copy investigation prompt"}));
  const prompt = await navigator.clipboard.readText();
  expect(prompt).toContain(id);
  expect(prompt).toContain(finding.id);
  expect(prompt).toContain(JSON.stringify(finding.evidence));
  expect(prompt).toContain("Do not authorize or start");
  expect(bridge).toHaveBeenCalledWith("investigation_evidence", { request: { id, reference: finding.evidence[0] } });
});

test("displays a safe error for missing or mismatched reports", async () => {
  bridge.mockResolvedValue({ ...report, experimentId: "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa" });
  const user = userEvent.setup();
  render(<InvestigationReport experimentId={id} />);
  await user.click(screen.getByRole("button", { name: "Generate report" }));
  expect(await screen.findByRole("alert")).toBeTruthy();
  expect(screen.queryByText(finding.title)).toBeNull();
});

test("report summary preserves uncertainty and exact evidence identity", async () => {
  const user = userEvent.setup();
  bridge.mockImplementation(async command => command === "investigation_report" ? report : {
    plan:{id,selection,fingerprint:"sha256:"+"a".repeat(64),schemaVersion:1},
    createdAt:1, completedAt:2, conclusion:null, interrupted:false, unresolvedResources:1,
    observations:[], transitions:[],
  });
  render(<InvestigationReport document open={vi.fn()} experimentId={id}/>);
  await user.click(await screen.findByText("Copy report summary"));
  const text = await navigator.clipboard.readText();
  expect(text).toContain("Evidence: partial");
  expect(text).toContain("Cleanup: recoveryRequired");
  expect(text).toContain(finding.id);
  expect(text).toContain(JSON.stringify(finding.evidence));
});
