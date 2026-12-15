import { useEffect, useRef, useState } from "react";
import { closeProject, openProject, refreshProject } from "./ipc";
import type { ProjectReport } from "./projectContract";

type ProjectState =
  | { status: "idle" | "opening" | "refreshing" | "closing"; report: null }
  | { status: "ready"; report: ProjectReport }
  | { status: "error"; report: null; message: string };

export function useProject() {
  const [state, setState] = useState<ProjectState>({ status: "idle", report: null });
  const request = useRef(0);

  useEffect(() => () => { request.current += 1; }, []);

  async function inspect(status: "opening" | "refreshing", expected?:string) {
    const previous = state.report;
    const ticket = ++request.current;
    setState({ status, report: null });
    try {
      const result = await (status === "opening" ? openProject(expected) : refreshProject());
      if (ticket !== request.current) return;
      const report = result ?? (status === "opening" ? previous : null);
      setState(report ? { status: "ready", report } : { status: "idle", report: null });
    } catch (error) {
      if (ticket !== request.current) return;
      setState({ status: "error", report: null, message: message(error) });
    }
  }

  async function close() {
    const ticket = ++request.current;
    setState({ status: "closing", report: null });
    try {
      await closeProject();
      if (ticket === request.current) setState({ status: "idle", report: null });
    } catch (error) {
      if (ticket === request.current) {
        setState({ status: "error", report: null, message: message(error) });
      }
    }
  }

  return { state, open: (expected?:string) => inspect("opening",expected), refresh: () => inspect("refreshing"), close };
}

function message(error: unknown): string {
  return error instanceof Error ? error.message : "Could not inspect the selected project.";
}
