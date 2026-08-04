//! PostgreSQL 检测、安装引导与数据库/用户创建。

use std::process::Command;

use super::ask_confirm;
use super::dtcloud_base_path;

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
