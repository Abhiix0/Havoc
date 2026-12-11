# Foundation development environment

## Verified environment

Phase 01 started from a clean `main` at `10a3d6645019497c23886b70c02596610fc1366d`. The annotated `legacy-v1` tag still resolves to `1d0d2e2333cdb5ec58d7b6a06f7acee812a49e6e`. The MIT license, historical archive and demonstration fixture match the Phase 00 completion commit.

| Prerequisite | Observed |
|---|---|
| Operating system | Windows x64, NT build 26300 |
| Rust and Cargo | 1.99.0, stable `x86_64-pc-windows-msvc` active and default |
| Rustfmt | 1.10.0-stable |
| Clippy | Missing from the active toolchain. Blocks the required workspace quality gate. |
| Node.js and npm | 24.13.0 and 11.6.2 |
| Microsoft C++ Build Tools | Visual Studio 2022 Build Tools 17.14.37710.0 with x64/x86 C++ tools. MSVC linker 14.44.35229.0 found in the installation. |
| Windows SDK | 10.0.26100.0 library directory detected |
| Microsoft Edge WebView2 Runtime | 158.0.4370.61 registered |

Windows x64 is the Phase 01 development target checked here. The audit verified installed native prerequisites. Native compilation and graphics were not exercised. Linux, macOS and Windows ARM64 were not tested. This scope leaves release platform decisions open.

## Setup

1. Follow the [Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/#windows). If missing, use Visual Studio Installer to install **Desktop development with C++**, including the MSVC x64/x86 tools and a Windows SDK. If WebView2 is missing, install the Evergreen Runtime from [Microsoft WebView2](https://developer.microsoft.com/microsoft-edge/webview2/).
2. Install Rust through [rustup](https://rustup.rs/) and use the stable MSVC toolchain. Install Node.js 24 LTS with npm from [Node.js](https://nodejs.org/).
3. Add the missing Rust component from PowerShell as the current user. This machine already has Rustfmt.

```powershell
rustup component add clippy --toolchain stable-x86_64-pc-windows-msvc
cargo clippy --version
```

## Verification commands

```powershell
git status --short --branch
git log -7 --oneline
git rev-parse HEAD
git rev-parse 'legacy-v1^{commit}'
git diff --exit-code 10a3d66 -- LICENSE fixtures docs/legacy
[Environment]::OSVersion.VersionString
[Runtime.InteropServices.RuntimeInformation]::OSArchitecture
rustc -Vv
cargo -V
rustup show
rustup component list --installed
cargo fmt --version
cargo clippy --version
node -v
npm.cmd -v
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
& $vswhere -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationVersion
Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\Lib"
Get-ChildItem 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients','HKCU:\SOFTWARE\Microsoft\EdgeUpdate\Clients' -ErrorAction SilentlyContinue |
    Get-ItemProperty | Where-Object { $_.name -match 'WebView2' } | Select-Object name,pv
```

Git warned that it could not read the per-user global ignore file in this execution environment. Repository status and tracked integrity checks completed.
