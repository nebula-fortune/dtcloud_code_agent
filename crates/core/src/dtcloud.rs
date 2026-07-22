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

/// 检测 PostgreSQL 是否可用（psql 命令存在）。
pub fn check_postgresql() -> bool {
    Command::new("psql")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// 数据库检测结果。
#[derive(Debug)]
pub struct DatabaseStatus {
    /// psql 命令是否存在。
    pub psql_available: bool,
    /// PostgreSQL 服务是否在运行（能连上）。
    pub service_running: bool,
    /// dtcloud 用户是否存在。
    pub user_exists: bool,
    /// dtcloud_dev 数据库是否存在。
    pub database_exists: bool,
}

impl DatabaseStatus {
    /// 所有条件是否满足（可以直接启动 DTCloud）。
    pub fn is_ready(&self) -> bool {
        self.psql_available && self.service_running && self.user_exists && self.database_exists
    }
}

/// 从 dtcloud.conf 读取数据库配置（host/port/user/password/db_name）。
fn read_db_config() -> Option<(String, String, String, String, String)> {
    let conf = std::fs::read_to_string(dtcloud_base_path().join("dtcloud.conf")).ok()?;
    let mut host = String::from("127.0.0.1");
    let mut port = String::from("5432");
    let mut user = String::from("dtcloud");
    let mut password = String::from("dtcloud");
    let mut db_name = String::from("dtcloud_dev");
    for line in conf.lines() {
        let line = line.trim();
        // 解析 key = value 格式
        if let Some((key, val)) = line.split_once('=') {
            let key = key.trim();
            let val = val.trim();
            if val.is_empty() {
                continue;
            }
            match key {
                "db_host" => host = val.to_string(),
                "db_port" => port = val.to_string(),
                "db_user" => user = val.to_string(),
                "db_password" => password = val.to_string(),
                "db_name" => db_name = val.to_string(),
                _ => {}
            }
        }
    }
    Some((host, port, user, password, db_name))
}

/// 全面检测 PostgreSQL 状态（命令、服务、用户、数据库）。
pub fn detect_database() -> DatabaseStatus {
    let psql_available = check_postgresql();
    if !psql_available {
        return DatabaseStatus {
            psql_available: false,
            service_running: false,
            user_exists: false,
            database_exists: false,
        };
    }

    // 尝试连接服务（用 postgres 超级用户或配置的用户）
    let (host, port, user, password, db_name) = read_db_config().unwrap_or((
        "127.0.0.1".into(),
        "5432".into(),
        "dtcloud".into(),
        "dtcloud".into(),
        "dtcloud_dev".into(),
    ));

    // 检测服务是否运行：尝试 list databases
    let service_running = Command::new("psql")
        .args([
            "-h", &host, "-p", &port, "-U", "postgres", // 先用 postgres 超级用户探测
            "-lqt",     // list databases, 仅表名, tab 分隔
        ])
        .env("PGPASSWORD", &password)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);

    if !service_running {
        // 可能 postgres 用户无密码，尝试配置的用户
        let service_running_2 = Command::new("psql")
            .args(["-h", &host, "-p", &port, "-U", &user, "-lqt"])
            .env("PGPASSWORD", &password)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !service_running_2 {
            return DatabaseStatus {
                psql_available: true,
                service_running: false,
                user_exists: false,
                database_exists: false,
            };
        }
    }

    // 检测用户和数据库是否存在
    let list_output = Command::new("psql")
        .args(["-h", &host, "-p", &port, "-U", "postgres", "-lqt"])
        .env("PGPASSWORD", &password)
        .output()
        .ok();
    let db_list = list_output
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .unwrap_or_default();

    let user_exists = db_list.lines().any(|line| {
        line.split('|')
            .next()
            .map(|n| n.trim() == user)
            .unwrap_or(false)
    }) || db_list.lines().any(|line| {
        line.split('|')
            .next()
            .map(|n| n.trim() == user)
            .unwrap_or(false)
    });
    let database_exists = db_list.lines().any(|line| {
        line.split('|')
            .next()
            .map(|n| n.trim() == db_name || n.trim() == "postgres")
            .unwrap_or(false)
    }) && Command::new("psql")
        .args([
            "-h", &host, "-p", &port, "-U", &user, "-d", &db_name, "-c", "SELECT 1",
        ])
        .env("PGPASSWORD", &password)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);

    DatabaseStatus {
        psql_available: true,
        service_running: true,
        user_exists,
        database_exists,
    }
}

/// 尝试安装 PostgreSQL（自动检测包管理器）。
pub fn try_install_postgresql() -> bool {
    eprintln!("   尝试安装 PostgreSQL...");

    // 检测包管理器
    if Command::new("apt-get")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
    {
        eprintln!("   使用 apt-get 安装...");
        let status = Command::new("sudo")
            .args([
                "apt-get",
                "install",
                "-y",
                "postgresql",
                "postgresql-contrib",
            ])
            .status();
        if status.map(|s| s.success()).unwrap_or(false) {
            // 启动服务
            let _ = Command::new("sudo")
                .args(["systemctl", "start", "postgresql"])
                .status();
            let _ = Command::new("sudo")
                .args(["systemctl", "enable", "postgresql"])
                .status();
            return check_postgresql();
        }
    }

    if Command::new("yum")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
    {
        eprintln!("   使用 yum 安装...");
        let status = Command::new("sudo")
            .args(["yum", "install", "-y", "postgresql-server", "postgresql"])
            .status();
        if status.map(|s| s.success()).unwrap_or(false) {
            let _ = Command::new("sudo")
                .args(["postgresql-setup", "--initdb"])
                .status();
            let _ = Command::new("sudo")
                .args(["systemctl", "start", "postgresql"])
                .status();
            let _ = Command::new("sudo")
                .args(["systemctl", "enable", "postgresql"])
                .status();
            return check_postgresql();
        }
    }

    if Command::new("brew")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
    {
        eprintln!("   使用 brew 安装...");
        let status = Command::new("brew")
            .args(["install", "postgresql"])
            .status();
        if status.map(|s| s.success()).unwrap_or(false) {
            let _ = Command::new("brew")
                .args(["services", "start", "postgresql"])
                .status();
            return check_postgresql();
        }
    }

    eprintln!("   ⚠ 无法自动安装 PostgreSQL，请手动安装。");
    false
}

/// 创建 DTCloud 专用的数据库用户和数据库。
pub fn create_database_user() -> Result<(), String> {
    let (_host, _port, user, password, db_name) = read_db_config().unwrap_or((
        "127.0.0.1".into(),
        "5432".into(),
        "dtcloud".into(),
        "dtcloud".into(),
        "dtcloud_dev".into(),
    ));

    eprintln!("🐘 正在创建数据库用户 '{user}' 和数据库 '{db_name}'...");

    // 用 postgres 超级用户执行（sudo -u postgres psql）
    let psql_via_sudo = |sql: &str| -> bool {
        Command::new("sudo")
            .args(["-u", "postgres", "psql", "-c", sql])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    };

    // 创建用户（幂等：IF NOT EXISTS 需要 DO 块）
    let create_user_sql = format!(
        "DO $$ BEGIN CREATE USER \"{user}\" WITH PASSWORD '{password}' CREATEDB; EXCEPTION WHEN duplicate_object THEN END $$;"
    );
    if !psql_via_sudo(&create_user_sql) {
        // 可能 sudo 不可用，尝试直连 postgres
        let alt = Command::new("psql")
            .args(["-U", "postgres", "-c", &create_user_sql])
            .env("PGPASSWORD", "postgres")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !alt {
            eprintln!("   ⚠ 无法创建数据库用户（需要 postgres 超级用户权限）。");
            eprintln!("   请手动执行:");
            eprintln!("     sudo -u postgres createuser --createdb {user}");
            eprintln!(
                "     sudo -u postgres psql -c \"ALTER USER {user} WITH PASSWORD '{password}';\""
            );
            return Err("数据库用户创建失败".into());
        }
    }

    // 创建数据库
    let create_db_sql = format!("CREATE DATABASE \"{db_name}\" OWNER \"{user}\";");
    let _ = psql_via_sudo(&create_db_sql); // 幂等：已存在则忽略

    eprintln!("✅ 数据库用户和数据库创建完成");
    Ok(())
}

/// 检测并引导安装 PostgreSQL，创建 DTCloud 所需的用户和数据库。
/// 在 `ensure_dtcloud_environment` 中调用。
pub fn ensure_database() -> Result<bool, String> {
    let status = detect_database();

    if status.is_ready() {
        return Ok(true);
    }

    // psql 命令不存在 → 引导安装
    if !status.psql_available {
        eprintln!("\n🐘 未检测到 PostgreSQL。");
        eprintln!("   DTCloud 需要 PostgreSQL 数据库才能运行。");
        if !ask_confirm("是否自动安装 PostgreSQL？", true) {
            eprintln!("   ⚠ 跳过数据库安装。DTCloud 将无法启动。");
            eprintln!("   请手动安装 PostgreSQL 后重新运行。");
            eprintln!("   Ubuntu/Debian: sudo apt install postgresql");
            eprintln!("   CentOS/RHEL:   sudo yum install postgresql-server");
            eprintln!("   macOS:         brew install postgresql");
            return Ok(false);
        }
        if !try_install_postgresql() {
            eprintln!("   ⚠ 自动安装失败。请手动安装 PostgreSQL。");
            return Ok(false);
        }
    }

    // 服务未运行 → 尝试启动
    let status = detect_database();
    if status.psql_available && !status.service_running {
        eprintln!("\n🐘 PostgreSQL 已安装但服务未运行，尝试启动...");
        let _ = Command::new("sudo")
            .args(["systemctl", "start", "postgresql"])
            .status();
        let _ = Command::new("brew")
            .args(["services", "start", "postgresql"])
            .status();
    }

    // 用户/数据库不存在 → 创建
    let status = detect_database();
    if status.psql_available
        && status.service_running
        && (!status.user_exists || !status.database_exists)
        && ask_confirm("是否自动创建 DTCloud 数据库用户和数据库？", true)
    {
        create_database_user()?;
    }

    let final_status = detect_database();
    if final_status.is_ready() {
        eprintln!("✅ PostgreSQL 数据库就绪");
        Ok(true)
    } else {
        eprintln!("⚠ 数据库未完全就绪，DTCloud 可能无法正常启动。");
        Ok(false)
    }
}

