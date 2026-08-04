//! DTCloud Python 虚拟环境搭建与依赖安装。

use std::path::{Path, PathBuf};
use std::process::Command;

/// DTCloud 项目默认 Python 版本。
const PYTHON_MIN_VERSION: (u8, u8) = (3, 8);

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

/// 检测 DTCloud 项目的 Python 依赖文件（requirements.txt 或类似）。
fn find_requirements(dtcloud_path: &Path) -> Option<PathBuf> {
    let candidates = ["requirements.txt", "requirements", "doc/requirements.txt"];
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
                        .map_err(|_| {
                            format!(
                                "无法自动安装 pip。\n\
                             请手动安装 python3-venv 包：\n  {os_hint}\n\
                             然后重新运行。"
                            )
                        })?;
                    if get_pip.status.success() {
                        let pip_status = Command::new(venv_path.join("bin").join("python"))
                            .stdin(std::process::Stdio::piped())
                            .arg("-")
                            .spawn()
                            .and_then(|mut child| {
                                use std::io::Write;
                                let mut stdin = child.stdin.take().ok_or_else(|| {
                                    std::io::Error::new(
                                        std::io::ErrorKind::BrokenPipe,
                                        "无法打开子进程 stdin",
                                    )
                                })?;
                                stdin.write_all(&get_pip.stdout)?;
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
        let status = Command::new(venv_path.join("bin").join("python"))
            .args(["-m", "ensurepip", "--upgrade", "--default-pip"])
            .status()
            .map_err(|e| format!("pip 安装失败: {e}"))?;
        if !status.success() {
            eprintln!("   ⚠ pip 安装失败，跳过 Python 依赖安装步骤。");
            eprintln!(
                "   完成后可手动安装: {} -m ensurepip --upgrade --default-pip",
                venv_path.join("bin").join("python").display()
            );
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
            .args(["install", "-r", &req_file.to_string_lossy()])
            .status()
            .map_err(|e| format!("pip install 失败: {e}"))?;
        if !status.success() {
            eprintln!("   ⚠ 部分依赖安装未成功完成。");
            eprintln!(
                "   完成后可手动运行: {} install -r {}",
                pip.display(),
                req_file.display()
            );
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
        .args(["install"])
        .args(common_deps)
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
        "fedora" | "rhel" | "centos" => "sudo dnf install python3-venv python3-pip".to_string(),
        "arch" | "manjaro" => "sudo pacman -S python-virtualenv python-pip".to_string(),
        "opensuse" | "suse" => "sudo zypper install python3-venv python3-pip".to_string(),
        "alpine" => "sudo apk add py3-virtualenv py3-pip".to_string(),
        _ => "sudo apt install python3-venv python3-pip   # Debian/Ubuntu\n\
             sudo dnf install python3-venv python3-pip   # Fedora\n\
             sudo pacman -S python-virtualenv python-pip # Arch Linux"
            .to_string(),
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
        "ubuntu" | "debian" | "linuxmint" | "pop" | "kali" => (
            "apt",
            vec!["apt", "install", "-y"],
            vec!["python3-venv", "python3-pip"],
        ),
        "fedora" | "rhel" | "centos" | "rocky" | "almalinux" => (
            "dnf",
            vec!["dnf", "install", "-y"],
            vec!["python3-venv", "python3-pip"],
        ),
        "arch" | "manjaro" | "endeavouros" => (
            "pacman",
            vec!["pacman", "-S", "--noconfirm"],
            vec!["python-virtualenv", "python-pip"],
        ),
        "opensuse" | "suse" | "opensuse-tumbleweed" => (
            "zypper",
            vec!["zypper", "install", "-y"],
            vec!["python3-venv", "python3-pip"],
        ),
        "alpine" => ("apk", vec!["apk", "add"], vec!["py3-virtualenv", "py3-pip"]),
        _ => {
            // 未知发行版，尝试 apt（最通用）
            (
                "apt",
                vec!["apt", "install", "-y"],
                vec!["python3-venv", "python3-pip"],
            )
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
    cmd.args([pkg_mgr]).args(&install_cmd[1..]).args(&packages);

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

#[cfg(test)]
mod tests {
    use super::*;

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
