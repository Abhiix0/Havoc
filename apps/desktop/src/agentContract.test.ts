import {expect,it} from "vitest";
import {validAgent,agentConfig} from "./agentContract";
it("requires exact connection and review identity",()=>{
 const idle={state:"disabled",id:null,code:null,project:null,operation:null,review:false,family:null,executable:null};
 expect(validAgent(idle)).toBe(true);
 expect(validAgent({...idle,review:true})).toBe(false);
 const pending={...idle,state:"pending",id:"12345678-0000-0000-0000-000000000000",project:"fixture",code:"012345"};
 expect(validAgent(pending)).toBe(true);
 expect(validAgent({...pending,token:"canary"})).toBe(false);
 expect(validAgent({...pending,state:"paired"})).toBe(false);
});

it("copies a two-line TOML command for the local MCP executable only",()=>{
 const path="D:\\My Projects\\release\\havoc-mcp.exe";
 expect(agentConfig(path)?.split("\n")).toEqual(["[mcp_servers.havoc]", "command = "+JSON.stringify(path)]);
 for(const invalid of [null,"..\\havoc-mcp.exe","C:\\..\\havoc-mcp.exe","D:\\other.exe",path+"\n","\\\\server\\havoc-mcp.exe"])
   expect(agentConfig(invalid)).toBeNull();
});
