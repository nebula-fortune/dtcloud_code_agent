#!/usr/bin/env pwsh
# quality-gate.sh 的 Windows 原生 PowerShell 移植，步骤与档位保持一致。
# 用法：pwsh scripts/quality-gate.ps1 [quick|full|release]
param(
    [ValidateSet("quick", "full", "release")]
    [string]$Mode = "full"
)

$ErrorActionPreference = "Stop"

# 原生命令不会触发 $ErrorActionPreference，统一检查退出码。
# Windows PowerShell 5.1 对 native stderr 的管道重定向不可靠（会抛 NativeCommandError），
# 因此用 Start-Process 把 stdout/stderr 重定向到 TEMP 文件；失败时回显日志尾部。pwsh 7 下同样适用。
function Invoke-Step {
    param([string]$Exe, [string[]]$Arguments)
    $outFile = Join-Path $env:TEMP "quality-gate-step.out.log"
    $errFile = Join-Path $env:TEMP "quality-gate-step.err.log"
    $proc = Start-Process -FilePath $Exe -ArgumentList $Arguments -Wait -NoNewWindow `
        -PassThru -RedirectStandardOutput $outFile -RedirectStandardError $errFile
    if ($proc.ExitCode -ne 0) {
        Get-Content $outFile, $errFile -ErrorAction SilentlyContinue | Select-Object -Last 20
        throw "quality gate step failed: $Exe $($Arguments -join ' ') (exit $($proc.ExitCode))"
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
# desktop/src-tauri 是独立 workspace，根 fmt/clippy 覆盖不到，需单独跑。
Invoke-Step cargo @("fmt", "--manifest-path", "desktop/src-tauri/Cargo.toml", "--all", "--check")
Invoke-Step cargo @("clippy", "--workspace", "--all-targets", "--all-features", "--", "-D", "warnings")
Invoke-Step cargo @("check", "--manifest-path", "desktop/src-tauri/Cargo.toml", "--all-targets")
Invoke-Step npm @("run", "lint")
Invoke-Step npm @("run", "typecheck", "--workspaces", "--if-present")
# 协议 schema 单一来源（ts-rs 生成物）与 Rust 源同步性检查（quick/full 共通）。
Invoke-Step node @("scripts/check-protocol-schema.mjs")

if ($Mode -eq "quick") {
    # bundle 预算必须进 quick：!90 起设置中心静态导入把 entry 拱破基线
    # 数周无人发现（quick 不含 check:bundle，PR 全走 quick）。构建产物
    # 已由 npm run build 生成时此步只做尺寸断言，秒级。
    Invoke-Step npm @("run", "build")
    Invoke-Step npm @("run", "check:bundle")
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
# desktop 锁文件含全部 tauri 插件依赖，advisories/licenses 需单独扫描；
# 配置用 desktop 专属 deny.toml（含 gtk-rs unmaintained 家族 ignore 与
# LLVM-exception 许可，与根配置的差异见该文件头注释）。
Invoke-Step cargo @("deny", "--manifest-path", "desktop/src-tauri/Cargo.toml", "--config", "desktop/src-tauri/deny.toml", "check", "advisories", "licenses", "bans", "sources")

if ($Mode -eq "release") {
    Require-Command cargo-machete "install it with 'cargo install cargo-machete'"
    Require-Command codespell "install it with 'pip install codespell'"
    Invoke-Step cargo @("machete")
    Invoke-Step codespell @("-S", "*.lock,coverage,dist,target,node_modules", "-L", "ratatui,serde")
}