/// 生成数据库连接信息文本（注入 system prompt）。
pub fn database_info() -> Option<String> {
    let status = detect_database();
    let (_host, _port, user, password, db_name) = read_db_config().unwrap_or((
        "127.0.0.1".into(),
        "5432".into(),
        "dtcloud".into(),
        "dtcloud".into(),
        "dtcloud_dev".into(),
    ));

    if !status.psql_available {
        return Some(
            "\n## ⚠ 数据库未安装\n\
             DTCloud 需要 PostgreSQL。请先安装:\n\
             - Ubuntu/Debian: `sudo apt install postgresql`\n\
             - CentOS/RHEL: `sudo yum install postgresql-server`\n\
             - macOS: `brew install postgresql`\n\
             或运行 `dtcode init dtcloud` 自动安装。"
                .to_string(),
        );
    }

    if !status.is_ready() {
        let mut issues: Vec<String> = Vec::new();
        if !status.service_running {
            issues.push("服务未运行".into());
        }
        if !status.user_exists {
            issues.push(format!("用户 '{user}' 不存在"));
        }
        if !status.database_exists {
            issues.push(format!("数据库 '{db_name}' 不存在"));
        }
        return Some(format!(
            "\n## ⚠ 数据库未就绪\n\
             PostgreSQL 已安装但存在以下问题:\n{}\n\
             运行 `dtcode init dtcloud` 自动修复，或手动:\n\
             ```bash\n\
             sudo -u postgres createuser --createdb {user}\n\
             sudo -u postgres psql -c \"ALTER USER {user} WITH PASSWORD '{password}';\"\n\
             sudo -u postgres createdb -O {user} {db_name}\n\
             ```",
            issues
                .iter()
                .map(|i| format!("  - {i}\n"))
                .collect::<String>()
        ));
    }

    None // 数据库就绪，不需要额外信息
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
        if !venv_path.join("bin").join("python").exists()
            && ask_confirm("是否设置 Python 虚拟环境并安装依赖？", true)
        {
            setup_dtcloud_environment(&dtcloud_path)?;
        }
        // 确保 PostgreSQL 数据库就绪
        ensure_database()?;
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

    // 4. 设置 PostgreSQL 数据库
    ensure_database()?;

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

- **框架**: DTCloud
- **语言**: Python 3.8+
- **数据库**: PostgreSQL
- **前端**: JavaScript/XML (QWeb 模板, OWL 组件)
- **ORM**: DTCloud ORM（禁止直接编写 SQL）

## 项目结构

- `{dtcloud_path_str}` — DTCloud 框架源码
- `addons/` — 官方/第三方模块
- `addons_ai/` — AI 生成的模块（与 addons/ 区分）
- `data/` — 演示/初始化数据
- `security/` — 权限/安全规则
- `views/` — 视图定义
- `models/` — 业务模型
- `wizards/` — 向导模型（TransientModel）
- `report/` — 报表定义
- `controllers/` — HTTP 控制器
- `static/` — 静态资源 (CSS/JS/图片)
- `tests/` — 单元测试
- `i18n/` — 翻译文件
- `upgrade/` — 数据库迁移脚本

## Python 虚拟环境管理（venv）

DTCloud 使用 **venv 虚拟环境**隔离 Python 依赖，所有开发和运行都必须在 venv 中进行。

- **虚拟环境位置**: `{dtcloud_path_str}/.venv/`
- **激活**: `source {dtcloud_path_str}/.venv/bin/activate`
- **直接使用（不激活）**: `{dtcloud_path_str}/.venv/bin/python odoo-bin ...`
- **安装依赖**: `pip install -r requirements.txt`
- **禁止**用系统 Python 运行 DTCloud（依赖冲突会崩溃）
- `.venv/` 目录不要提交到 git

## 常用命令

```bash
## 启动 DTCloud 开发服务器
python3 odoo-bin --addons-path=addons,addons_ai -d dtcloud_dev --db_host=localhost --db_user=dtcloud --db_password=dtcloud

## 更新模块（开发时最常用）
python3 odoo-bin -d dtcloud_dev -u <module_name> --addons-path=addons,addons_ai --stop-after-init

## 安装模块
python3 odoo-bin -d dtcloud_dev -i <module_name> --addons-path=addons,addons_ai --stop-after-init

## 运行测试
python3 odoo-bin -d dtcloud_dev --test-enable --addons-path=addons,addons_ai --stop-after-init -u <module_name>

## 生成翻译文件
python3 odoo-bin -d dtcloud_dev --i18n-export=i18n/zh_CN.po --addons-path=addons,addons_ai --modules=<module_name>
```

## 🔥 关键合规要点 — DTCloud 与 Odoo 的区别

### 1. 模型导入路径（必须用 dtcloud，不能用 odoo）

```python
# ✅ 正确（DTCloud）
from dtcloud import models, fields, api, _

# ❌ 错误（Odoo 写法，会报错）
from odoo import models, fields, api, _
```

### 2. XML 根标签（必须用 `<odoo>`，不能用 `<openerp>`）

```xml
<!-- ✅ 正确（DTCloud） -->
<odoo>
    <record id="view_model_form" model="ir.ui.view">...</record>
</odoo>

<!-- ❌ 错误（旧版 Odoo 写法） -->
<openerp><data>...</data></openerp>
```

### 3. 文件头约定

```python
# -*- coding: utf-8 -*-
# Part of DTCloud. See LICENSE file for full copyright and licensing details.
```

## 代码风格

- 遵循 PEP 8 (Python)
- **Docstring 和注释使用中文**（公司规范）
- 模型命名: 单数形式, 如 `res.partner`, `sale.order`, `library.book`
- 字段命名: `snake_case`
- 方法命名: `snake_case`，私有方法前缀 `_`
- XML ID: `module.model_xxx` 或 `module.view_xxx`
- 视图继承: 使用 `inherit_id` 而非直接修改原视图
- 安全规则: 每个模块必须有 `ir.model.access.csv`

## 模块开发规范

### 模块命名

- 技术名: 全小写 + 下划线, 如 `library_book`, `sale_management`
- 显示名: 人类可读, 如 `Library Book Management`

### `__manifest__.py` 规范

```python
# -*- coding: utf-8 -*-
{{
    'name': '模块显示名',
    'version': '1.0.0',
    'category': 'Uncategorized',
    'summary': '一句话描述',
    'description': """详细描述""",
    'author': 'DTCloud',
    'website': 'https://www.dtcloud360.com',
    'license': 'LGPL-3',
    'depends': ['base', 'mail'],
    'data': [
        'security/ir.model.access.csv',
        'views/model_views.xml',
        'views/model_menus.xml',
    ],
    'demo': ['data/demo_data.xml'],
    'installable': True,
    'application': False,
    'auto_install': False,
}}
```

### 目录结构（完整模块骨架）

```
module_name/
├── __init__.py
├── __manifest__.py
├── controllers/              # HTTP 控制器
├── data/                     # 初始化数据
├── i18n/                     # 翻译文件 (module.pot, zh_CN.po)
├── models/                   # 业务模型
├── report/                   # 报表
├── security/                 # ir.model.access.csv + security.xml
├── static/description/       # 模块图标 icon.png (512x512)
├── tests/                    # 单元测试 (TransactionCase)
├── upgrade/                  # 数据库迁移脚本
├── views/                    # 视图 (form/tree/search/menus)
└── wizard/                   # 向导 (TransientModel)
```

## 模型 (Model) 规范

### 三种模型基类

| 基类 | 用途 |
|------|------|
| `models.Model` | 持久化业务模型（有数据库表） |
| `models.TransientModel` | 临时模型（向导，定期清理） |
| `models.AbstractModel` | 抽象模型（无表，供继承用，如 mail.thread） |

### 字段类型速查

| 字段类型 | 用途 |
|----------|------|
| `fields.Char` | 短文本 |
| `fields.Text` / `fields.Html` | 长文本 / 富文本 |
| `fields.Integer` / `fields.Float` / `fields.Monetary` | 数值 |
| `fields.Boolean` | 布尔 |
| `fields.Date` / `fields.Datetime` | 日期 / 日期时间 |
| `fields.Selection` | 选择项 |
| `fields.Binary` | 二进制（附件、图片） |
| `fields.Many2one` / `fields.One2many` / `fields.Many2many` | 关联字段 |
| `fields.Json` / `fields.Properties` | JSON / 动态属性 |

### 模型继承方式

```python
# 方式1: 扩展已有模型（_inherit，不加 _name）
class ResPartner(models.Model):
    _inherit = 'res.partner'
    custom_field = fields.Char(string='自定义字段')

# 方式2: Mixin（抽象模型多重继承）
class MyModel(models.Model):
    _name = 'my.model'
    _inherit = ['mail.thread', 'mail.activity.mixin']
```

### One2many/Many2many 的 Command 操作

```python
from dtcloud import Command

record.write({{
    'line_ids': [
        Command.create({{'name': '新建'}}),
        Command.update(line_id, {{'name': '改名'}}),
        Command.delete(line_id),
        Command.clear(),
    ],
}})
```

### api 装饰器速查

| 装饰器 | 用途 |
|--------|------|
| `@api.depends('field')` | 计算字段依赖声明 |
| `@api.constrains('field')` | 字段约束（保存时校验） |
| `@api.onchange('field')` | 前端 onchange 事件 |
| `@api.model` | 模型级方法（不依赖具体记录） |
| `@api.model_create_multi` | 批量创建优化 |
| `@api.readonly` | 只读方法（不可写数据库，v18+） |
| `@api.ondelete(at_uninstall=False)` | 删除记录时回调（v18+） |
| `@api.autovacuum` | 自动清理任务（定期执行） |
| `@api.model_create_single` | 单条创建优化（DTCloud 18 独有，Odoo 19 已移除） |

> **注意**：`@api.private` 和后端 `Domain` 对象（`&`/`|`/`~` 运算符）是 Odoo 19 新特性，
> DTCloud 18 **尚不支持**。Domain 仍使用列表式 `[('field', '=', value)]`。

### search_fetch 方法（v18+）

```python
# search_fetch 合并 search+read（v18+，减少 SQL 查询）
records = self.search_fetch(domain, ['name', 'state'])
```

## 视图 (View) 规范

### 视图类型

form / tree(列表) / kanban / calendar / pivot / graph / search / qweb

### 视图定义

```xml
<odoo>
    <record id="view_library_book_form" model="ir.ui.view">
        <field name="name">library.book.form</field>
        <field name="model">library.book</field>
        <field name="arch" type="xml">
            <form>
                <header>
                    <button name="action_publish" type="object" string="发布" class="oe_highlight"/>
                </header>
                <sheet>
                    <group>
                        <field name="name"/>
                        <field name="author_id"/>
                    </group>
                </sheet>
            </form>
        </field>
    </record>

    <record id="action_library_book" model="ir.actions.act_window">
        <field name="name">图书</field>
        <field name="res_model">library.book</field>
        <field name="view_mode">tree,form</field>
    </record>

    <menuitem id="menu_library_root" name="图书管理" sequence="10"/>
    <menuitem id="menu_library_book" name="图书" parent="menu_library_root" action="action_library_book" sequence="10"/>
</odoo>
```

### xpath position 取值

| position | 说明 |
|----------|------|
| `inside` | 插入到目标元素内部（默认） |
| `after` | 插入到目标元素之后 |
| `before` | 插入到目标元素之前 |
| `replace` | 替换目标元素 |

## 字段 Widget 速查

在视图的 `<field>` 标签上通过 `widget="xxx"` 指定渲染组件：

| Widget | 适用字段 | 用途 |
|--------|---------|------|
| `badge` | Selection | 徽章样式（状态） |
| `image` | Binary | 图片预览 |
| `url` / `email` / `phone` | Char | 超链接/邮件/电话 |
| `monetary` | Monetary | 金额（带币种） |
| `priority` | Selection | 星级优先级 |
| `many2many_tags` | Many2many | 标签云 |
| `statusbar` | Selection | 顶部状态栏 |
| `html` | Html | 富文本编辑器 |
| `boolean_toggle` | Boolean | 开关切换 |

## onchange 返回值约定

```python
@api.onchange('author_id')
def _onchange_author_id(self):
    if self.author_id:
        return {{
            'warning': {{'title': _('提示'), 'message': _('已选择作者')}},
            'domain': {{'tag_ids': [('category_id', '=', self.author_id.category_id.id)]}},
        }}
```

## Action（动作）类型

| 类型 | model | 用途 |
|------|-------|------|
| 窗口动作 | `ir.actions.act_window` | 打开模型列表/表单 |
| URL 动作 | `ir.actions.act_url` | 打开外部链接 |
| 服务器动作 | `ir.actions.server` | 执行 Python 代码 |
| 报表动作 | `ir.actions.report` | 生成 PDF/Excel |

## 字段完整属性速查

| 属性 | 默认 | 说明 |
|------|------|------|
| `string` | 字段名 | 显示标签 |
| `required` / `readonly` | False | 必填 / 只读 |
| `index` | None | 索引（True / 'btree' / 'trigram'） |
| `default` | None | 默认值 |
| `translate` | False | 可翻译 |
| `tracking` | False | 变更追踪 |
| `copy` | True | 复制时是否复制 |
| `groups` | None | 可见组 |
| `domain` | | 关联过滤域 |
| `compute` / `store` | None / True | 计算字段 |
| `inverse` | None | 可写计算字段 |
| `related` | None | 关联字段（'parent_id.name'） |
| `compute_sudo` | False | 以超级用户计算 |
| `ondelete` | 'set null' | 级联删除 |

## read_group 聚合查询

```python
groups = self.env['library.book'].read_group(
    domain=[('state', '=', 'published')],
    fields=['author_id', 'price:sum', 'id:count'],
    groupby=['author_id'],
)
```

## 安全 (Security) 规范

### 权限矩阵 `ir.model.access.csv`

```csv
id,name,model_id:id,group_id:id,perm_read,perm_write,perm_create,perm_unlink
access_library_book_user,library.book user,model_library_book,base.group_user,1,0,0,0
access_library_book_manager,library.book manager,model_library_book,base.group_system,1,1,1,1
```

### 记录规则（行级权限）

```xml
<record id="rule_library_book_company" model="ir.rule">
    <field name="name">Library Book: 多公司隔离</field>
    <field name="model_id" ref="model_library_book"/>
    <field name="domain_force">['|', ('company_id', '=', False), ('company_id', 'in', company_ids)]</field>
</record>
```

## 测试 (Test) 规范

```python
from dtcloud.tests.common import TransactionCase

class TestLibraryBook(TransactionCase):
    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls.book = cls.env['library.book'].create({{'name': '测试图书'}})

    def test_publish(self):
        self.book.action_publish()
        self.assertEqual(self.book.state, 'published')
```

## HTTP 控制器 (Controller) 与对外 API 规范

### 路由类型与认证

| type | 说明 | auth | 适用场景 |
|------|------|------|---------|
| `json` | JSON-RPC（Vue 前端推荐） | `user` | 管理后台所有接口 |
| `http` | 普通 HTTP | `user`/`public` | 文件下载、图片、回调 |

### JSON-RPC Controller 模板（Vue 前端对接）

```python
from dtcloud import http
from dtcloud.http import request


class LibraryBookController(http.Controller):

    @http.route('/api/library/book/list', type='json', auth='user')
    def list_books(self, **kw):
        """获取图书列表（分页）"""
        page = kw.get('page', 1)
        limit = kw.get('limit', 20)
        Book = request.env['library.book']
        total = Book.search_count([])
        records = Book.search([], offset=(page-1)*limit, limit=limit, order='id desc')
        return {{"list": records.read(['id','name','author']), "total": total}}

    @http.route('/api/library/book/create', type='json', auth='user')
    def create_book(self, **kw):
        """创建图书"""
        record = request.env['library.book'].create(kw)
        return {{"id": record.id}}

    @http.route('/api/library/book/write', type='json', auth='user')
    def write_book(self, **kw):
        """更新图书"""
        book_id = kw.pop('id')
        request.env['library.book'].browse(book_id).write(kw)
        return {{"success": True}}

    @http.route('/api/library/book/unlink', type='json', auth='user')
    def unlink_book(self, **kw):
        """删除图书"""
        request.env['library.book'].browse(kw.get('id')).unlink()
        return {{"success": True}}
```

### Controller 注册

```python
# controllers/__init__.py
from . import library_book
# __init__.py（模块根）
from . import controllers
```

### URL 命名规范

```
/api/<模块名>/<模型名>/<操作>
```

| 操作 | URL |
|------|-----|
| 列表/分页 | `/api/library/book/list` |
| 创建 | `/api/library/book/create` |
| 更新 | `/api/library/book/write` |
| 删除 | `/api/library/book/unlink` |
| 业务方法 | `/api/library/book/action_publish` |

### 返回格式（JSON-RPC 自动包装）

成功: `{{"result": {{"list": [...], "total": N}}}}`
失败: `{{"error": {{"message": "错误信息"}}}}`

## 常用模型速查（DTCloud 内置）

| 模型 | 说明 |
|------|------|
| `res.partner` | 联系人/客户/供应商 |
| `res.users` / `res.groups` | 系统用户 / 用户组 |
| `res.company` / `res.currency` | 公司 / 币种 |
| `product.template` / `product.product` | 产品模板 / 产品变体 |
| `ir.sequence` / `ir.attachment` | 序列编号 / 附件 |
| `ir.model` / `ir.rule` | 模型元数据 / 记录级权限 |
| `mail.thread` / `mail.activity.mixin` | 消息追踪 / 活动 Mixin |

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
// 聊天流程集成：环境上下文 + 模块发现
// ---------------------------------------------------------------------------

/// AI 生成的模块目录：`~/.dtcloud-code/dtcloud/addons_ai/`
///
/// 与官方 `addons/` 目录区分：AI 创建的模块统一放到 `addons_ai/`，
/// 启动时通过 `--addons-path=addons,addons_ai` 同时加载两者。
/// 目录不存在时自动创建（首次访问时），避免 agent ls 报错。
pub fn dtcloud_addons_ai_dir() -> PathBuf {
    let dir = dtcloud_base_path().join("addons_ai");
    if !dir.exists() {
        std::fs::create_dir_all(&dir).ok();
    }
    dir
}

// ---------------------------------------------------------------------------
// DTCloud-Plus 前端框架集成
// ---------------------------------------------------------------------------

/// DTCloud-Plus 前端框架仓库地址。
const DTCLOUD_PLUS_REPO: &str = "https://gitee.com/dtcloud360/DTCloud-Plus.git";

/// DTCloud-Plus 默认安装目录名（位于 `~/.dtcloud-code/` 下）。
const DTCLOUD_PLUS_DIR: &str = "dtcloud-plus";

/// DTCloud-Plus 前端框架路径：`~/.dtcloud-code/dtcloud-plus/`
pub fn dtcloud_plus_path() -> PathBuf {
    dtcloud_code_dir().join(DTCLOUD_PLUS_DIR)
}

/// 检测 DTCloud-Plus 前端框架是否已安装。
///
/// 通过检查 `package.json` 和 `src/` 目录是否存在来判断。
pub fn detect_dtcloud_plus() -> bool {
    let path = dtcloud_plus_path();
    path.join("package.json").exists() && path.join("src").exists()
}

/// 检测用户是否可能需要 DTCloud-Plus 前端。
///
/// 当用户提到"前端"、"界面"、"页面"、"Vue" 等关键词时返回 true。
pub fn is_dtcloud_plus_intent(text: &str) -> bool {
    let lower = text.to_lowercase();
    const KEYWORDS: &[&str] = &[
        "前端",
        "界面",
        "页面",
        "vue",
        "element-plus",
        "element plus",
        "dtcloud-plus",
        "dtcloud plus",
        "管理后台",
        "dashboard",
        "列表页",
        "表单页",
        "可视化",
    ];
    KEYWORDS.iter().any(|kw| lower.contains(kw))
}

/// 克隆 DTCloud-Plus 前端框架到 `~/.dtcloud-code/dtcloud-plus/`。
pub fn clone_dtcloud_plus() -> Result<(), String> {
    let target = dtcloud_plus_path();
    if target.exists() {
        eprintln!("📦 DTCloud-Plus 已存在于 {}", target.display());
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

    eprintln!("📦 正在克隆 DTCloud-Plus 前端框架...");
    eprintln!("   来源: {DTCLOUD_PLUS_REPO}");
    eprintln!("   目标: {}", target.display());

    std::fs::create_dir_all(dtcloud_code_dir())
        .map_err(|e| format!("创建 ~/.dtcloud-code/ 失败: {e}"))?;

    let status = Command::new("git")
        .args([
            "clone",
            "--depth",
            "1",
            DTCLOUD_PLUS_REPO,
            &target.to_string_lossy(),
        ])
        .status()
        .map_err(|e| format!("git clone 失败: {e}"))?;

    if !status.success() {
        let _ = std::fs::remove_dir_all(&target);
        return Err(format!(
            "克隆 DTCloud-Plus 失败。请检查网络连接后重试。\n   git clone {DTCLOUD_PLUS_REPO} {}",
            target.display()
        ));
    }

    eprintln!("✅ DTCloud-Plus 克隆完成");
    eprintln!("   安装依赖: cd {} && npm install", target.display());
    Ok(())
}

/// 构建 DTCloud-Plus 前端上下文（注入 system prompt）。
///
/// 检测到 DTCloud-Plus 时返回前端开发规范上下文，包含：
/// - 框架路径、技术栈
/// - 页面生成位置约定（src/views/模块名/）
/// - API 模块位置（src/api/modules/）
/// - 路由注册方式
/// - DTCloud 后端对接约定
///
/// 未安装时返回 None。
pub fn build_dtcloud_plus_context() -> Option<String> {
    if !detect_dtcloud_plus() {
        return None;
    }

    let plus_str = dtcloud_plus_path().display().to_string();

    // 用 push_str 拼接而非 format!，避免 Vue/TS 代码中的花括号与
    // format! 的插值语法冲突。
    let mut out = String::new();
    out.push_str("\n## DTCloud-Plus 前端框架（已接入）\n\n");
    out.push_str(&format!("- **框架路径**: {plus_str}\n"));
    out.push_str("- **技术栈**: DTCloud + TypeScript + Element Plus + Pinia + Vite\n");
    out.push_str(&format!(
        "- **启动开发服务器**: `cd {plus_str} && npm run dev`\n"
    ));
    out.push_str(&format!(
        "- **构建生产版本**: `cd {plus_str} && npm run build:pro`\n"
    ));
    out.push_str("\n### 前端页面开发规范\n\n");
    out.push_str("创建 DTCloud 模块的前端页面时，同时在 DTCloud-Plus 中生成 DTCloud 代码：\n\n");
    out.push_str(
        "1. **页面位置**: `src/views/<模块名>/index.vue`（如 `src/views/libraryBook/index.vue`）\n",
    );
    out.push_str(
        "2. **API 模块**: `src/api/modules/<模块名>.ts`（如 `src/api/modules/libraryBook.ts`）\n",
    );
    out.push_str("3. **类型定义**: `src/api/interface/index.ts` 中追加命名空间\n\n");
    out.push_str("### DTCloud 组件规范（Composition API + `<script setup>`）\n\n");
    out.push_str("```vue\n");
    out.push_str("<template>\n");
    out.push_str("  <div class=\"main-box\">\n");
    out.push_str(
        "    <ProTable ref=\"proTable\" :columns=\"columns\" :request-api=\"getListApi\">\n",
    );
    out.push_str("      <template #tableHeader>\n");
    out.push_str("        <el-button type=\"primary\" :icon=\"CirclePlus\">新增</el-button>\n");
    out.push_str("      </template>\n");
    out.push_str("      <template #operation=\"scope\">\n");
    out.push_str("        <el-button type=\"primary\" link :icon=\"EditPen\">编辑</el-button>\n");
    out.push_str("        <el-button type=\"primary\" link :icon=\"Delete\">删除</el-button>\n");
    out.push_str("      </template>\n");
    out.push_str("    </ProTable>\n");
    out.push_str("  </div>\n");
    out.push_str("</template>\n\n");
    out.push_str("<script setup lang=\"ts\" name=\"moduleName\">\n");
    out.push_str("import { reactive } from \"vue\";\n");
    out.push_str("import ProTable from \"@/components/ProTable/index.vue\";\n");
    out.push_str("import { ColumnProps } from \"@/components/ProTable/interface\";\n");
    out.push_str("import { CirclePlus, Delete, EditPen } from \"@element-plus/icons-vue\";\n");
    out.push_str("import { getListApi, deleteApi } from \"@/api/modules/moduleName\";\n\n");
    out.push_str("const columns = reactive<ColumnProps[]>([\n");
    out.push_str("  { type: \"index\", label: \"#\", width: 80 },\n");
    out.push_str("  { prop: \"name\", label: \"名称\", width: 200 },\n");
    out.push_str("  { prop: \"operation\", label: \"操作\", width: 180, fixed: \"right\" },\n");
    out.push_str("]);\n");
    out.push_str("</script>\n");
    out.push_str("```\n\n");
    out.push_str("### API 模块规范（src/api/modules/模块名.ts）\n\n");
    out.push_str("```typescript\n");
    out.push_str("import http from \"@/api\";\n\n");
    out.push_str(
        "export const getListApi = (params) => http.get(\"/dtcloud/model/search\", params);\n",
    );
    out.push_str(
        "export const createApi = (params) => http.post(\"/dtcloud/model/create\", params);\n",
    );
    out.push_str(
        "export const deleteApi = (params) => http.post(\"/dtcloud/model/unlink\", params);\n",
    );
    out.push_str("```\n\n");
    out.push_str("### DTCloud 后端 JSON-RPC 对接\n\n");
    out.push_str("DTCloud 后端 API 走 JSON-RPC 协议，前端通过封装的 axios 调用：\n");
    out.push_str("- **URL 格式**: `/dtcloud/dataset/call_kw`（JSON-RPC）\n");
    out.push_str("- **认证**: `X-Openerp-Session-Id` header\n");

    Some(out)
}

/// 检测用户输入是否暗示 DTCloud 项目意图（用于框架未安装时提示）。
///
/// 轻量关键词检测，只在 `detect_dtcloud() == false` 时调用一次，
/// 不阻塞聊天流程。
pub fn is_dtcloud_intent(text: &str) -> bool {
    let lower = text.to_lowercase();
    const KEYWORDS: &[&str] = &[
        "dtcloud",
        "odoo",
        "__manifest__",
        "模块",
        "addon",
        "demo",
        "模型",
        "qweb",
        "ir.model",
        "res.partner",
    ];
    KEYWORDS.iter().any(|kw| lower.contains(kw))
}

/// 构建注入 system prompt 的 DTCloud 环境上下文。
///
/// `detect_dtcloud() == true` 时返回环境路径 + 启动命令 + 模块摘要表。
/// 模块摘要表只含模块名+说明（不含模型清单），完整模型清单通过
/// `dtcloud_modules` 工具按需查询，避免占用过多 token。
/// `detect_dtcloud() == false` 时返回 `None`。
pub fn build_dtcloud_context() -> Option<String> {
    if !detect_dtcloud() {
        return None;
    }
    let framework = dtcloud_base_path();
    let addons_ai = dtcloud_addons_ai_dir();
    let framework_str = framework.display();
    let addons_ai_str = addons_ai.display();

    // 扫描可用模块，生成摘要表（仅名称+说明+依赖数）
    let modules = list_available_modules();
    let module_table = if modules.is_empty() {
        String::from("  (暂无已安装模块)\n")
    } else {
        let mut rows = String::new();
        rows.push_str("| 模块名 | 说明 | 依赖数 |\n|--------|------|--------|\n");
        for m in modules.iter().take(30) {
            let summary: String = if m.summary.is_empty() {
                "(无说明)".to_string()
            } else {
                m.summary.chars().take(40).collect()
            };
            rows.push_str(&format!(
                "| {} | {} | {} |\n",
                m.name,
                summary,
                m.depends.len()
            ));
        }
        if modules.len() > 30 {
            rows.push_str(&format!(
                "| ... | (共 {} 个，用 dtcloud_modules 查看全部) | |\n",
                modules.len()
            ));
        }
        rows
    };

    let module_count = modules.len();
    let venv_path = framework.join(".venv");
    let venv_str = venv_path.display();
    let db_info = database_info().unwrap_or_default();
    let plus_info = build_dtcloud_plus_context().unwrap_or_default();
    Some(format!(
        r#"## DTCloud 开发环境

- **框架路径**: {framework_str}
- **虚拟环境**: {venv_str}（所有开发/运行必须在 venv 中，禁止用系统 Python）
- **AI 模块目录**: {addons_ai_str}（AI 生成的模块放这里，与官方 addons/ 区分）
- **激活 venv**: `source {venv_str}/bin/activate`
- **启动服务**: `cd {framework_str} && source .venv/bin/activate && python3 odoo-bin --addons-path=addons,addons_ai -d dtcloud_dev --db_host=localhost --db_user=dtcloud --db_password=dtcloud`
- **安装模块**: `python3 odoo-bin -d dtcloud_dev -i <module_name> --addons-path=addons,addons_ai --stop-after-init`
- **更新模块**: `python3 odoo-bin -d dtcloud_dev -u <module_name> --addons-path=addons,addons_ai --stop-after-init`
- **安装依赖**: `{venv_str}/bin/pip install -r requirements.txt`

### 可复用模块（共 {module_count} 个）

{module_table}
使用 `dtcloud_modules` 工具查询模块详情和模型清单：
- `dtcloud_modules(action="list")` — 列出所有模块
- `dtcloud_modules(action="detail", module="sale")` — 查看模块依赖和 manifest
- `dtcloud_modules(action="models", module="sale")` — 查看模块暴露的模型

**复用方式**：在新模块的 `__manifest__.py` 中声明 `'depends': ['模块名']`，即可继承该模块的模型扩展功能。创建模块时必须放在 `{addons_ai_str}` 目录下。{db_info}{plus_info}

### 开发工作流（推荐顺序）

1. **查询可复用模块**: `dtcloud_modules(action="search", keyword="关键词")`
2. **生成模块骨架**: `dtcloud_scaffold(name="模块名", models=[...])`
   — 可选 `generate_vue=true` 生成 DTCloud 前端，`generate_mobile_api=true` 生成 Flutter API
3. **启动 dev server**: `dtcloud_server(action="start")`（一次启动，代码编辑自动热重载）
4. **安装模块**: `dtcloud_validate(action="install", module="模块名")`（首次必须）
5. **编辑代码**: 随意编辑 Python/XML，`--dev=reload` 自动生效
6. **结构变更后更新**: 修改了字段/depends/新增文件后，必须 `dtcloud_validate(action="update", module="模块名")` 更新数据库 schema
7. **测试**: `dtcloud_validate(action="test", module="模块名")`
8. **查日志诊断**: `dtcloud_server(action="logs")` 或 `dtcloud_server(action="status")`
9. **会话结束**: `dtcloud_server(action="stop")`

**关键区别**：
- `--dev=reload` 只重载 Python 代码，**不修改数据库表结构**
- `dtcloud_validate(update)` 才会同步数据库 schema（新增字段、修改字段类型、加载新视图）
- 新模块首次必须 `install`，后续代码修改只需 `update`（结构变更时）"#
    ))
}

// ---------------------------------------------------------------------------
// 模块发现：扫描 + manifest 解析 + 模型提取
// ---------------------------------------------------------------------------

/// 一个 DTCloud 模块的信息摘要。
#[derive(Debug, Clone, Default)]
pub struct ModuleInfo {
    /// 模块技术名（目录名）。
    pub name: String,
    /// 模块显示名（manifest 的 name 字段）。
    pub display_name: String,
    /// 模块简短说明（manifest 的 summary 字段）。
    pub summary: String,
    /// 模块版本号。
    pub version: String,
    /// 依赖的其他模块技术名列表。
    pub depends: Vec<String>,
    /// 模块所在目录的完整路径。
    pub path: String,
    /// 模块来源："addons"（官方）或 "addons_ai"（AI 生成）。
    pub source: String,
}

/// 扫描 `addons/` 和 `addons_ai/` 下所有含 `__manifest__.py` 的子目录，
/// 返回可用的模块列表（按名称排序）。
pub fn list_available_modules() -> Vec<ModuleInfo> {
    let base = dtcloud_base_path();
    let scan_dirs = [
        ("addons", base.join("addons")),
        ("addons_ai", base.join("addons_ai")),
    ];

    let mut modules = Vec::new();
    for (source, dir) in &scan_dirs {
        let entries = match std::fs::read_dir(dir) {
            Ok(e) => e,
            Err(_) => continue, // 目录不存在，跳过
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let manifest_path = path.join("__manifest__.py");
            if !manifest_path.exists() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let info = parse_manifest_full(&path, &name, source);
            modules.push(info);
        }
    }

    modules.sort_by(|a, b| a.name.cmp(&b.name));
    modules
}

/// 解析 DTCloud 模块的 `__manifest__.py`（不执行 Python，纯文本解析）。
///
/// 提取 `name`/`summary`/`version`/`depends` 等关键字段。
/// `depends` 是列表类型，用简易状态机提取引号内的字符串元素。
pub fn parse_manifest_full(module_dir: &Path, tech_name: &str, source: &str) -> ModuleInfo {
    let manifest_path = module_dir.join("__manifest__.py");
    let content = std::fs::read_to_string(&manifest_path).unwrap_or_default();

    let display_name =
        extract_string_field(&content, "name").unwrap_or_else(|| tech_name.to_string());
    let summary = extract_string_field(&content, "summary").unwrap_or_default();
    let version = extract_string_field(&content, "version").unwrap_or_default();
    let depends = extract_list_field(&content, "depends");

    ModuleInfo {
        name: tech_name.to_string(),
        display_name,
        summary,
        version,
        depends,
        path: module_dir.display().to_string(),
        source: source.to_string(),
    }
}

/// 从 manifest 文本中提取字符串类型字段的值（`'key': 'value'`）。
fn extract_string_field(content: &str, key: &str) -> Option<String> {
    // 匹配 'key' 或 "key" 后跟冒号
    for quote in &['\'', '"'] {
        let pattern = format!("{quote}{key}{quote}");
        if let Some(pos) = content.find(&pattern) {
            let after = &content[pos + pattern.len()..];
            // 找到冒号后的值
            if let Some(colon) = after.find(':') {
                let val_part = after[colon + 1..].trim_start();
                if val_part.starts_with(*quote) {
                    let inner = &val_part[1..];
                    if let Some(end) = inner.find(*quote) {
                        return Some(inner[..end].to_string());
                    }
                }
            }
        }
    }
    None
}

/// 从 manifest 文本中提取列表类型字段的值（`'key': ['a', 'b']`）。
///
/// 返回列表中所有引号内的字符串元素。
fn extract_list_field(content: &str, key: &str) -> Vec<String> {
    for quote in &['\'', '"'] {
        let pattern = format!("{quote}{key}{quote}");
        if let Some(pos) = content.find(&pattern) {
            let after = &content[pos + pattern.len()..];
            if let Some(colon) = after.find(':') {
                let val_part = after[colon + 1..].trim_start();
                if let Some(bracket_start) = val_part.find('[') {
                    let bracket_content = &val_part[bracket_start + 1..];
                    if let Some(bracket_end) = bracket_content.find(']') {
                        let inner = &bracket_content[..bracket_end];
                        // 提取所有引号内的字符串
                        let mut items = Vec::new();
                        let mut chars = inner.chars().peekable();
                        while let Some(&ch) = chars.peek() {
                            if ch == *quote {
                                chars.next(); // 消费开引号
                                let mut item = String::new();
                                while let Some(&c) = chars.peek() {
                                    if c == *quote {
                                        chars.next(); // 消费闭引号
                                        break;
                                    }
                                    item.push(c);
                                    chars.next();
                                }
                                if !item.is_empty() {
                                    items.push(item);
                                }
                            } else {
                                chars.next();
                            }
                        }
                        return items;
                    }
                }
            }
        }
    }
    Vec::new()
}

/// 一个 DTCloud 模型的信息。
#[derive(Debug, Clone)]
pub struct ModelInfo {
    /// 模型技术名（`_name` 的值），如 `library.book`。
    pub name: String,
    /// 模型描述（`_description` 的值）。
    pub description: String,
    /// 如果是继承扩展，记录被继承的模型名（`_inherit` 的值）。
    pub inherits: Vec<String>,
    /// 定义该模型的文件路径。
    pub file: String,
}

/// 扫描模块 `models/` 目录下所有 `.py` 文件，提取模型声明。
///
/// 用正则提取 `_name = 'xxx'`、`_description = 'xxx'`、`_inherit = 'xxx'`。
/// 不执行 Python，速度快。
pub fn scan_module_models(module_dir: &Path) -> Vec<ModelInfo> {
    let models_dir = module_dir.join("models");
    let entries = match std::fs::read_dir(&models_dir) {
        Ok(e) => e,
        Err(_) => return Vec::new(),
    };

    let mut models = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("py") {
            continue;
        }
        let content = match std::fs::read_to_string(&path) {
            Ok(c) => c,
            Err(_) => continue,
        };
        let file_str = path.display().to_string();

        // 提取 _name
        let name = extract_py_string_assign(&content, "_name");
        // 提取 _inherit（可能是字符串或列表）
        let inherits = extract_py_inherit(&content);
        // 提取 _description
        let description = extract_py_string_assign(&content, "_description").unwrap_or_default();

        if name.is_some() || !inherits.is_empty() {
            models.push(ModelInfo {
                name: name.unwrap_or_default(),
                description,
                inherits,
                file: file_str,
            });
        }
    }
    models
}

/// 从 Python 代码中提取 `name = 'value'` 形式的字符串赋值。
fn extract_py_string_assign(content: &str, var: &str) -> Option<String> {
    // 匹配 _name = 'xxx' 或 _name = "xxx"
    for quote in &['\'', '"'] {
        let pattern = format!("{var}{q} =", var = var, q = quote);
        // 也匹配 _name='xxx'（无空格）
        let pattern_nospace = format!("{}{}=", var, quote);
        for pat in &[pattern.as_str(), pattern_nospace.as_str()] {
            if let Some(pos) = content.find(pat) {
                let after = &content[pos + pat.len()..];
                let inner = &after[1..]; // 跳过开引号
                if let Some(end) = inner.find(*quote) {
                    return Some(inner[..end].to_string());
                }
            }
        }
        // 也匹配带空格的 _name = 'xxx'（= 在引号前有空格）
        let eq_pattern = format!("{} =", var);
        if let Some(pos) = content.find(&eq_pattern) {
            let after = &content[pos + eq_pattern.len()..];
            let trimmed = after.trim_start();
            if trimmed.starts_with(*quote) {
                let inner = &trimmed[1..];
                if let Some(end) = inner.find(*quote) {
                    return Some(inner[..end].to_string());
                }
            }
        }
    }
    None
}

/// 从 Python 代码中提取 `_inherit` 的值（字符串或列表）。
fn extract_py_inherit(content: &str) -> Vec<String> {
    // _inherit = 'xxx' 或 _inherit = ['xxx', 'yyy']
    let eq_pattern = "_inherit";
    let pos = match content.find(eq_pattern) {
        Some(p) => p,
        None => return Vec::new(),
    };
    let after = &content[pos + eq_pattern.len()..];
    // 找到 = 号
    let eq_pos = match after.find('=') {
        Some(p) => p,
        None => return Vec::new(),
    };
    let val_part = after[eq_pos + 1..].trim_start();

    // 列表形式
    if val_part.starts_with('[') {
        return extract_list_field(content, "_inherit");
    }

    // 单字符串形式
    for quote in &['\'', '"'] {
        if val_part.starts_with(*quote) {
            let inner = &val_part[1..];
            if let Some(end) = inner.find(*quote) {
                return vec![inner[..end].to_string()];
            }
        }
    }
    Vec::new()
}

// ---------------------------------------------------------------------------
// 受管更新 API（dtcode update）
//
// 提供 `update_dtcloud` / `check_dtcloud_update` / `pin_dtcloud` 与对称的
// `update_company_ai_rules` / `check_company_ai_rules_update` / `pin_company_ai_rules`，
// 把受管的 DTCloud 与企业 AI 规范仓的版本生命周期纳入本仓库可观测、可钉版本的范围。
//
// 所有命令为同步阻塞调用（git 子进程）；如需 async 暴露，CLI 层用
// `tokio::task::spawn_blocking` 包装。
// ---------------------------------------------------------------------------

/// 单组件的更新报告，落盘到 `<component_root>/.dtcloud-meta.json`。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UpdateReport {
    /// 组件名：`"dtcloud"` 或 `"company-ai-rules"`。
    pub component: String,
    /// 框架目录绝对路径。
    pub path: std::path::PathBuf,
    /// 仓库 URL。
    pub source: String,
    /// 拉取前的本地 commit 短 SHA（fresh 时为 `"unknown"`）。
    pub local_before: String,
    /// 拉取后的本地 commit 短 SHA（check 路径留空 —— check 不改本地）。
    pub local_after: String,
    /// 远端领先本地 HEAD 的 commit 数（`git rev-list --count HEAD..@{u}`）。
    ///
    /// - `check_*` 路径：fetch 后统计，本地无变化；
    /// - `update_*` 成功路径：pull 后 HEAD == @{u}，记 0；
    /// - `update_*` 失败（Diverged/Failed）路径：保留 fetch 缓存里的上游偏移；
    /// - `pin_*` 路径：钉到具体 commit 后 HEAD 已脱离 @{u}，记 0（pin 不 fetch）。
    #[serde(default)]
    pub remote_ahead: usize,
    /// `git tag --points-at HEAD` 命中 HEAD 的 tag 列表。
    pub tags: Vec<String>,
    /// 更新状态。
    pub status: UpdateStatus,
    /// 此次调用是否写入项目级 lock 文件。
    pub pinned: bool,
}

