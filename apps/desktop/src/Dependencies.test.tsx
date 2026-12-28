// @vitest-environment jsdom
import { invoke } from "@tauri-apps/api/core";
import { render, screen, fireEvent, cleanup, waitFor } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { Dependencies } from "./Dependencies";
import { isDependencyView } from "./dependencyContract";
vi.mock("@tauri-apps/api/core", () => ({invoke: vi.fn()}));
afterEach(cleanup);

const projectId = "a".repeat(64);
const id = "12345678-1234-1234-1234-123456789abc";
const review = {
  project:projectId,resource:id,ecosystem:"python",version:"3.12.16",mapping:null,image:"docker.io/library/python@sha256:"+projectId,
  image_id:"sha256:"+projectId,platform:"linux/amd64",input_digest:projectId,lock_sha256:projectId,
  manifest_sha256:projectId,roots:["example==1.0"],expanded_bytes:512,
  artifacts:{"example-1.0-py3-none-any.whl":projectId},
};
const plan={projectId,id,stage:"review",remainingMs:10000,message:null,review};

test("rejects stale projects, malformed inventories and missing review data",()=>{
  expect(isDependencyView(plan,projectId)).toBe(true);
  expect(isDependencyView(plan,"b".repeat(64))).toBe(false);
  for(const invalid of [null,{...review,resource:"changed"},{...review,artifacts:{}},{...review,expanded_bytes:33554433}])
    expect(isDependencyView({...plan,review:invalid},projectId)).toBe(false);
});

test("native authorization does not invoke start until Provision is selected",async()=>{
  let stage="review";
  const bridge=vi.mocked(invoke);
  bridge.mockImplementation(async command=>{
    if(command==="dependency_status") return {...plan,stage};
    if(command==="authorize_dependencies") stage="authorized";
    return undefined;
  });
  const invalidate=vi.fn();
  render(<Dependencies projectId={projectId} locked={false} invalidate={invalidate}/>);
  fireEvent.click(await screen.findByText("Authorize dependencies"));
  expect(invalidate).toHaveBeenCalledOnce();
  const button=await screen.findByText("Provision");
  expect(bridge).not.toHaveBeenCalledWith("start_dependencies",expect.anything());
  fireEvent.click(button);
  await waitFor(()=>expect(bridge).toHaveBeenCalledWith("start_dependencies",{request:{id,projectId}}));
});

test("npm review requires a mapping and the pinned Node profile",()=>{
  const npm={...review,ecosystem:"npm",mapping:projectId,image:"docker.io/library/node@sha256:"+projectId,version:"24.24.0",artifacts:{"example.tgz":projectId}};
  expect(isDependencyView({...plan,review:npm},projectId)).toBe(true);
  expect(isDependencyView({...plan,review:{...npm,mapping:null}},projectId)).toBe(false);
  expect(isDependencyView({...plan,review:{...npm,image:review.image}},projectId)).toBe(false);
});
