//! DTCloud 项目初始化与环境管理。
//!
//! 提供 DTCloud 企业级 ERP 项目的检测、克隆、依赖安装与 AI 规范加载功能。
//! 当用户需要创建项目时，默认假设为 DTCloud 项目；若本地未检测到 DTCloud 环境，
//! 则询问用户是否正在开发 DTCloud 项目（默认是），自动克隆仓库并安装依赖。

use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

/// DTCloud 仓库地址（Gitee 镜像）。
const DTCLOUD_REPO: &str = "https://gitee.com/dtcloud360/dtcloud.git";

/// 企业级 AI 规范仓库地址（Gitee）。
const COMPANY_AI_RULES_REPO: &str = "https://gitee.com/open_product/company-ai-rules.git";

/// DTCloud 默认安装目录名（位于 `~/.dtcloud-code/` 下）。
const DTCLOUD_DIR: &str = "dtcloud";

/// 企业级 AI 规范目录名（位于 `~/.dtcloud-code/` 下）。
const COMPANY_AI_RULES_DIR: &str = "company-ai-rules";

/// DTCloud 项目默认 Python 版本。
const PYTHON_MIN_VERSION: (u8, u8) = (3, 8);

// ---------------------------------------------------------------------------
// 路径工具
// ---------------------------------------------------------------------------

/// DTCloud 基础数据目录：`~/.dtcloud-code/`
pub fn dtcloud_code_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".dtcloud-code")
}

/// DTCloud 源码路径：`~/.dtcloud-code/dtcloud/`
pub fn dtcloud_base_path() -> PathBuf {
    dtcloud_code_dir().join(DTCLOUD_DIR)
}

/// 企业级 AI 规范路径：`~/.dtcloud-code/company-ai-rules/`
pub fn company_ai_rules_path() -> PathBuf {
    dtcloud_code_dir().join(COMPANY_AI_RULES_DIR)
}

// ---------------------------------------------------------------------------
// 检测
// ---------------------------------------------------------------------------

/// 检测本地是否已克隆 DTCloud 仓库。
pub fn detect_dtcloud() -> bool {
    let path = dtcloud_base_path();
    path.join(".git").exists() || path.join("__manifest__.py").exists()
}

/// 检测本地是否已克隆企业级 AI 规范。
pub fn detect_company_ai_rules() -> bool {
    company_ai_rules_path().join(".git").exists()
}

/// 检测当前目录是否已是 DTCloud 项目（有 manifest 或 odoo 特征文件）。
pub fn is_dtcloud_project(dir: &Path) -> bool {
    // 检查常见 DTCloud/Odoo 项目特征
    let markers = [
        "__manifest__.py",
        "__odoo__.py",
        "odoo-bin",
        "odoo",
        "odoo.py",
        "requirements.txt",
        "docker-compose.yml",
    ];
    for marker in &markers {
        if dir.join(marker).exists() {
            return true;
        }
    }
    // 检查是否有 Odoo 风格的 manifest 在子目录中
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() && path.join("__manifest__.py").exists() {
                return true;
            }
        }
    }
    false
}

/// 检测系统 Python 版本是否满足最低要求。
pub fn check_python_version() -> Result<(u8, u8), String> {
    let output = Command::new("python3")
        .arg("--version")
        .output()
        .map_err(|e| format!("无法运行 python3: {e}"))?;

    if !output.status.success() {
        // 尝试 python
        let output = Command::new("python")
            .arg("--version")
            .output()
            .map_err(|e| format!("无法运行 python: {e}"))?;
        if !output.status.success() {
            return Err("未找到 Python 3，请先安装 Python 3.8+".to_string());
        }
        parse_python_version(&String::from_utf8_lossy(&output.stdout))
    } else {
        parse_python_version(&String::from_utf8_lossy(&output.stdout))
    }
}

fn parse_python_version(output: &str) -> Result<(u8, u8), String> {
    // "Python 3.10.12" → (3, 10)
    let parts: Vec<&str> = output.split_whitespace().collect();
    if parts.len() < 2 {
        return Err(format!("无法解析 Python 版本输出: {output}"));
    }
    let ver_parts: Vec<&str> = parts[1].split('.').collect();
    if ver_parts.len() < 2 {
        return Err(format!("无法解析版本号: {}", parts[1]));
    }
    let major: u8 = ver_parts[0]
        .parse()
        .map_err(|_| format!("无效的主版本号: {}", ver_parts[0]))?;
    let minor: u8 = ver_parts[1]
        .parse()
        .map_err(|_| format!("无效的次版本号: {}", ver_parts[1]))?;
    Ok((major, minor))
}