/// 受管 update/pin 的失败分类。
///
/// 区分 git 操作失败（`Git`）与「本地与远端已分叉」（`Diverged`）——
/// 分叉时给调用方明确信号（不是 pull 错误，是历史已经分叉），便于上层
/// 提示「先 commit 或 git pull 后再 update」。
#[derive(Debug)]
pub enum UpdateError {
    /// git 操作失败（pull/fetch/checkout 启动或退出非零；meta 写盘失败等）。
    Git(String),
    /// 本地与远端分叉：`git pull --ff-only` 无法 fast-forward。
    Diverged {
        /// 本地 HEAD 短 SHA。
        local: String,
        /// 远端领先本地 HEAD 的 commit 数（`rev-list HEAD..@{u}`）。
        remote_ahead: usize,
    },
}

impl std::fmt::Display for UpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UpdateError::Git(msg) => f.write_str(msg),
            UpdateError::Diverged { local, remote_ahead } => write!(
                f,
                "本地分叉（本地 {local}，远端领先 {remote_ahead} 个 commit）。先 commit 或 git pull 后再 update"
            ),
        }
    }
}

impl std::error::Error for UpdateError {}

impl From<String> for UpdateError {
    fn from(s: String) -> Self {
        UpdateError::Git(s)
    }
}

