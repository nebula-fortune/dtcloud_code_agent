#!/usr/bin/env pwsh
# quality-gate.sh 的 Windows 原生 PowerShell 移植，步骤与档位保持一致。
# 用法：pwsh scripts/quality-gate.ps1 [quick|full|release]
param(
    [ValidateSet("quick", "full", "release")]
    [string]$Mode = "full"
)

$ErrorActionPreference = "Stop"

# 原生命令不会触发 $ErrorActionPreference，统一检查 $LASTEXITCODE
function Invoke-Step {
    param([string]$Exe, [string[]]$Arguments)
    & $Exe @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "quality gate step failed: $Exe $($Arguments -join ' ') (exit $LASTEXITCODE)"
    }
}

function Require-Command {
    param([string]$Name, [string]$Hint)
    if (-not (Get-Command $Name -ErrorAction SilentlyContinue)) {
        Write-Error "$Name is required for full/release checks; $Hint"
        exit 127
    }
}

Invoke-Step node @("scripts/check-release-version.mjs")
Invoke-Step node @("--test", "scripts/*.test.mjs")
Invoke-Step cargo @("fmt", "--all", "--check")
Invoke-Step cargo @("clippy", "--workspace", "--all-targets", "--all-features", "--", "-D", "warnings")
Invoke-Step cargo @("check", "--manifest-path", "desktop/src-tauri/Cargo.toml", "--all-targets")
Invoke-Step npm @("run", "lint")
Invoke-Step npm @("run", "typecheck", "--workspaces", "--if-present")

if ($Mode -eq "quick") {
    Invoke-Step cargo @("test", "--workspace", "--lib")
    Invoke-Step npm @("test")
    exit 0
}

Invoke-Step cargo @("test", "--workspace")
Invoke-Step cargo @("clippy", "--manifest-path", "desktop/src-tauri/Cargo.toml", "--all-targets", "--", "-D", "warnings")
Invoke-Step cargo @("test", "--manifest-path", "desktop/src-tauri/Cargo.toml")
Invoke-Step npm @("run", "build")
Invoke-Step npm @("run", "test:coverage")
Invoke-Step npm @("run", "check:bundle")
Invoke-Step npm @("run", "test:e2e")

# JS 生产依赖漏洞扫描。npmmirror 镜像的 audit endpoint 返回 404，
# 固定走官方 registry，保证本机与 CI 行为一致。
Invoke-Step npm @("audit", "--omit=dev", "--registry=https://registry.npmjs.org")

Require-Command cargo-deny "install it with 'cargo install cargo-deny'"
Invoke-Step cargo @("deny", "check", "advisories", "licenses", "bans", "sources")

if ($Mode -eq "release") {
    Require-Command cargo-machete "install it with 'cargo install cargo-machete'"
    Require-Command codespell "install it with 'pip install codespell'"
    Invoke-Step cargo @("machete")
    Invoke-Step codespell @("-S", "*.lock,coverage,dist,target,node_modules", "-L", "ratatui,serde")
}