/// 检测 PostgreSQL 是否可用。
pub fn check_postgresql() -> bool {
    Command::new("psql")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

// ---------------------------------------------------------------------------
// 克隆
// ---------------------------------------------------------------------------

/// 克隆 DTCloud 仓库到 `~/.dtcloud-code/dtcloud/`。
pub fn clone_dtcloud() -> Result<(), String> {
    let target = dtcloud_base_path();
    if target.exists() {
        // 已存在，尝试更新
        eprintln!("📦 DTCloud 已存在于 {}", target.display());
        eprintln!("   正在更新...");
        let status = Command::new("git")
            .args(["-C", &target.to_string_lossy(), "pull", "--ff-only"])
            .status()
            .map_err(|e| format!("git pull 失败: {e}"))?;
        if !status.success() {
            eprintln!("   ⚠ git pull 未成功完成，将继续使用现有代码。");
        }
        return Ok(());
    }

    eprintln!("📦 正在克隆 DTCloud 仓库...");
    eprintln!("   来源: {DTCLOUD_REPO}");
    eprintln!("   目标: {}", target.display());

    // 确保父目录存在
    std::fs::create_dir_all(dtcloud_code_dir())
        .map_err(|e| format!("创建 ~/.dtcloud-code/ 失败: {e}"))?;

    let status = Command::new("git")
        .args([
            "clone",
            "--depth",
            "1",
            DTCLOUD_REPO,
            &target.to_string_lossy(),
        ])
        .status()
        .map_err(|e| format!("git clone 失败: {e}"))?;

    if !status.success() {
        // 清理可能的部分克隆
        let _ = std::fs::remove_dir_all(&target);
        return Err(format!(
            "克隆 DTCloud 失败。请检查网络连接后重试。\n   git clone {DTCLOUD_REPO} {}",
            target.display()
        ));
    }

    eprintln!("✅ DTCloud 克隆完成");
    Ok(())
}

/// 克隆企业级 AI 规范仓库到 `~/.dtcloud-code/company-ai-rules/`。
pub fn clone_company_ai_rules() -> Result<(), String> {
    let target = company_ai_rules_path();
    if target.exists() {
        // 已存在，尝试更新
        eprintln!("📋 企业级 AI 规范已存在于 {}", target.display());
        eprintln!("   正在更新...");
        let status = Command::new("git")
            .args(["-C", &target.to_string_lossy(), "pull", "--ff-only"])
            .status()
            .map_err(|e| format!("git pull 失败: {e}"))?;
        if !status.success() {
            eprintln!("   ⚠ git pull 未成功完成，将继续使用现有规范。");
        }
        return Ok(());
    }

    eprintln!("📋 正在克隆企业级 AI 规范...");
    eprintln!("   来源: {COMPANY_AI_RULES_REPO}");
    eprintln!("   目标: {}", target.display());

    std::fs::create_dir_all(dtcloud_code_dir())
        .map_err(|e| format!("创建 ~/.dtcloud-code/ 失败: {e}"))?;

    let status = Command::new("git")
        .args([
            "clone",
            "--depth",
            "1",
            COMPANY_AI_RULES_REPO,
            &target.to_string_lossy(),
        ])
        .status()
        .map_err(|e| format!("git clone 失败: {e}"))?;

    if !status.success() {
        let _ = std::fs::remove_dir_all(&target);
        return Err(format!(
            "克隆企业级 AI 规范失败。请检查网络连接后重试。\n   git clone {COMPANY_AI_RULES_REPO} {}",
            target.display()
        ));
    }

    eprintln!("✅ 企业级 AI 规范克隆完成");
    Ok(())
}

// ---------------------------------------------------------------------------
// 环境搭建
// ---------------------------------------------------------------------------

/// 检测 DTCloud 项目的 Python 依赖文件（requirements.txt 或类似）。
fn find_requirements(dtcloud_path: &Path) -> Option<PathBuf> {
    let candidates = [
        "requirements.txt",
        "requirements",
        "doc/requirements.txt",
        "requirements.txt",
    ];
    for name in &candidates {
        let p = dtcloud_path.join(name);
        if p.exists() {
            return Some(p);
        }
    }
    None
}

/// 设置 DTCloud Python 虚拟环境并安装依赖。
pub fn setup_dtcloud_environment(dtcloud_path: &Path) -> Result<(), String> {
    let venv_path = dtcloud_path.join(".venv");
    let python = if cfg!(target_os = "windows") {
        "python"
    } else {
        "python3"
    };

    // 检查 Python 版本
    let (major, minor) = check_python_version()?;
    if (major, minor) < PYTHON_MIN_VERSION {
        return Err(format!(
            "Python 版本过低: {major}.{minor}，需要 {}.{} 或更高",
            PYTHON_MIN_VERSION.0, PYTHON_MIN_VERSION.1
        ));
    }

    // 检查 ensurepip 是否可用（Debian/Ubuntu 需要 python3-venv 包）
    let ensurepip_available = Command::new(python)
        .args(["-m", "ensurepip", "--version"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);

    // 创建虚拟环境
    if !venv_path.join("bin").join("python").exists() {
        eprintln!("🐍 正在创建 Python 虚拟环境...");

        if !ensurepip_available {
            eprintln!("   ⚠ 系统缺少 python3-venv 包（ensurepip 不可用）。");
            let os_hint = detect_os_install_hint();

            // 自动尝试安装
            eprintln!("   正在尝试自动安装 python3-venv...");
            let auto_installed = try_install_python3_venv();

            if auto_installed {
                eprintln!("✅ python3-venv 安装成功，继续创建虚拟环境...");
                // 重新检查 ensurepip
                let ensurepip_ok = Command::new(python)
                    .args(["-m", "ensurepip", "--version"])
                    .output()
                    .map(|o| o.status.success())
                    .unwrap_or(false);
                if !ensurepip_ok {
                    // 如果安装后仍然不可用，降级到 --without-pip
                    eprintln!("   ⚠ ensurepip 仍不可用，降级到无 pip 模式。");
                } else {
                    let status = Command::new(python)
                        .args(["-m", "venv", &venv_path.to_string_lossy()])
                        .status()
                        .map_err(|e| format!("创建虚拟环境失败: {e}"))?;
                    if !status.success() {
                        return Err(format!(
                            "创建 Python 虚拟环境失败。\n\
                             请手动安装 python3-venv 包：\n  {os_hint}\n\
                             然后重新运行。"
                        ));
                    }
                    eprintln!("✅ 虚拟环境已创建: {}", venv_path.display());
                    // 跳到 pip 安装阶段
                    eprintln!("   进入 pip 安装阶段...");
                }
            } else {
                eprintln!("   自动安装失败，尝试降级方案...");
                // 尝试不带 ensurepip 创建虚拟环境
                eprintln!("   尝试使用 --without-pip 创建虚拟环境...");
                let status = Command::new(python)
                    .args(["-m", "venv", "--without-pip", &venv_path.to_string_lossy()])
                    .status()
                    .map_err(|e| format!("创建虚拟环境失败: {e}"))?;
                if !status.success() {
                    return Err(format!(
                        "创建 Python 虚拟环境失败。\n\
                         请手动安装 python3-venv 包：\n  {os_hint}\n\
                         然后重新运行。"
                    ));
                }
                eprintln!("✅ 虚拟环境已创建（无 pip 模式）");

                // 手动安装 pip
                eprintln!("📦 正在手动安装 pip...");
                let status = Command::new(python)
                    .args(["-m", "ensurepip", "--upgrade", "--default-pip"])
                    .status()
                    .map_err(|e| format!("pip 安装失败: {e}"))?;
                if !status.success() {
                    // 从 get-pip.py 安装
                    eprintln!("   尝试从 get-pip.py 安装 pip...");
                    let get_pip = Command::new("curl")
                        .args(["-sSL", "https://bootstrap.pypa.io/get-pip.py"])
                        .output()
                        .map_err(|_| format!(
                            "无法自动安装 pip。\n\
                             请手动安装 python3-venv 包：\n  {os_hint}\n\
                             然后重新运行。"
                        ))?;
                    if get_pip.status.success() {
                        let pip_status = Command::new(&venv_path.join("bin").join("python"))
                            .stdin(std::process::Stdio::piped())
                            .arg("-")
                            .spawn()
                            .and_then(|mut child| {
                                use std::io::Write;
                                child.stdin.take().unwrap().write_all(&get_pip.stdout)?;
                                child.wait()
                            })
                            .map_err(|e| format!("pip 安装失败: {e}"))?;
                        if !pip_status.success() {
                            return Err(format!(
                                "无法自动安装 pip。\n\
                                 请手动安装 python3-venv 包：\n  {os_hint}\n\
                                 然后重新运行。"
                            ));
                        }
                    } else {
                        return Err(format!(
                            "无法自动安装 pip。\n\
                             请手动安装 python3-venv 包：\n  {os_hint}\n\
                             然后重新运行。"
                        ));
                    }
                }
                eprintln!("✅ pip 已安装");
            }
        } else {
            let status = Command::new(python)
                .args(["-m", "venv", &venv_path.to_string_lossy()])
                .status()
                .map_err(|e| format!("创建虚拟环境失败: {e}"))?;
            if !status.success() {
                return Err("创建 Python 虚拟环境失败".to_string());
            }
            eprintln!("✅ 虚拟环境已创建: {}", venv_path.display());
        }
    } else {
        eprintln!("🐍 虚拟环境已存在: {}", venv_path.display());
    }

    // 确定 pip 路径
    let pip = if cfg!(target_os = "windows") {
        venv_path.join("Scripts").join("pip")
    } else {
        venv_path.join("bin").join("pip")
    };

    // 检查 pip 是否存在
    if !pip.exists() {
        eprintln!("   ⚠ pip 未找到，尝试安装...");
        let status = Command::new(&venv_path.join("bin").join("python"))
            .args(["-m", "ensurepip", "--upgrade", "--default-pip"])
            .status()
            .map_err(|e| format!("pip 安装失败: {e}"))?;
        if !status.success() {
            eprintln!("   ⚠ pip 安装失败，跳过 Python 依赖安装步骤。");
            eprintln!("   完成后可手动安装: {} -m ensurepip --upgrade --default-pip",
                venv_path.join("bin").join("python").display());
            eprintln!();
            eprintln!("🔧 环境已就绪（无 pip）");
            eprintln!("   源码路径: {}", dtcloud_path.display());
            eprintln!("   虚拟环境: {}", venv_path.display());
            eprintln!("   激活: source {}/bin/activate", venv_path.display());
            return Ok(());
        }
    }

    // 升级 pip
    eprintln!("📦 正在升级 pip...");
    let status = Command::new(&pip)
        .args(["install", "--upgrade", "pip"])
        .status()
        .map_err(|e| format!("pip 升级失败: {e}"))?;
    if !status.success() {
        eprintln!("   ⚠ pip 升级未成功完成，将继续尝试安装依赖。");
    }

    // 安装依赖
    if let Some(req_file) = find_requirements(dtcloud_path) {
        eprintln!("📦 正在安装 Python 依赖（来自 {}）...", req_file.display());
        let status = Command::new(&pip)
            .args([
                "install",
                "-r",
                &req_file.to_string_lossy(),
            ])
            .status()
            .map_err(|e| format!("pip install 失败: {e}"))?;
        if !status.success() {
            eprintln!("   ⚠ 部分依赖安装未成功完成。");
            eprintln!("   完成后可手动运行: {} install -r {}", pip.display(), req_file.display());
        } else {
            eprintln!("✅ Python 依赖安装完成");
        }
    } else {
        eprintln!("📦 未找到 requirements.txt，跳过依赖安装。");
    }

    // 安装常见 DTCloud 依赖（如果不存在 requirements.txt）
    let common_deps = [
        "wheel",
        "setuptools",
        "psycopg2-binary",
        "babel",
        "pytz",
        "lxml",
        "pillow",
        "requests",
        "werkzeug",
        "jinja2",
        "markupsafe",
        "pyyaml",
        "psutil",
        "decorator",
        "python-dateutil",
        "polib",
    ];

    eprintln!("📦 正在安装基础 Python 依赖...");
    let status = Command::new(&pip)
        .args(["install"]).args(common_deps)
        .status()
        .map_err(|e| format!("pip install 基础依赖失败: {e}"))?;
    if status.success() {
        eprintln!("✅ 基础 Python 依赖安装完成");
    } else {
        eprintln!("   ⚠ 基础依赖安装可能有未完成项。");
    }

    eprintln!();
    eprintln!("🔧 DTCloud 环境就绪！");
    eprintln!("   源码路径: {}", dtcloud_path.display());
    eprintln!("   虚拟环境: {}", venv_path.display());
    eprintln!("   激活: source {}/bin/activate", venv_path.display());

    Ok(())
}

/// 检测操作系统并返回安装 python3-venv 的命令提示。
fn detect_os_install_hint() -> String {
    // 尝试检测发行版
    let os_release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let id = os_release
        .lines()
        .find_map(|l| l.strip_prefix("ID="))
        .map(|s| s.trim_matches('"'))
        .unwrap_or("");

    match id {
        "ubuntu" | "debian" | "linuxmint" | "pop" => {
            "sudo apt install python3-venv python3-pip".to_string()
        }
        "fedora" | "rhel" | "centos" => {
            "sudo dnf install python3-venv python3-pip".to_string()
        }
        "arch" | "manjaro" => {
            "sudo pacman -S python-virtualenv python-pip".to_string()
        }
        "opensuse" | "suse" => {
            "sudo zypper install python3-venv python3-pip".to_string()
        }
        "alpine" => {
            "sudo apk add py3-virtualenv py3-pip".to_string()
        }
        _ => {
            "sudo apt install python3-venv python3-pip   # Debian/Ubuntu\n\
             sudo dnf install python3-venv python3-pip   # Fedora\n\
             sudo pacman -S python-virtualenv python-pip # Arch Linux"
                .to_string()
        }
    }
}

/// 尝试自动安装 python3-venv 包。
///
/// 先尝试 `sudo -n`（非交互式，无需密码则直接成功），
/// 若失败则尝试 `sudo` + 超时 30 秒（可能弹出密码提示）。
/// 返回 `true` 表示安装成功，`false` 表示失败。
fn try_install_python3_venv() -> bool {
    let os_release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let id = os_release
        .lines()
        .find_map(|l| l.strip_prefix("ID="))
        .map(|s| s.trim_matches('"'))
        .unwrap_or("");

    let (pkg_mgr, install_cmd, packages) = match id {
        "ubuntu" | "debian" | "linuxmint" | "pop" | "kali" => {
            ("apt", vec!["apt", "install", "-y"], vec!["python3-venv", "python3-pip"])
        }
        "fedora" | "rhel" | "centos" | "rocky" | "almalinux" => {
            ("dnf", vec!["dnf", "install", "-y"], vec!["python3-venv", "python3-pip"])
        }
        "arch" | "manjaro" | "endeavouros" => {
            ("pacman", vec!["pacman", "-S", "--noconfirm"], vec!["python-virtualenv", "python-pip"])
        }
        "opensuse" | "suse" | "opensuse-tumbleweed" => {
            ("zypper", vec!["zypper", "install", "-y"], vec!["python3-venv", "python3-pip"])
        }
        "alpine" => {
            ("apk", vec!["apk", "add"], vec!["py3-virtualenv", "py3-pip"])
        }
        _ => {
            // 未知发行版，尝试 apt（最通用）
            ("apt", vec!["apt", "install", "-y"], vec!["python3-venv", "python3-pip"])
        }
    };

    // 先检查包管理器是否可用
    let pkg_mgr_available = Command::new("which")
        .arg(pkg_mgr)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !pkg_mgr_available {
        return false;
    }

    // 策略 1: sudo -n（非交互式，无需密码）
    eprintln!("   尝试 sudo -n {pkg_mgr} install -y python3-venv python3-pip");
    let mut cmd = Command::new("sudo");
    cmd.args(["-n", pkg_mgr])
        .args(&install_cmd[1..])
        .args(&packages);
    let status = cmd.status().ok();
    if let Some(s) = status {
        if s.success() {
            return true;
        }
    }

    // 策略 2: sudo（带 30 秒超时，可能弹密码提示）
    eprintln!("   sudo -n 失败，尝试 sudo（30 秒超时）...");
    eprintln!("   可能需输入 sudo 密码...");
    let mut cmd = Command::new("sudo");
    cmd.args([pkg_mgr])
        .args(&install_cmd[1..])
        .args(&packages);

    // 使用子进程 + 超时
    match cmd.spawn() {
        Ok(mut child) => {
            // 等待最多 30 秒
            for _ in 0..300 {
                std::thread::sleep(std::time::Duration::from_millis(100));
                match child.try_wait() {
                    Ok(Some(status)) => return status.success(),
                    Ok(None) => continue,
                    Err(_) => return false,
                }
            }
            // 超时了，杀掉进程
            let _ = child.kill();
            let _ = child.wait();
            eprintln!("   安装超时（30 秒），跳过自动安装。");
            false
        }
        Err(e) => {
            eprintln!("   无法执行 sudo: {e}");
            false
        }
    }
}

// ---------------------------------------------------------------------------
// 交互式询问
// ---------------------------------------------------------------------------

/// 询问用户是否正在开发 DTCloud 项目（默认是）。
pub fn ask_dtcloud_project() -> bool {
    eprint!("\n🔧 是否正在开发 DTCloud 项目？ [Y/n]: ");
    let _ = io::stderr().flush();

    let mut input = String::new();
    if io::stdin().lock().read_line(&mut input).is_err() {
        return true; // 默认是
    }

    let trimmed = input.trim().to_lowercase();
    trimmed.is_empty() || trimmed == "y" || trimmed == "yes"
}

// ---------------------------------------------------------------------------
// 高级编排
// ---------------------------------------------------------------------------

/// 确保 DTCloud 环境就绪。
///
/// 如果 DTCloud 尚未克隆，询问用户是否正在开发 DTCloud 项目（默认是），
/// 确认后自动克隆仓库、安装依赖，并拉取企业级 AI 规范。
///
/// 返回 `true` 表示环境已就绪（或用户选择跳过 DTCloud），
/// 返回 `false` 表示用户明确拒绝 DTCloud 项目。
pub fn ensure_dtcloud_environment() -> Result<bool, String> {
    // 如果 DTCloud 已经存在，直接返回就绪
    if detect_dtcloud() {
        // 确保 AI 规范也已就绪
        if !detect_company_ai_rules() {
            eprintln!("\n📋 检测到 DTCloud 环境，但未找到企业级 AI 规范。");
            if ask_confirm("是否拉取企业级 AI 规范？", true) {
                clone_company_ai_rules()?;
            }
        }
        // 确保 Python 虚拟环境就绪
        let dtcloud_path = dtcloud_base_path();
        let venv_path = dtcloud_path.join(".venv");
        if !venv_path.join("bin").join("python").exists() {
            if ask_confirm("是否设置 Python 虚拟环境并安装依赖？", true) {
                setup_dtcloud_environment(&dtcloud_path)?;
            }
        }
        return Ok(true);
    }

    // DTCloud 不存在，询问用户
    if !ask_dtcloud_project() {
        return Ok(false); // 用户明确拒绝
    }

    eprintln!("\n🚀 正在初始化 DTCloud 开发环境...");

    // 1. 克隆 DTCloud
    clone_dtcloud()?;

    // 2. 克隆企业级 AI 规范
    if ask_confirm("是否拉取企业级 AI 开发规范？", true) {
        clone_company_ai_rules()?;
    }

    // 3. 设置 Python 环境
    if ask_confirm("是否自动安装 Python 依赖？", true) {
        let dtcloud_path = dtcloud_base_path();
        setup_dtcloud_environment(&dtcloud_path)?;
    }

    eprintln!("\n✅ DTCloud 开发环境初始化完成！");
    Ok(true)
}

/// 简单的是/否确认提示。
fn ask_confirm(prompt: &str, default_yes: bool) -> bool {
    let prompt = if default_yes {
        format!("{} [Y/n]: ", prompt)
    } else {
        format!("{} [y/N]: ", prompt)
    };
    eprint!("{}", prompt);
    let _ = io::stderr().flush();

    let mut input = String::new();
    if io::stdin().lock().read_line(&mut input).is_err() {
        return default_yes;
    }

    let trimmed = input.trim().to_lowercase();
    if default_yes {
        !(trimmed == "n" || trimmed == "no")
    } else {
        trimmed == "y" || trimmed == "yes"
    }
}

// ---------------------------------------------------------------------------
// 项目指令生成
// ---------------------------------------------------------------------------

/// 生成 DTCloud 项目的 AGENTS.md 内容。
///
/// 结合企业级 AI 规范（如果存在）生成项目开发约定。
pub fn generate_dtcloud_agents_md() -> String {
    let ai_rules_path = company_ai_rules_path();
    let ai_rules_content = if ai_rules_path.join("AGENTS.md").exists() {
        std::fs::read_to_string(ai_rules_path.join("AGENTS.md")).unwrap_or_default()
    } else if ai_rules_path.join("CLAUDEMD.md").exists() {
        std::fs::read_to_string(ai_rules_path.join("CLAUDEMD.md")).unwrap_or_default()
    } else {
        String::new()
    };

    let ai_rules_section = if ai_rules_content.is_empty() {
        String::new()
    } else {
        format!(
            "\n\n---\n\n## 企业级 AI 开发规范\n\n以下规范来自企业级 AI 规范仓库，适用于所有 DTCloud 项目开发：\n\n{}",
            trim_to_first_section(&ai_rules_content)
        )
    };

    let dtcloud_path = dtcloud_base_path();
    let dtcloud_path_str = dtcloud_path.to_string_lossy();

    format!(
        r#"# DTCloud 项目约定

> 本文件由 `dtcode init dtcloud` 自动生成。
> 编辑它以匹配项目的具体约定。

## 技术栈

- **框架**: DTCloud (基于 Odoo)
- **语言**: Python 3
- **数据库**: PostgreSQL
- **前端**: JavaScript/XML (QWeb 模板)

## 项目结构

- `{dtcloud_path_str}` — DTCloud 框架源码
- `addons/` — 自定义模块
- `data/` — 演示/初始化数据
- `security/` — 权限/安全规则
- `views/` — 视图定义
- `models/` — 业务模型
- `wizards/` — 向导模型
- `report/` — 报表定义
- `static/` — 静态资源 (CSS/JS/图片)
- `tests/` — 单元测试

## 常用命令

```bash
## 启动 DTCloud 开发服务器
python3 odoo-bin --addons-path=addons -d dtcloud_dev --db_host=localhost --db_user=dtcloud --db_password=dtcloud

## 更新模块
python3 odoo-bin -d dtcloud_dev -u <module_name> --addons-path=addons --stop-after-init

## 安装模块
python3 odoo-bin -d dtcloud_dev -i <module_name> --addons-path=addons --stop-after-init

## 运行测试
python3 odoo-bin -d dtcloud_dev --test-enable --addons-path=addons --stop-after-init -u <module_name>

## 生成翻译文件
python3 odoo-bin -d dtcloud_dev --i18n-export=i18n/zh_CN.po --addons-path=addons --modules=<module_name>
```

## 代码风格

- 遵循 PEP 8 (Python)
- 模型命名: 单数形式, 如 `res.partner`, `sale.order`
- 字段命名: `snake_case`
- 方法命名: `snake_case`
- XML ID: `module.model_xxx` 或 `module.view_xxx`
- 视图继承: 使用 `inherit_id` 而非直接修改原视图
- 安全规则: 每个模块必须有 `ir.model.access.csv`

## 开发规范

### 模型定义
- 每个模型必须有 `_description`
- 使用 `_rec_name` 指定记录名称字段
- 使用 `_order` 指定默认排序
- 使用 `_inherit` 继承已有模型

### 视图
- 使用 `record` 标签定义视图
- 视图命名: `{{model_name}}.view.{{type}}` (form/tree/search/kanban)
- 动作命名: `{{model_name}}.action.{{action_name}}`

### 安全
- 每个模块创建 `security/` 目录
- 定义 `ir.model.access.csv`
- 记录规则使用 `ir.rule` 模型
- 权限分类: `access_{{model_name}}_{{group_name}}`

### 国际化
- 所有字符串使用 `_()` 或 `_t()` 包裹
- 翻译文件放在 `i18n/` 目录
- 默认语言: en_US, 中文翻译: zh_CN

## 受保护文件

- `__manifest__.py` — 模块清单
- `__init__.py` — 模块初始化
- `security/` — 权限配置
- `i18n/` — 翻译文件
- `Cargo.lock` — Rust 依赖锁 (如适用)
- `requirements.txt` — Python 依赖
{}
"#,
        ai_rules_section
    )
}

/// 截取内容到第一个二级标题之前（用于摘要）。
fn trim_to_first_section(content: &str) -> String {
    let mut lines = content.lines();
    let mut result = Vec::new();
    for line in &mut lines {
        if line.starts_with("## ") {
            break;
        }
        result.push(line);
    }
    result.join("\n")
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dtcloud_code_dir() {
        let dir = dtcloud_code_dir();
        assert!(dir.ends_with(".dtcloud-code"));
    }

    #[test]
    fn test_dtcloud_base_path() {
        let path = dtcloud_base_path();
        assert!(path.ends_with("dtcloud"));
    }

    #[test]
    fn test_company_ai_rules_path() {
        let path = company_ai_rules_path();
        assert!(path.ends_with("company-ai-rules"));
    }

    #[test]
    fn test_detect_dtcloud_no_dir() {
        // 如果 DTCloud 已经安装，这个测试跳过
        // （测试环境可能已有 DTCloud 仓库）
        if crate::dtcloud::dtcloud_base_path().join(".git").exists()
            || crate::dtcloud::dtcloud_base_path().join("__manifest__.py").exists()
        {
            // DTCloud 已安装，跳过此测试
            return;
        }
        assert!(!detect_dtcloud());
    }

    #[test]
    fn test_is_dtcloud_project_by_manifest() {
        let dir = std::env::temp_dir().join("__dtcloud_test_manifest");
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(dir.join("__manifest__.py"), "{}").ok();
        assert!(is_dtcloud_project(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_is_dtcloud_project_by_subdir_manifest() {
        let dir = std::env::temp_dir().join("__dtcloud_test_subdir");
        let addon = dir.join("my_addon");
        let _ = std::fs::create_dir_all(&addon);
        std::fs::write(addon.join("__manifest__.py"), "{}").ok();
        assert!(is_dtcloud_project(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_is_dtcloud_project_not() {
        let dir = std::env::temp_dir().join("__dtcloud_test_not");
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(dir.join("README.md"), "# Not a DTCloud project").ok();
        assert!(!is_dtcloud_project(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_parse_python_version_ok() {
        let result = parse_python_version("Python 3.10.12");
        assert_eq!(result, Ok((3, 10)));
    }

    #[test]
    fn test_parse_python_version_major_minor() {
        let result = parse_python_version("Python 3.8");
        assert_eq!(result, Ok((3, 8)));
    }

    #[test]
    fn test_parse_python_version_invalid() {
        assert!(parse_python_version("Python").is_err());
        assert!(parse_python_version("").is_err());
    }

    #[test]
    fn test_generate_dtcloud_agents_md_contains_key_sections() {
        let content = generate_dtcloud_agents_md();
        assert!(content.contains("DTCloud 项目约定"));
        assert!(content.contains("技术栈"));
        assert!(content.contains("Python 3"));
        assert!(content.contains("PostgreSQL"));
        assert!(content.contains("常用命令"));
        assert!(content.contains("代码风格"));
        assert!(content.contains("受保护文件"));
        assert!(content.contains("__manifest__.py"));
    }

    #[test]
    fn test_find_requirements_none() {
        let dir = std::env::temp_dir().join("__dtcloud_test_no_req");
        let _ = std::fs::create_dir_all(&dir);
        assert!(find_requirements(&dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_find_requirements_exists() {
        let dir = std::env::temp_dir().join("__dtcloud_test_with_req");
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(dir.join("requirements.txt"), "psycopg2").ok();
        assert!(find_requirements(&dir).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_trim_to_first_section() {
        let content = "header line\nmore header\n## Section 2\ncontent";
        let result = trim_to_first_section(content);
        assert_eq!(result, "header line\nmore header");
    }

    #[test]
    fn test_trim_to_first_section_no_section() {
        let content = "just some text\nwith multiple lines";
        let result = trim_to_first_section(content);
        assert_eq!(result, content);
    }

    #[test]
    fn test_check_python_version_does_not_crash() {
        // 这个测试只是确认函数不会崩溃（可能找不到 python3，但不应 panic）
        let result = check_python_version();
        // 如果系统有 python3，结果应为 Ok
        if let Ok((major, _minor)) = result {
            assert!(major >= 3);
        }
        // 如果系统没有 python3，结果应为 Err，但不应 panic
    }
}