/// 更新状态枚举。
///
/// `Failed(String)` 携带原始错误信息；`strict=false` 时容忍并写入 meta，
/// `strict=true` 时上抛 `Err`。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UpdateStatus {
    /// 本地已是最新。
    UpToDate,
    /// 成功拉取新 commit。
    Updated,
    /// local 与 remote 已分叉（pull 失败：non-fast-forward 等）。
    Diverged,
    /// pull 命令本身报错（网络/git 错误）；strict=false 容忍，true 上抛。
    Failed(String),
}

fn meta_path_for(component_root: &std::path::Path) -> std::path::PathBuf {
    component_root.join(".dtcloud-meta.json")
}

#[cfg_attr(not(test), allow(dead_code))]
fn read_meta(component_root: &std::path::Path) -> Option<UpdateReport> {
    let p = meta_path_for(component_root);
    let data = std::fs::read_to_string(&p).ok()?;
    serde_json::from_str(&data).ok()
}

fn write_meta(component_root: &std::path::Path, report: &UpdateReport) -> Result<(), String> {
    let p = meta_path_for(component_root);
    let data =
        serde_json::to_string_pretty(report).map_err(|e| format!("序列化 meta 失败: {e}"))?;
    std::fs::write(&p, data).map_err(|e| format!("写 {} 失败: {e}", p.display()))
}

fn short_sha(s: &str) -> String {
    s.chars().take(7).collect()
}

fn current_head(repo: &std::path::Path) -> String {
    Command::new("git")
        .args(["-C", &repo.to_string_lossy(), "rev-parse", "HEAD"])
        .output()
        .ok()
        .and_then(|o| {
            if o.status.success() {
                Some(String::from_utf8_lossy(&o.stdout).trim().to_string())
            } else {
                None
            }
        })
        .unwrap_or_else(|| "unknown".to_string())
}

fn describe_tags(repo: &std::path::Path) -> Vec<String> {
    Command::new("git")
        .args(["-C", &repo.to_string_lossy(), "tag", "--points-at", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// `git rev-list --count HEAD..@{u}`：远端领先本地 HEAD 的 commit 数。
///
/// - 返回 `Some(n)`：上游领先 N 个 commit（n == 0 表示同步或本地领先）；
/// - 返回 `None`：`@{u}` 不可解析、命令失败或 stdout 非数字 —— 视为无法判定。
fn rev_count_head_to_upstream(repo: &std::path::Path) -> Option<u64> {
    let out = Command::new("git")
        .args([
            "-C",
            &repo.to_string_lossy(),
            "rev-list",
            "--count",
            "HEAD..@{u}",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse::<u64>()
        .ok()
}

/// 受管更新核心逻辑（可复用）。
///
/// 已存在则 `git pull --ff-only`；不存在返回 `Err`。`strict=true` 在 pull
/// 失败时返回 `Err`；否则写 meta 并 warn。
///
/// 失败分类：
/// - 本地与上游分叉（`rev-list HEAD..@{u}` > 0）→ `UpdateStatus::Diverged`，
///   strict 时返回 `UpdateError::Diverged`；
/// - 其他 pull 失败（网络、权限、`@{{u}}` 不可解析等）→ `UpdateStatus::Failed(msg)`，
///   strict 时返回 `UpdateError::Git(msg)`。
///
/// 失败时 `local_after` 与 `local_before` 保持一致（pull 未生效），便于
/// 调用方直观看出「本地 X、远端在 N 个 commit 之后」。`remote_ahead` 记录
/// 上游偏移（fetch 缓存里 @{u} 指向的 commit 数）。
///
/// meta 写入失败视为严重错误（meta 是受管状态的唯一来源，丢失会令调用方对
/// 本地状态的视图错位），与成功路径一致：失败时 `?` 上抛（→ `UpdateError::Git`）。
fn update_at_impl(
    path: &Path,
    component: &str,
    source: &str,
    strict: bool,
) -> Result<UpdateReport, UpdateError> {
    if !path.exists() {
        return Err(UpdateError::Git(format!(
            "{component} 未安装（{} 不存在）。请先运行 `dtcode init dtcloud`。",
            path.display()
        )));
    }
    let mut report = UpdateReport {
        component: component.to_string(),
        path: path.to_path_buf(),
        source: source.to_string(),
        local_before: short_sha(&current_head(path)),
        local_after: String::new(),
        remote_ahead: 0,
        tags: Vec::new(),
        status: UpdateStatus::UpToDate,
        pinned: false,
    };
    let status = Command::new("git")
        .args(["-C", &path.to_string_lossy(), "pull", "--ff-only"])
        .status()
        .map_err(|e| UpdateError::Git(format!("git pull 启动失败: {e}")))?;
    if !status.success() {
        let msg = format!("`git pull` 退出码 {:?}", status.code());
        // 区分分叉 vs 网络/git 错误：分叉时上游领先 N 个 commit（N > 0），
        // rev-list 返回正数；其他情形（rev-list 失败或返回 0）保持 Failed。
        let remote_ahead = rev_count_head_to_upstream(path).unwrap_or(0);
        report.status = if remote_ahead > 0 {
            UpdateStatus::Diverged
        } else {
            UpdateStatus::Failed(msg.clone())
        };
        // pull 未生效，本地 HEAD 不变；明确把 local_after 设为 local_before
        // 而不是留空，方便调用方对比。
        report.local_after = report.local_before.clone();
        report.remote_ahead = remote_ahead as usize;
        // meta 写入失败与成功路径一致上抛：受管状态丢了 = 异常，调用方必须知晓。
        write_meta(path, &report)?;
        if strict {
            return Err(match report.status {
                UpdateStatus::Diverged => UpdateError::Diverged {
                    local: report.local_before.clone(),
                    remote_ahead: report.remote_ahead,
                },
                UpdateStatus::Failed(m) => UpdateError::Git(m),
                _ => unreachable!(),
            });
        }
        match &report.status {
            UpdateStatus::Diverged => {
                eprintln!(
                    "   ⚠ 本地分支与远端分叉（pull --ff-only 无法 fast-forward），将保持当前版本。"
                );
            }
            UpdateStatus::Failed(m) => {
                eprintln!("   ⚠ {m}，将保持当前版本。");
            }
            _ => unreachable!(),
        }
        return Ok(report);
    }
    report.local_after = short_sha(&current_head(path));
    report.tags = describe_tags(path);
    // pull 成功，HEAD 已与 @{u} 同步。
    report.remote_ahead = 0;
    report.status = if report.local_before == report.local_after {
        UpdateStatus::UpToDate
    } else {
        UpdateStatus::Updated
    };
    write_meta(path, &report)?;
    Ok(report)
}

/// 路径参数化的 DTCloud 更新（用于端到端测试）。
pub fn update_dtcloud_at(
    path: &Path,
    source: &str,
    strict: bool,
) -> Result<UpdateReport, UpdateError> {
    update_at_impl(path, "dtcloud", source, strict)
}

/// 路径参数化的企业 AI 规范更新（用于端到端测试）。
pub fn update_company_ai_rules_at(
    path: &Path,
    source: &str,
    strict: bool,
) -> Result<UpdateReport, UpdateError> {
    update_at_impl(path, "company-ai-rules", source, strict)
}

/// 拉取 DTCloud 仓库最新代码。
///
/// 已存在则 `git pull --ff-only`；不存在返回 `Err`（首次 install 走
/// `clone_dtcloud`）。`strict=true` 在 pull 失败时返回 `Err`；否则仅 warn。
pub fn update_dtcloud(strict: bool) -> Result<UpdateReport, UpdateError> {
    update_dtcloud_at(&dtcloud_base_path(), DTCLOUD_REPO, strict)
}

/// 检查 DTCloud 更新（**fetch-only**：只 `git fetch`，不 pull，不写 meta）。
///
/// 返回 `local_before = HEAD`（当前未变）、`local_after = ""`（不变就不记）、
/// `remote_ahead = rev-list --count HEAD..@{u}`；`status = UpToDate`。
/// `strict=false` 时若 fetch 失败则 warn 并按 `UpToDate/0` 报告（check 语义是
/// 「查询」，不是「变更」；网络问题不应升级为错误）；`strict=true` 时 fetch
/// 失败 → `Err(UpdateError::Git(msg))`，与 update 路径一致。
pub fn check_dtcloud_update(strict: bool) -> Result<UpdateReport, UpdateError> {
    check_at_impl(&dtcloud_base_path(), "dtcloud", DTCLOUD_REPO, strict)
}

/// 拉取企业 AI 规范仓库最新代码。
pub fn update_company_ai_rules(strict: bool) -> Result<UpdateReport, UpdateError> {
    update_company_ai_rules_at(&company_ai_rules_path(), COMPANY_AI_RULES_REPO, strict)
}

/// 检查企业 AI 规范更新（**fetch-only**：只 `git fetch`，不 pull，不写 meta）。
pub fn check_company_ai_rules_update(strict: bool) -> Result<UpdateReport, UpdateError> {
    check_at_impl(
        &company_ai_rules_path(),
        "company-ai-rules",
        COMPANY_AI_RULES_REPO,
        strict,
    )
}

/// 路径参数化的 DTCloud 检查（用于端到端测试）。
pub fn check_dtcloud_at(
    path: &Path,
    source: &str,
    strict: bool,
) -> Result<UpdateReport, UpdateError> {
    check_at_impl(path, "dtcloud", source, strict)
}

/// 路径参数化的企业 AI 规范检查（用于端到端测试）。
pub fn check_company_ai_rules_at(
    path: &Path,
    source: &str,
    strict: bool,
) -> Result<UpdateReport, UpdateError> {
    check_at_impl(path, "company-ai-rules", source, strict)
}

/// 受管 check 核心逻辑（fetch-only）。
///
/// `git fetch` 更新远端 tracking refs（不动 working tree，不动 meta），
/// 再用 `rev-list --count HEAD..@{u}` 报告远端偏移。`strict=false` 时 fetch
/// 失败 warn 并按 UpToDate/0 报告（check 的语义是「查询」，网络抖动不应
/// 升级为错误）；`strict=true` 时 fetch 失败 → `Err(UpdateError::Git(msg))`，
/// 让 CI 一致 fail。
fn check_at_impl(
    repo: &Path,
    component: &str,
    source: &str,
    strict: bool,
) -> Result<UpdateReport, UpdateError> {
    if !repo.exists() {
        return Err(UpdateError::Git(format!(
            "{component} 未安装（{} 不存在）。请先运行 `dtcode init dtcloud`。",
            repo.display()
        )));
    }
    let fetch = Command::new("git")
        .args(["-C", &repo.to_string_lossy(), "fetch", "--quiet"])
        .status()
        .map_err(|e| UpdateError::Git(format!("git fetch 启动失败: {e}")))?;
    if !fetch.success() {
        let msg = format!("`git fetch` 退出码 {:?}", fetch.code());
        if strict {
            return Err(UpdateError::Git(msg));
        }
        eprintln!("   ⚠ {msg}，按 UpToDate/0 报告。");
        return Ok(UpdateReport {
            component: component.to_string(),
            path: repo.to_path_buf(),
            source: source.to_string(),
            local_before: short_sha(&current_head(repo)),
            local_after: String::new(),
            remote_ahead: 0,
            tags: describe_tags(repo),
            status: UpdateStatus::UpToDate,
            pinned: false,
        });
    }
    let remote_ahead = rev_count_head_to_upstream(repo).unwrap_or(0) as usize;
    let local_before = short_sha(&current_head(repo));
    let tags = describe_tags(repo);
    Ok(UpdateReport {
        component: component.to_string(),
        path: repo.to_path_buf(),
        source: source.to_string(),
        local_before,
        local_after: String::new(), // check 不改本地，留空表示「无变化」
        remote_ahead,
        tags,
        status: UpdateStatus::UpToDate,
        pinned: false,
    })
}

/// Pin 核心逻辑：checkout → 写项目级 lock + meta 到 `lock_root`。
///
/// 注意：pin 后**不**做 `git pull`。理由：checkout 到具体 commit-ish 后
/// HEAD 已落到目标 commit，再 pull 会进 detached HEAD 且通常失败；
/// pin 的语义本身就是「锁定到这个 commit」，无需再拉新。
///
/// meta 写盘失败与 update 路径一致上抛：受管状态丢了 = 异常，调用方必须知晓。
fn pin_at_impl(
    path: &Path,
    component: &str,
    source: &str,
    sha_or_tag: &str,
    lock_root: &Path,
) -> Result<UpdateReport, UpdateError> {
    if !path.exists() {
        return Err(UpdateError::Git(format!(
            "{component} 未安装。请先运行 `dtcode init dtcloud` 或 `dtcode update {component}`。"
        )));
    }
    let before = short_sha(&current_head(path));
    let status = Command::new("git")
        .args(["-C", &path.to_string_lossy(), "checkout", sha_or_tag])
        .status()
        .map_err(|e| UpdateError::Git(format!("git checkout 启动失败: {e}")))?;
    if !status.success() {
        return Err(UpdateError::Git(format!(
            "`git checkout {sha_or_tag}` 失败（退出码 {:?}）",
            status.code()
        )));
    }
    let after = short_sha(&current_head(path));
    let tags = describe_tags(path);
    let status_enum = if before == after {
        UpdateStatus::UpToDate
    } else {
        UpdateStatus::Updated
    };
    let lock_path = lock_root.join(format!(".{component}.lock"));
    let lock = serde_json::json!({
        "commit": &after,
        "tag": tags.first().cloned().unwrap_or_default(),
        "pinned_at": now_unix_secs(),
        "source": source,
    });
    let lock_json = serde_json::to_string_pretty(&lock)
        .map_err(|e| UpdateError::Git(format!("序列化 {} 失败: {e}", lock_path.display())))?;
    std::fs::write(&lock_path, lock_json)
        .map_err(|e| UpdateError::Git(format!("写 {} 失败: {e}", lock_path.display())))?;
    let report = UpdateReport {
        component: component.to_string(),
        path: path.to_path_buf(),
        source: source.to_string(),
        local_before: before,
        local_after: after,
        remote_ahead: 0, // pin 不 fetch；HEAD 已脱离 @{u}，记 0（语义见字段文档）
        tags,
        status: status_enum,
        pinned: true,
    };
    write_meta(path, &report)?;
    Ok(report)
}

/// 路径参数化的 DTCloud pin（lock 写到 cwd，用于端到端测试）。
pub fn pin_dtcloud_at(
    path: &Path,
    source: &str,
    sha_or_tag: &str,
) -> Result<UpdateReport, UpdateError> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    pin_at_impl(path, "dtcloud", source, sha_or_tag, &cwd)
}

/// 路径参数化的企业 AI 规范 pin（lock 写到 cwd，用于端到端测试）。
pub fn pin_company_ai_rules_at(
    path: &Path,
    source: &str,
    sha_or_tag: &str,
) -> Result<UpdateReport, UpdateError> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    pin_at_impl(path, "company-ai-rules", source, sha_or_tag, &cwd)
}

/// 解析 lock 文件目标目录。
///
/// `Some(p)` 走指定路径；`None` 回退到 `current_dir()`（保留旧默认行为）。
/// 用 `unwrap_or_else` 处理 cwd 读取失败（罕见，如 cwd 被删），回退到 `.`。
fn resolve_lock_root(lock_dir: Option<&Path>) -> PathBuf {
    match lock_dir {
        Some(p) => p.to_path_buf(),
        None => std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
    }
}

/// 将 DTCloud 钉到指定 commit-ish（短 SHA / 全 SHA / tag / branch）。
///
/// checkout → 写项目级 lock。lock 写入位置由 `lock_dir` 决定：`Some` 走指定
/// 目录；`None` 回退到 `current_dir()`（保留旧默认）。CLI 用 `--project-root`
/// 把 worktree / monorepo 场景的 lock 落到正确位置，避免被丢进临时目录。
pub fn pin_dtcloud(sha_or_tag: &str, lock_dir: Option<&Path>) -> Result<UpdateReport, UpdateError> {
    let lock_root = resolve_lock_root(lock_dir);
    pin_at_impl(
        &dtcloud_base_path(),
        "dtcloud",
        DTCLOUD_REPO,
        sha_or_tag,
        &lock_root,
    )
}

/// 将企业 AI 规范钉到指定 commit-ish。`lock_dir` 语义同 `pin_dtcloud`。
pub fn pin_company_ai_rules(
    sha_or_tag: &str,
    lock_dir: Option<&Path>,
) -> Result<UpdateReport, UpdateError> {
    let lock_root = resolve_lock_root(lock_dir);
    pin_at_impl(
        &company_ai_rules_path(),
        "company-ai-rules",
        COMPANY_AI_RULES_REPO,
        sha_or_tag,
        &lock_root,
    )
}

/// 当前 Unix 纪元秒数（自 `chrono` 风格改为纯 `std::time` —— 不引第三方依赖）。
///
/// 用途：lock 文件里的 `pinned_at` 时间戳。**不是** ISO 8601 —— 是裸秒数
/// （`format!("{secs}")`），人类可读够用且无 chrono 依赖。
fn now_unix_secs() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{secs}")
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    /// RAII guard for the process-wide cwd: drops restore the captured cwd.
    ///
    /// `std::env::set_current_dir` is process-global; without this guard, a
    /// panic in the middle of a test would leave cwd poisoned for the rest
    /// of the suite (which runs tests in parallel by default). The guard is
    /// declared **before** `set_current_dir(&tmp)`, so Drop runs at scope
    /// exit regardless of panics along the way.
    struct CwdGuard(PathBuf);

    impl Drop for CwdGuard {
        fn drop(&mut self) {
            let _ = std::env::set_current_dir(&self.0);
        }
    }

    fn make_fake_remote(tmp: &std::path::Path, name: &str) -> std::path::PathBuf {
        let remote = tmp.join(format!("{name}-remote"));
        std::fs::create_dir_all(&remote).unwrap();
        // 初始化裸仓库风格（带 working tree），方便后续 clone。
        let init = Command::new("git")
            .args(["init", "-q", "-b", "main", &remote.to_string_lossy()])
            .status();
        assert!(
            init.map(|s| s.success()).unwrap_or(false),
            "git init failed"
        );
        // 配置 user（避免 commit 时缺 user.email/user.name）。
        for kv in [("user.email", "test@test.com"), ("user.name", "Test")] {
            let s = Command::new("git")
                .args(["-C", &remote.to_string_lossy(), "config", kv.0, kv.1])
                .status()
                .expect("spawn git config");
            assert!(s.success(), "git config {} failed in fixture", kv.0);
        }
        std::fs::write(remote.join("README.md"), "v1\n").unwrap();
        let add = Command::new("git")
            .args(["-C", &remote.to_string_lossy(), "add", "."])
            .status();
        assert!(add.map(|s| s.success()).unwrap_or(false), "git add failed");
        let commit = Command::new("git")
            .args(["-C", &remote.to_string_lossy(), "commit", "-q", "-m", "v1"])
            .status();
        assert!(
            commit.map(|s| s.success()).unwrap_or(false),
            "git commit failed"
        );
        remote
    }

    fn clone_at(local: &std::path::Path, remote: &std::path::Path) {
        let s = Command::new("git")
            .args([
                "clone",
                "-q",
                &remote.to_string_lossy(),
                &local.to_string_lossy(),
            ])
            .status()
            .expect("spawn git clone");
        assert!(s.success(), "git clone failed: {:?}", local);
        for kv in [("user.email", "test@test.com"), ("user.name", "Test")] {
            let _ = Command::new("git")
                .args(["-C", &local.to_string_lossy(), "config", kv.0, kv.1])
                .status();
        }
    }

    fn add_commit(repo: &std::path::Path, msg: &str) {
        std::fs::write(repo.join("README.md"), format!("{msg}\n")).unwrap();
        let s = Command::new("git")
            .args(["-C", &repo.to_string_lossy(), "add", "."])
            .status()
            .expect("spawn git add");
        assert!(s.success(), "git add failed in fixture");
        let s = Command::new("git")
            .args(["-C", &repo.to_string_lossy(), "commit", "-q", "-m", msg])
            .status()
            .expect("spawn git commit");
        assert!(s.success(), "git commit failed in fixture");
    }

    fn read_head(repo: &std::path::Path) -> String {
        let out = Command::new("git")
            .args(["-C", &repo.to_string_lossy(), "rev-parse", "HEAD"])
            .output()
            .expect("git rev-parse");
        assert!(out.status.success());
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    #[test]
    fn test_update_dtcloud_at_pulls_new_commit() {
        let tmp = TempDir::new().unwrap();
        let remote = make_fake_remote(tmp.path(), "dtc");
        let local = tmp.path().join("dtcloud");
        clone_at(&local, &remote);
        // 推进 remote 一个新 commit。
        add_commit(&remote, "v2");

        let report = update_dtcloud_at(&local, "test-remote", false).unwrap();
        assert_eq!(report.component, "dtcloud");
        assert_eq!(report.status, UpdateStatus::Updated);
        assert_ne!(report.local_before, report.local_after);
        assert!(!report.pinned);
        assert_eq!(report.source, "test-remote");
        // meta 文件应当落盘到 component_root。
        assert!(local.join(".dtcloud-meta.json").exists());
        let read_back = read_meta(&local).unwrap();
        assert_eq!(read_back.status, UpdateStatus::Updated);
    }

    #[test]
    fn test_update_dtcloud_at_uptodate_when_no_new_commits() {
        let tmp = TempDir::new().unwrap();
        let remote = make_fake_remote(tmp.path(), "dtc");
        let local = tmp.path().join("dtcloud");
        clone_at(&local, &remote);

        let report = update_dtcloud_at(&local, "test-remote", false).unwrap();
        assert_eq!(report.status, UpdateStatus::UpToDate);
        assert_eq!(report.local_before, report.local_after);
        // fresh remote 无 tag，应为空。
        assert!(report.tags.is_empty());
    }

    #[test]
    fn test_update_dtcloud_at_errors_when_path_missing() {
        let tmp = TempDir::new().unwrap();
        let missing = tmp.path().join("does-not-exist");
        let result = update_dtcloud_at(&missing, "test-remote", false);
        assert!(result.is_err());
        let msg = result.unwrap_err().to_string();
        assert!(msg.contains("未安装"), "expected '未安装' in error: {msg}");
    }

    /// strict + Diverged 应返回 `UpdateError::Diverged`，携带 local + remote_ahead。
    #[test]
    fn test_update_dtcloud_at_strict_diverged_returns_diverged_error() {
        let tmp = TempDir::new().unwrap();
        let remote = make_fake_remote(tmp.path(), "dtc");
        let local = tmp.path().join("dtcloud");
        clone_at(&local, &remote);
        add_commit(&remote, "remote-advance");
        add_commit(&local, "local-advance");

        let result = update_dtcloud_at(&local, "test-remote", true);
        match result {
            Err(UpdateError::Diverged {
                local,
                remote_ahead,
            }) => {
                assert_eq!(remote_ahead, 1, "远端领先 1 个 commit");
                assert_eq!(local.len(), 7, "local 应是短 SHA");
            }
            other => panic!("strict + diverged 应返回 Diverged，实际: {other:?}"),
        }
    }

    #[test]
    fn test_update_dtcloud_at_strict_true_does_not_panic_on_success() {
        let tmp = TempDir::new().unwrap();
        let remote = make_fake_remote(tmp.path(), "dtc");
        let local = tmp.path().join("dtcloud");
        clone_at(&local, &remote);

        // strict=true 且 pull 成功 → 不应报错。
        let report = update_dtcloud_at(&local, "test-remote", true).unwrap();
        assert_eq!(report.status, UpdateStatus::UpToDate);
    }

    #[test]
    fn test_update_company_ai_rules_at_pulls_new_commit() {
        let tmp = TempDir::new().unwrap();
        let remote = make_fake_remote(tmp.path(), "rules");
        let local = tmp.path().join("company-ai-rules");
        clone_at(&local, &remote);
        add_commit(&remote, "rules-v2");

        let report = update_company_ai_rules_at(&local, "test-remote", false).unwrap();
        assert_eq!(report.component, "company-ai-rules");
        assert_eq!(report.status, UpdateStatus::Updated);
        assert_ne!(report.local_before, report.local_after);
        assert!(local.join(".dtcloud-meta.json").exists());
    }

    /// Follow-up 1：本地与远端分叉时（local 和 remote 各自领先于共同祖先），
    /// `update_at_impl` 应返回 `UpdateStatus::Diverged`，而非笼统的 `Failed`。
    #[test]
    fn test_update_dtcloud_at_returns_diverged_when_local_and_remote_have_diverged() {
        let tmp = TempDir::new().unwrap();
        let remote = make_fake_remote(tmp.path(), "dtc");
        let local = tmp.path().join("dtcloud");
        clone_at(&local, &remote);

        // 让 remote 推进一个 commit（remote 现在领先于 local 的共同祖先）。
        add_commit(&remote, "remote-advance");
        // 同时让 local 也提交一个不同的 commit（local 现在也领先于共同祖先）。
        // 此时 local 与 remote 各自有不同的 commit，形成分叉。
        add_commit(&local, "local-advance");

        let before_head = read_head(&local);
        let report = update_dtcloud_at(&local, "test-remote", false).unwrap();
        let after_head = read_head(&local);

        assert_eq!(
            report.status,
            UpdateStatus::Diverged,
            "分叉场景应产出 Diverged；上游验证：本地 {before_head}、远端在 1 个 commit 之后、本地 HEAD 未被改动"
        );
        // pull 没成功，所以 local HEAD 不变。
        assert_eq!(
            before_head, after_head,
            "分叉场景下 pull 失败，本地 HEAD 应不变"
        );
    }

    /// Follow-up 1 反向断言：当 pull 失败**不是**因为分叉（这里是 remote 不可达），
    /// `rev-list HEAD..@{u}` 返回 0（上游 ref 仍指向原 cache 的 commit），
    /// 应保持 `Failed` 而非误判为 `Diverged`。
    #[test]
    fn test_update_dtcloud_at_returns_failed_when_pull_fails_not_diverged() {
        let tmp = TempDir::new().unwrap();
        let remote = make_fake_remote(tmp.path(), "dtc");
        let local = tmp.path().join("dtcloud");
        clone_at(&local, &remote);

        // 把 origin 指向一个不存在的路径：pull 会以「非 git 仓库」失败（exit 1），
        // 但 @{u} 仍是上次成功 fetch 时缓存的 origin/main，rev-list 仍可解析并返回 0。
        let bad_remote = tmp.path().join("nonexistent_remote_xyz");
        let set_url = Command::new("git")
            .args([
                "-C",
                &local.to_string_lossy(),
                "remote",
                "set-url",
                "origin",
                &bad_remote.to_string_lossy(),
            ])
            .status()
            .expect("spawn git remote set-url");
        assert!(
            set_url.success(),
            "set-url must succeed to set up the fixture"
        );

        let report = update_dtcloud_at(&local, "test-remote", false).unwrap();

        match &report.status {
            UpdateStatus::Failed(_) => {} // 期望：网络/路径错误归类为 Failed
            UpdateStatus::Diverged => {
                panic!("remote 不可达应判定为 Failed，不应误判为 Diverged（rev-list HEAD..@{{u}} == 0 意味着没分叉）")
            }
            other => panic!("unexpected status: {other:?}"),
        }
        // local_before / local_after 都应反映未变化的 HEAD。
        assert_eq!(report.local_before, report.local_after);
    }

    #[test]
    fn test_pin_at_writes_lock_file_in_explicit_root() {
        let tmp = TempDir::new().unwrap();
        let remote = make_fake_remote(tmp.path(), "dtc");
        let local = tmp.path().join("dtcloud");
        clone_at(&local, &remote);

        // 通过私有 helper 显式传入 lock_root，避免依赖 cwd（测试可并行）。
        let head = read_head(&local);
        let report = pin_at_impl(&local, "dtcloud", "test-remote", &head, tmp.path()).unwrap();

        assert!(report.pinned);
        let lock_path = tmp.path().join(".dtcloud.lock");
        assert!(lock_path.exists(), "lock 应位于 {}", lock_path.display());
        let lock_content = std::fs::read_to_string(&lock_path).unwrap();
        assert!(lock_content.contains("\"commit\""));
        assert!(lock_content.contains(&head[..7]));
    }

    #[test]
    fn test_pin_at_errors_when_path_missing() {
        let tmp = TempDir::new().unwrap();
        let missing = tmp.path().join("does-not-exist");
        let result = pin_at_impl(&missing, "dtcloud", "test-remote", "HEAD", tmp.path());
        assert!(result.is_err());
    }

    #[test]
    #[serial_test::serial]
    fn test_pin_dtcloud_at_uses_cwd_for_lock() {
        let tmp = TempDir::new().unwrap();
        let remote = make_fake_remote(tmp.path(), "dtc");
        let local = tmp.path().join("dtcloud");
        clone_at(&local, &remote);

        // pin_dtcloud_at 走 cwd —— 把 cwd 切到临时目录再调用。
        // `CwdGuard` 在 scope 退出时自动恢复（即便 panic），不污染后续测试。
        let _g = CwdGuard(std::env::current_dir().unwrap());
        std::env::set_current_dir(tmp.path()).unwrap();
        let report = pin_dtcloud_at(&local, "test-remote", "HEAD").unwrap();

        assert!(report.pinned);
        assert!(tmp.path().join(".dtcloud.lock").exists());
    }

    /// `check_dtcloud_at` 是 fetch-only：不动本地 HEAD，不写 meta，报告
    /// `remote_ahead = rev-list --count HEAD..@{u}`。
    #[test]
    fn test_check_dtcloud_at_is_fetch_only() {
        let tmp = TempDir::new().unwrap();
        let remote = make_fake_remote(tmp.path(), "dtc");
        let local = tmp.path().join("dtcloud");
        clone_at(&local, &remote);

        // 推进 remote 一个 commit（与本地共同祖先之后又多 1 个）。
        add_commit(&remote, "v2");

        let before_head = read_head(&local);
        let report = check_dtcloud_at(&local, "test-remote", false).unwrap();
        let after_head = read_head(&local);

        assert_eq!(before_head, after_head, "check 不应改动本地 HEAD");
        assert_eq!(report.status, UpdateStatus::UpToDate);
        assert_eq!(report.local_before, short_sha(&before_head));
        assert_eq!(
            report.local_after, "",
            "check 不写 local_after（本地无变化）"
        );
        assert_eq!(report.remote_ahead, 1, "远端领先 1 个 commit");
        assert!(!report.pinned);
        // check 不写 meta —— 区别于 update。
        assert!(
            !local.join(".dtcloud-meta.json").exists(),
            "check 不应落盘 meta"
        );
    }

    /// `--strict` 在 check 路径应一致 fail：fetch 不可达时返回
    /// `UpdateError::Git(msg)`，让 CI 能用同一 flag 拒绝 check 失败。
    /// 反向断言：`strict=false` 路径下同样 fixture 应 warn + 返 Ok。
    #[test]
    fn test_check_dtcloud_at_strict_fetch_failure_returns_git_error() {
        let tmp = TempDir::new().unwrap();
        let remote = make_fake_remote(tmp.path(), "dtc");
        let local = tmp.path().join("dtcloud");
        clone_at(&local, &remote);

        // 把 origin 指向一个不存在的路径：fetch 会以「非 git 仓库」失败（exit 128/1）。
        let bad_remote = tmp.path().join("nonexistent_remote_xyz");
        let set_url = Command::new("git")
            .args([
                "-C",
                &local.to_string_lossy(),
                "remote",
                "set-url",
                "origin",
                &bad_remote.to_string_lossy(),
            ])
            .status()
            .expect("spawn git remote set-url");
        assert!(
            set_url.success(),
            "set-url must succeed to set up the fixture"
        );

        // strict=true → Err(UpdateError::Git(...))
        let result = check_dtcloud_at(&local, "test-remote", true);
        match result {
            Err(UpdateError::Git(msg)) => {
                assert!(msg.contains("git fetch"), "msg 应提及 fetch 失败: {msg}");
            }
            other => panic!("strict + fetch 失败应返回 UpdateError::Git，实际: {other:?}"),
        }

        // 反向：strict=false → Ok(UpToDate/0)（网络抖动降级为查询）。
        let report = check_dtcloud_at(&local, "test-remote", false).unwrap();
        assert_eq!(report.status, UpdateStatus::UpToDate);
        assert_eq!(report.remote_ahead, 0);
    }

    #[test]
    fn test_short_sha_truncates_to_seven_chars() {
        assert_eq!(short_sha("abcdef1234567890"), "abcdef1");
        assert_eq!(short_sha("abc"), "abc");
        assert_eq!(short_sha(""), "");
    }

    #[test]
    fn test_update_status_serde_roundtrip() {
        let r = UpdateStatus::Failed("boom".to_string());
        let json = serde_json::to_string(&r).unwrap();
        assert!(json.contains("failed"));
        let back: UpdateStatus = serde_json::from_str(&json).unwrap();
        assert_eq!(back, UpdateStatus::Failed("boom".to_string()));
        assert_eq!(
            serde_json::to_string(&UpdateStatus::UpToDate).unwrap(),
            "\"up_to_date\""
        );
        assert_eq!(
            serde_json::to_string(&UpdateStatus::Updated).unwrap(),
            "\"updated\""
        );
        assert_eq!(
            serde_json::to_string(&UpdateStatus::Diverged).unwrap(),
            "\"diverged\""
        );
    }

    #[test]
    fn test_meta_roundtrip_preserves_fields() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        let report = UpdateReport {
            component: "dtcloud".to_string(),
            path: root.to_path_buf(),
            source: "https://example/repo.git".to_string(),
            local_before: "aaaaaaa".to_string(),
            local_after: "bbbbbbb".to_string(),
            remote_ahead: 3,
            tags: vec!["v1.0".to_string(), "stable".to_string()],
            status: UpdateStatus::Updated,
            pinned: true,
        };
        write_meta(root, &report).unwrap();
        let back = read_meta(root).unwrap();
        assert_eq!(back.component, report.component);
        assert_eq!(back.source, report.source);
        assert_eq!(back.tags, report.tags);
        assert_eq!(back.status, report.status);
        assert_eq!(back.remote_ahead, 3);
        assert!(back.pinned);
    }

    /// 老 meta 文件（没有 `remote_ahead` 字段）应能被新代码读取（`#[serde(default)]`）。
    #[test]
    fn test_meta_backward_compat_missing_remote_ahead() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        // 手工写一个没有 remote_ahead 字段的 JSON，模拟升级前的 meta。
        let legacy = r#"{
            "component": "dtcloud",
            "path": "/tmp/legacy",
            "source": "https://example/legacy.git",
            "local_before": "1111111",
            "local_after": "2222222",
            "tags": ["legacy"],
            "status": "updated",
            "pinned": false
        }"#;
        std::fs::write(root.join(".dtcloud-meta.json"), legacy).unwrap();
        let back = read_meta(root).unwrap();
        assert_eq!(back.component, "dtcloud");
        assert_eq!(back.remote_ahead, 0, "缺失字段应默认 0");
        assert_eq!(back.tags, vec!["legacy"]);
        assert_eq!(back.status, UpdateStatus::Updated);
    }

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
            || crate::dtcloud::dtcloud_base_path()
                .join("__manifest__.py")
                .exists()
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
