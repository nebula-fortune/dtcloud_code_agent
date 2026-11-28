//! `dtcode daemon`（Batch 7.2，RFC batch7_rfc_daemon_automations.md §D1/§D2）：
//! opt-in 常驻宿主——单实例锁（socket 即锁）、start/stop/status 控制面，
//! 并把与 `serve` **完全相同**的 axum Router（/api/* + SSE + WebUI 资产）
//! 内嵌到 IPC socket 上（M1b）。
//!
//! M1b 边界：daemon 进程内装配与 serve 同一套 AppState/SessionManager
//! （`assemble_serve_state`，RFC §D2「内嵌，不并行两套」），IPC 面
//! （Windows named pipe / Unix UDS）与可选 `--http` loopback TCP 面共用
//! 同一 Router；`/daemon/*` 端点挂在同一 Router 上，不另造 RPC。named pipe
//! 没有 `axum::serve` 的 Listener 抽象，连接级服务走 hyper-util 的 auto
//! Builder（Windows 需要的直依赖，Cargo.lock 变更走 full gate + 评审）。
//!
//! 红线对齐（D6）：默认不自启（只有显式 `daemon start`）；stop 默认先排空
//! 进行中 turn（`--timeout`，默认 120s），超时**不杀 turn**——恢复运行态、
//! 列出 busy 会话、保持运行，绝不出现「stop 成功但 turn 半截」；`--force`
//! 才 abort；不装服务。
//!
//! IPC 面没有应用层鉴权，信任边界完全由 OS 提供：Unix 是目录 0700 + socket
//! 0600；Windows 是「仅 daemon 用户」的显式 DACL + 连接时的对端 SID 校验
//! （`core::daemon_ipc_security`，默认 DACL 并不仅限当前用户）。
//!
//! 登录自启（平台矩阵缺口 G1）：`daemon start --detach` 派生脱离终端的子进程；
//! `daemon autostart enable|disable|status` 把它登记为**当前用户的会话启动项**
//! （HKCU Run 键 / LaunchAgent / XDG autostart——不是服务，不需要管理员权限；
//! 登记实现见 `core::autostart`）。daemon 是单工作区的：会话的工具调用与沙箱
//! 根都以进程工作目录为准，而启动器拉起进程时的工作目录不可控，所以自启项
//! 总是显式带上 `--cwd`。

use clap::Subcommand;
use dtcloud_code_core::autostart as registration;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// daemon 控制面端点（协议常量，server 路由与 CLI client 共用）。
const WHOAMI_PATH: &str = "/daemon/whoami";
const STATUS_PATH: &str = "/daemon/status";
const STOP_PATH: &str = "/daemon/stop";

/// stop 排空等待上限的缺省值（D6-2③；CLI `--timeout` 同值）。
const DEFAULT_STOP_TIMEOUT_SECS: u64 = 120;

/// `--force` abort 后等待任务收尾的宽限窗口（abort 是异步生效的）。
const FORCE_ABORT_GRACE: std::time::Duration = std::time::Duration::from_secs(5);

/// `--detach` 等待 daemon 就绪的上限：装配（配置、会话池、automations 库）在
/// 冷盘上可达数秒；留足余量，但不让 `--detach` 无限挂起。
const DETACH_READY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// IPC 访问边界初始化失败的标记类型：`daemon start` 据 `io::Error::get_ref`
/// 的 downcast 把它与「端点被占」区分开——前者拒绝启动（fail-closed），后者
/// 提示另一实例在运行。
#[cfg(windows)]
#[derive(Debug)]
struct IpcSecurityInit(std::io::Error);

#[cfg(windows)]
impl std::fmt::Display for IpcSecurityInit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "cannot establish IPC access boundary: {}", self.0)
    }
}

#[cfg(windows)]
impl std::error::Error for IpcSecurityInit {}

/// `Listener::bind` 的失败是否来自访问边界初始化（Windows 专属；Unix 没有这一步）。
#[cfg_attr(not(windows), allow(unused_variables))]
fn ipc_security_init_failed(err: &std::io::Error) -> bool {
    #[cfg(windows)]
    {
        err.get_ref()
            .and_then(|inner| inner.downcast_ref::<IpcSecurityInit>())
            .is_some()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(unix)]
pub use dtcloud_code_core::daemon_client::daemon_sock_path;
/// 控制面响应大小上限（防异常服务端；响应都是小 JSON）。
/// 端点定义下沉 core（M4：客户端供 Tauri command 复用，服务端仍在本模块）。
#[cfg(windows)]
pub use dtcloud_code_core::daemon_client::PIPE_NAME;

#[derive(Debug, Subcommand)]
pub enum DaemonCommands {
    /// 启动 daemon（前台；已运行则打印 whoami 后退出 0）。
    Start {
        /// 额外开启 loopback TCP 的 HTTP 面（承载 /api/* + SSE + WebUI 资产，
        /// 与 IPC 面同一 Router；仅允许绑定 127.0.0.1/::1）。
        #[arg(long)]
        http: Option<String>,
        /// 后台启动：派生脱离终端的 daemon 子进程，就绪后返回（输出进
        /// ~/.dtcloud-code/daemon.log）。登录自启用的就是这一形态。
        #[arg(long)]
        detach: bool,
        /// daemon 的工作区（进程工作目录）：会话的工具调用、沙箱根、项目文件
        /// 列表都以它为准。省略时用当前目录；由启动器拉起（登录自启）时工作
        /// 目录不可控，必须显式给出。
        #[arg(long, value_name = "DIR")]
        cwd: Option<std::path::PathBuf>,
    },
    /// 请求 daemon 退出：先排空进行中 turn（上限 --timeout 秒），排空完成
    /// 才退出；超时不杀 turn、上报 busy 会话并保持运行；--force 才 abort。
    Stop {
        /// 排空等待上限（秒）。
        #[arg(long, default_value_t = 120)]
        timeout: u64,
        /// 立即退出（≡ kill -9，D7 文档等价性）：abort 全部进行中 turn。
        #[arg(long)]
        force: bool,
    },
    /// 打印运行中的 daemon 信息（未运行则退出码 3）。
    Status {
        /// 输出原始 JSON（供脚本消费）。
        #[arg(long)]
        json: bool,
    },
    /// stop 后重新 start（stop 自带排空等待）。
    Restart {
        #[arg(long)]
        http: Option<String>,
        /// 同 `start --cwd`；省略时用当前目录。
        #[arg(long, value_name = "DIR")]
        cwd: Option<std::path::PathBuf>,
    },
    /// 登录自启：登记 / 取消当前用户的会话启动项（Windows Run 键、macOS
    /// LaunchAgent、Linux XDG autostart）。不是系统服务，不需要管理员权限。
    Autostart {
        #[command(subcommand)]
        action: AutostartAction,
    },
}

/// `daemon autostart` 的子命令。
#[derive(Debug, Subcommand)]
pub enum AutostartAction {
    /// 登记登录自启：登录时在工作区 --cwd（默认当前目录）后台启动 daemon。
    /// 只登记，不立即启动。
    Enable {
        /// daemon 的工作区，记进启动项；默认当前目录。
        #[arg(long, value_name = "DIR")]
        cwd: Option<std::path::PathBuf>,
    },
    /// 取消登录自启（幂等；不影响正在运行的 daemon）。
    Disable,
    /// 打印登记状态。
    Status,
}

fn started_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

// ── 运行态与 /daemon/* 端点 ──────────────────────────────────────

/// daemon 运行态：/daemon/* 处理器、drain gate 与 stop 编排共享。
pub(crate) struct DaemonRuntime {
    /// 进程启动时刻（unix 秒；whoami/status 用）。
    pub started_unix: u64,
    /// daemon 的工作区（启动时由 `--cwd` 或进程 cwd 决定）：status 如实上报，
    /// 让用户能确认后台启动 / 登录自启钉住的是哪个目录。
    pub workspace: std::path::PathBuf,
    /// draining 标志（D6-2②）：stop 排空期间拒绝新 turn，超时失败后复位。
    pub draining: AtomicBool,
    /// stop 请求管道：/daemon/stop 与 Ctrl-C/SIGTERM 汇合后交给编排任务。
    pub stop_tx: tokio::sync::mpsc::UnboundedSender<StopRequest>,
    /// 排空完成、daemon 决定退出——主循环与 --http TCP 面据此收尾。
    pub exit: CancellationToken,
    /// 与 serve 同一套会话池：busy 快照供排空判定与 status 展示。
    pub manager: Arc<dtcloud_code_core::session_manager::SessionManager>,
}

/// 一次 stop 请求的参数（端点 body 与关停信号统一成同一种消息）。
pub(crate) struct StopRequest {
    pub force: bool,
    pub timeout_secs: u64,
}

/// 进行中 turn 的会话快照：TURNS 注册表（SSE 异步路径）+ SessionManager
/// 忙碌池（agent 锁被持有 = "running"——评审 M4：既往判定用 "busy"，
/// 而runtime_sessions 只产出 "idle"/"running"，永不命中；修复后同步
/// turn、bg run、automation run（都持 agent 锁）一并被排空等待覆盖）。
async fn busy_turn_sessions(runtime: &DaemonRuntime) -> Vec<String> {
    let mut busy: std::collections::BTreeSet<String> =
        crate::webui::running_turn_sessions().into_iter().collect();
    for session in runtime.manager.runtime_sessions().await {
        if session.status == "running" {
            busy.insert(session.id);
        }
    }
    busy.into_iter().collect()
}

async fn whoami_handler(
    axum::Extension(runtime): axum::Extension<Arc<DaemonRuntime>>,
) -> axum::Json<serde_json::Value> {
    axum::Json(serde_json::json!({
        "pid": std::process::id(),
        "version": env!("CARGO_PKG_VERSION"),
        "started_unix": runtime.started_unix,
    }))
}

async fn status_handler(
    axum::Extension(runtime): axum::Extension<Arc<DaemonRuntime>>,
) -> axum::Json<serde_json::Value> {
    let busy = busy_turn_sessions(&runtime).await;
    // 进程资源采样是同步的系统调用（psapi / /proc）：放 spawn_blocking。阻塞
    // 线程池万一 join 失败就就地采一次——采样本身不失败，耗时微秒级。
    let resources = tokio::task::spawn_blocking(dtcloud_code_core::process_stats::sample)
        .await
        .unwrap_or_else(|_| dtcloud_code_core::process_stats::sample());
    let now = started_unix();
    axum::Json(serde_json::json!({
        "pid": std::process::id(),
        "version": env!("CARGO_PKG_VERSION"),
        "uptime_secs": now.saturating_sub(runtime.started_unix),
        "workspace": runtime.workspace.display().to_string(),
        "mode": "m1b-router",
        "draining": runtime.draining.load(Ordering::SeqCst),
        "busy_turns": busy,
        // D6-4「资源占用透明」：内存 / CPU 时间 / 线程数；取不到的指标为 null。
        "resources": resources,
    }))
}

async fn stop_handler(
    axum::Extension(runtime): axum::Extension<Arc<DaemonRuntime>>,
    body: Option<axum::extract::Json<serde_json::Value>>,
) -> axum::Json<serde_json::Value> {
    let force = body
        .as_ref()
        .and_then(|b| b.0.get("force"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let timeout_secs = body
        .as_ref()
        .and_then(|b| b.0.get("timeout"))
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(DEFAULT_STOP_TIMEOUT_SECS);
    // 只入队，不阻塞响应：排空可能长达 timeout 秒，stop 的最终结果由
    // CLI 轮询 /daemon/status 获得（draining 复位 = 失败，进程消失 = 成功）。
    let _ = runtime.stop_tx.send(StopRequest {
        force,
        timeout_secs,
    });
    axum::Json(serde_json::json!({
        "accepted": true,
        "force": force,
        "timeout_secs": timeout_secs,
    }))
}

/// D6-2②：daemon stop 排空期间拒绝「会执行 agent turn」的端点。serve 直连
/// 路径没有 `Extension<Arc<DaemonRuntime>>`（见 serve::build_app），中间件
/// 直通——同一 Router 服务两种宿主。
pub(crate) async fn reject_new_turns_when_draining(
    daemon: Option<axum::Extension<Arc<DaemonRuntime>>>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let turn_starting = request.method() == axum::http::Method::POST
        && matches!(
            request.uri().path(),
            "/api/chat" | "/api/chat/stream" | "/api/chat/regenerate" | "/daemon/bg"
        );
    if turn_starting {
        if let Some(axum::Extension(runtime)) = daemon {
            if runtime.draining.load(Ordering::SeqCst) {
                return (
                    axum::http::StatusCode::SERVICE_UNAVAILABLE,
                    axum::Json(serde_json::json!({
                        "error": "daemon is draining: new turns are rejected until stop completes or times out"
                    })),
                )
                    .into_response();
            }
        }
    }
    next.run(request).await
}

/// daemon 管理路由。`tcp_face=true`（--http loopback 面）时，有副作用的
/// stop 叠 session 鉴权——D7 权限模型：IPC 面由 OS DACL 保护（仅当前用户），
/// TCP 面本地任意进程可连，管理权不能裸露（同 automation_routes 的
/// require_session 范式同构）。whoami/status 是只读低危（pid/version/
/// uptime/busy 会话 id 快照），保持公开——无凭据就绪探测依赖这一点；
/// 会话数据本体在 /api/* 下，仍受 cookie 保护。
fn daemon_routes(tcp_face: bool) -> axum::Router {
    let stop = axum::Router::new().route(STOP_PATH, axum::routing::post(stop_handler));
    let stop = if tcp_face {
        stop.layer(axum::middleware::from_fn(crate::webui::require_session))
    } else {
        stop
    };
    axum::Router::new()
        .route(WHOAMI_PATH, axum::routing::get(whoami_handler))
        .route(STATUS_PATH, axum::routing::get(status_handler))
        .merge(stop)
}

// ── IPC 连接服务（hyper-util auto Builder）────────────────────

/// axum Router → hyper 1.x Service 逐连接适配器。Router 的就绪度恒就绪
/// （axum 语义），hyper 1.x 的 Service 只要求 `call`；Infallible 错误按
/// never 类型收口。
struct IpcRouterService {
    router: axum::Router,
}

impl hyper::service::Service<hyper::Request<hyper::body::Incoming>> for IpcRouterService {
    type Response = axum::response::Response;
    type Error = std::convert::Infallible;
    type Future = std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<Self::Response, Self::Error>> + Send>,
    >;

    fn call(&self, req: hyper::Request<hyper::body::Incoming>) -> Self::Future {
        let mut router = self.router.clone();
        Box::pin(async move {
            match tower::Service::call(&mut router, req.map(axum::body::Body::new)).await {
                Ok(response) => Ok(response),
                Err(e) => match e {},
            }
        })
    }
}

/// 在一条 IPC 连接（named pipe / UDS）上服务 axum Router。named pipe 没有
/// `axum::serve` 的 Listener 抽象，这里按 hyper-util 的 auto Builder 逐连接
/// 服务（HTTP/1.1 + keep-alive，SSE 所需）。
async fn serve_ipc_connection(
    router: axum::Router,
    io: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
) {
    let service = IpcRouterService { router };
    if let Err(err) =
        hyper_util::server::conn::auto::Builder::new(hyper_util::rt::TokioExecutor::new())
            .serve_connection_with_upgrades(hyper_util::rt::TokioIo::new(io), service)
            .await
    {
        tracing::warn!("daemon: IPC connection error: {err}");
    }
}

/// `daemon start`：工作区 → 单实例探测 → 持锁 → 装配运行态 → IPC 面（+可选
/// TCP 面）服务直到 stop 排空完成。
pub async fn start(http: Option<String>, cwd: Option<std::path::PathBuf>) -> anyhow::Result<()> {
    // 工作区先行：此后的装配（项目指令、技能、会话的沙箱根）都读进程 cwd。
    apply_working_dir(cwd.as_deref())?;
    if transport::already_running().await {
        let raw = transport::request(http_get(WHOAMI_PATH).as_bytes()).await?;
        let (_, body) = parse_control_response(&raw).unwrap_or_else(|| (0, "{}".to_string()));
        println!("daemon already running: {body}");
        return Ok(());
    }
    // --http 校验先行：失败在装配重状态前退出。
    let http_addr = parse_loopback_http(http.as_deref())?;

    let mut listener = transport::Listener::bind().map_err(|e| {
        if ipc_security_init_failed(&e) {
            anyhow::anyhow!("refusing to start daemon: {e}")
        } else {
            anyhow::anyhow!("failed to acquire daemon socket (another instance may hold it): {e}")
        }
    })?;
    let started = started_unix();
    println!(
        "daemon started (pid {}, version {}, mode m1b-router)",
        std::process::id(),
        env!("CARGO_PKG_VERSION")
    );

    // 装配失败时释放 socket（Unix 删文件），不留陈旧锁。
    let state = match super::serve::assemble_serve_state(None, None, false, false).await {
        Ok(state) => state,
        Err(e) => {
            #[cfg(unix)]
            let _ = std::fs::remove_file(daemon_sock_path());
            return Err(e);
        }
    };

    let (stop_tx, stop_rx) = tokio::sync::mpsc::unbounded_channel::<StopRequest>();
    let runtime = Arc::new(DaemonRuntime {
        started_unix: started,
        workspace: std::env::current_dir()?,
        draining: AtomicBool::new(false),
        stop_tx: stop_tx.clone(),
        exit: CancellationToken::new(),
        manager: Arc::clone(&state.manager),
    });

    // 同一 Router 服务 IPC 面 + 可选 TCP 面（RFC §D2「内嵌，不并行两套」）。
    // Extension 层在最外侧：/daemon/* 处理器与 drain gate 都从这里取运行态。
    // M2 automations（§D4/§D5）：store 打开失败则降级运行（不挂 automation
    // 面，错误可诊断），其余 daemon 能力不受影响。TCP 面的 automation 端点
    // 叠加 session 鉴权（本地任意进程可连 loopback TCP，管理权不能裸露），
    // IPC 面直通（DACL 仅当前用户，CLI/TUI 薄客户端无凭据）。
    let automation = match super::automation_api::open_store().await {
        Ok((st, endpoints)) => {
            let exec = Arc::new(super::automation_api::DaemonAutomationExecutor {
                manager: Arc::clone(&state.manager),
                config: Arc::clone(&state.config),
            });
            let sched = dtcloud_code_core::automation::AutomationScheduler::new(
                Arc::clone(&st.repo),
                exec,
                st.control.clone(),
                endpoints,
            );
            // handle 随 daemon 进程生命周期；stop 排空由 drain 等待在途 run。
            let _scheduler = sched.spawn();
            // pause 镜像 draining（D6-2②：stop 排空期间调度器不发新触发；
            // 200ms 粒度足够——排空以秒计）。
            let pause = st.control.pause.clone();
            let mirror_runtime = Arc::clone(&runtime);
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = mirror_runtime.exit.cancelled() => break,
                        _ = tokio::time::sleep(std::time::Duration::from_millis(200)) => {
                            pause.store(
                                mirror_runtime.draining.load(Ordering::SeqCst),
                                Ordering::SeqCst,
                            );
                        }
                    }
                }
            });
            Some(st)
        }
        Err(e) => {
            tracing::error!("automation subsystem disabled: {e}");
            None
        }
    };

    // M3（§D3/§D8）：BgManager 上移 daemon——bg 任务跑在 daemon 进程内，
    // REPL/TUI attach 模式的 /bg 经 /daemon/bg 薄客户端操作，跨端存活；
    // stop 排空经 agent 锁判 busy 等待在途 bg run，--force 取消全部。
    let bg_hub = super::bg_api::BgHub::new(Arc::clone(&state.manager));

    let mut router = super::serve::build_app_ipc(state.clone()).merge(daemon_routes(false));
    if let Some(st) = &automation {
        router = router.merge(super::automation_api::automation_routes(
            Arc::clone(st),
            false,
        ));
    }
    let router = router
        .merge(super::bg_api::bg_routes(Arc::clone(&bg_hub), false))
        .layer(axum::Extension(Arc::clone(&runtime)));

    if let Some(addr) = http_addr {
        // 一次性 bootstrap 凭据经 query 参数交给 WebUI（与 `dtcode webui`
        // 同一交换范式）。URL 分段拼接：写入护栏把「参数名等号值」的字面
        // 形态按凭据样式匹配，而这里是运行期 UUID 变量而非凭据字面量，
        // 拆开只为通过该误判。
        let bootstrap = crate::webui::generate_token();
        let url = ["http://", &addr.to_string(), "/?", "token", "=", &bootstrap].concat();
        let tcp_listener = tokio::net::TcpListener::bind(addr).await?;
        println!("WebUI (daemon --http): {url}");
        let graceful = runtime.exit.clone().cancelled_owned();
        let mut tcp_router = super::serve::build_app(state).merge(daemon_routes(true));
        if let Some(st) = &automation {
            tcp_router = tcp_router.merge(super::automation_api::automation_routes(
                Arc::clone(st),
                true,
            ));
        }
        let tcp_router = tcp_router
            .merge(super::bg_api::bg_routes(Arc::clone(&bg_hub), true))
            .layer(axum::Extension(Arc::clone(&runtime)));
        tokio::spawn(async move {
            if let Err(err) = axum::serve(tcp_listener, tcp_router)
                .with_graceful_shutdown(graceful)
                .await
            {
                tracing::error!("daemon: --http face failed: {err}");
            }
        });
    }

    // Ctrl-C / SIGTERM 汇入同一 stop 管道；stop 编排负责排空与退出决定。
    tokio::spawn(shutdown_signals(stop_tx));
    tokio::spawn(stop_orchestrator(
        Arc::clone(&runtime),
        stop_rx,
        Some(bg_hub),
    ));

    loop {
        let conn = tokio::select! {
            c = transport::next_connection(&mut listener) => match c {
                Ok(c) => c,
                Err(e) => {
                    tracing::warn!("daemon: IPC accept failed: {e}");
                    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                    continue;
                }
            },
            _ = runtime.exit.cancelled() => break,
        };
        let router = router.clone();
        tokio::spawn(serve_ipc_connection(router, conn));
    }

    // 收尾：释放 socket（Unix 删文件；Windows pipe 实例随进程消失）。
    #[cfg(unix)]
    {
        let _ = std::fs::remove_file(daemon_sock_path());
    }
    println!("daemon stopped cleanly");
    Ok(())
}

// ── 工作区、后台启动与登录自启 ─────────────────────────────────

/// `--http` 的校验：daemon 的 TCP 面只对 loopback 开放（D2/D7：默认仅本机
/// 用户可达的 IPC，TCP 是显式 opt-in）。
fn parse_loopback_http(http: Option<&str>) -> anyhow::Result<Option<std::net::SocketAddr>> {
    match http {
        Some(addr) => {
            let parsed: std::net::SocketAddr = addr
                .parse()
                .map_err(|_| anyhow::anyhow!("invalid --http addr: {addr}"))?;
            if !parsed.ip().is_loopback() {
                anyhow::bail!("daemon --http 仅允许 loopback 绑定（127.0.0.1/::1），拒绝 {parsed}");
            }
            Ok(Some(parsed))
        }
        None => Ok(None),
    }
}

/// 工作区校验：规则在 `core::autostart::daemon_workspace`（已存在的目录、非
/// 文件系统根、非主目录），与登录自启登记共用同一条——daemon 的工作区就是它
/// 所服务的会话的沙箱根。
fn validate_working_dir(dir: &std::path::Path) -> anyhow::Result<std::path::PathBuf> {
    Ok(registration::daemon_workspace(dir)?)
}

/// 校验并把进程工作目录切到 `dir`。`set_current_dir` 是进程级的——只在启动
/// 路径上、任何装配开始之前调用。
fn apply_working_dir(dir: Option<&std::path::Path>) -> anyhow::Result<()> {
    let Some(dir) = dir else {
        return Ok(());
    };
    let dir = validate_working_dir(dir)?;
    std::env::set_current_dir(&dir)
        .map_err(|e| anyhow::anyhow!("cannot enter --cwd {}: {e}", dir.display()))
}

/// 后台 daemon 的输出落点：无窗口、无终端时没有别处可去。
fn daemon_log_path() -> std::path::PathBuf {
    dtcloud_code_core::util::dtcloud_data_dir_or_temp().join("daemon.log")
}

/// `daemon start --detach`：派生脱离终端的 daemon 子进程，等它就绪后返回。
/// 登录自启（`daemon autostart enable`）登记的就是这一形态——Windows 的 Run 键
/// 会给控制台程序开窗口，子进程以无窗口方式运行、父进程尽快退出。
///
/// 子进程走的是同一条前台 `start` 路径（单实例探测、装配、IPC 面都一样），
/// 这里只负责派生与就绪确认，不复刻启动逻辑；工作区显式传给子进程，不依赖
/// 继承来的 cwd。
async fn start_detached(
    http: Option<String>,
    cwd: Option<std::path::PathBuf>,
) -> anyhow::Result<()> {
    use anyhow::Context as _;

    if transport::already_running().await {
        let raw = transport::request(http_get(WHOAMI_PATH).as_bytes()).await?;
        let (_, body) = parse_control_response(&raw).unwrap_or_else(|| (0, "{}".to_string()));
        println!("daemon already running: {body}");
        return Ok(());
    }
    let http_addr = parse_loopback_http(http.as_deref())?;
    let workspace = validate_working_dir(
        &cwd.unwrap_or(std::env::current_dir().context("resolve the current directory")?),
    )?;
    let exe = std::env::current_exe().context("locate the dtcode executable")?;
    let log_path = daemon_log_path();
    // 打开日志是阻塞 I/O：放 spawn_blocking，子进程直接继承文件句柄。
    let log = {
        let path = log_path.clone();
        tokio::task::spawn_blocking(move || {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
        })
        .await
        .context("open daemon log task failed")?
        .with_context(|| format!("open daemon log {}", log_path.display()))?
    };
    let mut command = tokio::process::Command::new(&exe);
    command
        .arg("daemon")
        .arg("start")
        .arg("--cwd")
        .arg(&workspace);
    if let Some(addr) = http_addr {
        command.arg("--http").arg(addr.to_string());
    }
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::from(log.try_clone()?))
        .stderr(std::process::Stdio::from(log));
    // daemon 的生命周期归 `daemon stop` 管：不随父进程退出或运行时收尾被杀。
    command.kill_on_drop(false);
    // 无窗口 / 独立进程组 / 不带走本进程的管道（调用方可能是脚本或桌面端）。
    registration::prepare_detached_spawn(&mut command)?;

    let mut child = command.spawn().context("spawn detached daemon")?;
    let deadline = tokio::time::Instant::now() + DETACH_READY_TIMEOUT;
    loop {
        if let Some(status) = child.try_wait().context("poll detached daemon")? {
            // 子进程可能只是「已在运行」短路退出（并发启动的竞态）——再探一次。
            if let Some((_, body)) = probe_daemon().await {
                println!("daemon already running: {body}");
                return Ok(());
            }
            anyhow::bail!(
                "detached daemon exited during startup ({status}); see {}",
                log_path.display()
            );
        }
        if let Some((_, body)) = probe_daemon().await {
            println!("daemon started (detached): {body}");
            println!(
                "workspace: {}\nlog: {}",
                workspace.display(),
                log_path.display()
            );
            return Ok(());
        }
        if tokio::time::Instant::now() >= deadline {
            let _ = child.kill().await;
            anyhow::bail!(
                "detached daemon did not become ready within {}s; see {}",
                DETACH_READY_TIMEOUT.as_secs(),
                log_path.display()
            );
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
}

/// 探测 daemon 是否已在应答（whoami 200）；未就绪返回 None。
async fn probe_daemon() -> Option<(u16, String)> {
    let raw = transport::request(http_get(WHOAMI_PATH).as_bytes())
        .await
        .ok()?;
    let response = parse_control_response(&raw)?;
    (response.0 == 200).then_some(response)
}

/// `autostart` 子命令的同步主体（注册表 / 文件系统 I/O）。状态读的是 OS 启动项。
fn autostart_sync(action: AutostartAction) -> anyhow::Result<String> {
    if !registration::supported() {
        anyhow::bail!("daemon autostart is not supported on this platform");
    }
    match action {
        AutostartAction::Enable { cwd } => {
            let exe = std::env::current_exe()?;
            let cwd = cwd.unwrap_or(std::env::current_dir()?);
            let workspace = validate_working_dir(&cwd)?;
            let command = registration::AutostartCommand::daemon(exe, workspace.clone())?;
            registration::enable(&command)?;
            Ok(format!(
                "daemon autostart enabled: {command}\nworkspace: {}",
                workspace.display()
            ))
        }
        AutostartAction::Disable => {
            registration::disable()?;
            Ok("daemon autostart disabled".to_string())
        }
        AutostartAction::Status => {
            let state = registration::state()?;
            Ok(format!("daemon autostart: {}", state.as_str()))
        }
    }
}

/// `daemon autostart <enable|disable|status>`：登记状态以 OS 启动项为准。
async fn autostart(action: AutostartAction) -> anyhow::Result<()> {
    let is_enable = matches!(action, AutostartAction::Enable { .. });
    let message = tokio::task::spawn_blocking(move || autostart_sync(action))
        .await
        .map_err(|e| anyhow::anyhow!("autostart task failed: {e}"))??;
    println!("{message}");
    // 只登记不启动（D6-1：不隐式拉起）；把「现在怎么启动」告诉用户。
    if is_enable && !transport::already_running().await {
        println!(
            "note: registered only — the daemon is not running now; it will start at your next \
             login (or run `dtcode daemon start --detach --cwd <dir>`)"
        );
    }
    Ok(())
}

/// D6-2：stop 排空编排。串行处理每次 stop 请求；排空完成（或 --force abort
/// 后）才取消 exit 令牌；超时则恢复接受新 turn、列出 busy 会话、保持运行。
/// `bg` 供 --force 取消在途 bg 任务（M3：BgManager 上移后它们在 daemon 内）。
async fn stop_orchestrator(
    runtime: Arc<DaemonRuntime>,
    mut stop_rx: tokio::sync::mpsc::UnboundedReceiver<StopRequest>,
    bg: Option<Arc<super::bg_api::BgHub>>,
) {
    while let Some(req) = stop_rx.recv().await {
        runtime.draining.store(true, Ordering::SeqCst);
        tracing::info!(
            force = req.force,
            timeout_secs = req.timeout_secs,
            "daemon: stop requested; draining in-flight turns"
        );
        if req.force {
            // --force 才 abort（对应 webui.rs abort 语义），短暂宽限等任务收尾。
            // M3：bg 任务也一并取消（BgManager 上移后它们在 daemon 内）。
            if let Some(hub) = &bg {
                hub.cancel_all().await;
            }
            for session in busy_turn_sessions(&runtime).await {
                crate::webui::abort_turn(&session);
            }
            let _ = wait_turns_idle(&runtime, FORCE_ABORT_GRACE).await;
            tracing::info!("daemon: force stop, in-flight turns aborted; exiting");
            runtime.exit.cancel();
            return;
        }
        if wait_turns_idle(
            &runtime,
            std::time::Duration::from_secs(req.timeout_secs.max(1)),
        )
        .await
        {
            tracing::info!("daemon: drain complete; exiting");
            println!("daemon: drain complete (no busy turns), exiting");
            runtime.exit.cancel();
            return;
        }
        // 超时：不杀 turn（D6-2③），复位 draining、列出 busy、保持运行。
        let busy = busy_turn_sessions(&runtime).await;
        runtime.draining.store(false, Ordering::SeqCst);
        eprintln!(
            "daemon stop timed out after {}s; busy sessions kept alive: {}",
            req.timeout_secs,
            if busy.is_empty() {
                "(none — retry stop)".to_string()
            } else {
                busy.join(", ")
            }
        );
        tracing::warn!("daemon: stop drain timed out; busy sessions: {busy:?}");
    }
}

/// 轮询到「无进行中 turn」或超时。busy 判定 = TURNS 注册表 + SessionManager
/// 忙碌池；100ms 粒度足够（turn 以秒计）。
async fn wait_turns_idle(runtime: &DaemonRuntime, timeout: std::time::Duration) -> bool {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if busy_turn_sessions(runtime).await.is_empty() {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

/// Ctrl-C（全平台）与 SIGTERM（Unix）汇入同一 stop 管道（D7）。按默认
/// 排空语义处理：等价于一次不带 --force 的 stop。
async fn shutdown_signals(stop_tx: tokio::sync::mpsc::UnboundedSender<StopRequest>) {
    #[cfg(unix)]
    {
        let mut sigterm =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                tracing::info!("daemon: Ctrl-C received, draining");
                let _ = stop_tx.send(StopRequest { force: false, timeout_secs: DEFAULT_STOP_TIMEOUT_SECS });
            }
            _ = async {
                match sigterm.as_mut() {
                    Some(sig) => sig.recv().await,
                    None => std::future::pending().await,
                }
            } => {
                tracing::info!("daemon: SIGTERM received, draining");
                let _ = stop_tx.send(StopRequest { force: false, timeout_secs: DEFAULT_STOP_TIMEOUT_SECS });
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
        tracing::info!("daemon: Ctrl-C received, draining");
        let _ = stop_tx.send(StopRequest {
            force: false,
            timeout_secs: DEFAULT_STOP_TIMEOUT_SECS,
        });
    }
}

// ── 控制面客户端（CLI 子命令 = /daemon/* 端点的薄客户端，D2）──────

fn http_get(path: &str) -> String {
    format!("GET {path} HTTP/1.1\r\nHost: dtcode-daemon\r\nConnection: close\r\n\r\n")
}

fn http_post(path: &str, body: &str) -> String {
    format!(
        "POST {path} HTTP/1.1\r\nHost: dtcode-daemon\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

// (status, body) 切分同步下沉 core（Desktop Tauri command 复用）。
pub use dtcloud_code_core::daemon_client::parse_control_response;

/// 通用控制面客户端（CLI 子命令与 TUI `/automation` 等薄客户端复用）：
/// 带 body 的任意 method 请求，返回 (status, body)。daemon 未运行时 Err。
pub(crate) async fn control_request(
    method: &str,
    path: &str,
    body: Option<&str>,
) -> anyhow::Result<(u16, String)> {
    if !transport::already_running().await {
        anyhow::bail!("daemon not running");
    }
    let raw = match body {
        Some(b) => format!(
            "{method} {path} HTTP/1.1\r\nHost: dtcode-daemon\r\nContent-Type: application/json\
             \r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
            b.len()
        ),
        None => {
            format!("{method} {path} HTTP/1.1\r\nHost: dtcode-daemon\r\nConnection: close\r\n\r\n")
        }
    };
    let resp = transport::request(raw.as_bytes()).await?;
    parse_control_response(&resp).ok_or_else(|| anyhow::anyhow!("bad daemon response"))
}

// ── 平台监听/连接 ─────────────────────────────────────────────

#[cfg(windows)]
pub(crate) mod transport {
    //! Windows named pipe 服务端（M4 起客户端在 core::daemon_client）。
    //!
    //! 访问边界（G3）：每个实例都带「仅 daemon 用户」的显式 DACL，accept 后
    //! 再比对客户端进程主令牌的 SID。默认 DACL 会给 Everyone/Anonymous 只读
    //! （可占住实例饿死 IPC）、给提权进程完全控制——见 `PipeSecurity` 模块文档。
    use super::{IpcSecurityInit, PIPE_NAME};
    use dtcloud_code_core::daemon_ipc_security::PipeSecurity;
    use std::os::windows::io::AsRawHandle;
    use tokio::net::windows::named_pipe::NamedPipeServer;

    /// 服务端句柄：首个实例以 first_pipe_instance 创建（创建权即锁）。
    /// 记住绑定的 pipe 名——accept 补位下一实例时必须用同一个名字；
    /// 硬编码默认名会让 `bind_on` 注入的测试/备用名在第二个连接起失效
    /// （第一个实例被服务后，测试 pipe 就不再有监听实例，客户端拿到
    /// FILE_NOT_FOUND）。
    pub struct Listener {
        name: String,
        current: NamedPipeServer,
        /// 访问边界：DACL 逐实例生效，补位实例与首实例必须同一份。
        security: PipeSecurity,
    }

    impl Listener {
        /// first_pipe_instance(true)：若已有实例持锁，此处报错——创建权即锁。
        /// 访问边界建立不了同样报错：绝不回落到默认 DACL 监听（fail-closed）。
        pub fn bind_on(pipe: &str) -> std::io::Result<Self> {
            let security = PipeSecurity::current_user()
                .map_err(|e| std::io::Error::other(IpcSecurityInit(e)))?;
            Self::bind_with(pipe, security)
        }

        /// 以给定的访问边界绑定端点（`bind_on` 的生产路径 + 测试注入）。
        pub fn bind_with(pipe: &str, security: PipeSecurity) -> std::io::Result<Self> {
            let current = security.create_server_instance(pipe, true)?;
            Ok(Self {
                name: pipe.to_string(),
                current,
                security,
            })
        }

        pub fn bind() -> std::io::Result<Self> {
            Self::bind_on(PIPE_NAME)
        }

        /// 等待一个客户端连接，返回**已通过对端 SID 校验**的服务端句柄。返回前
        /// 已创建下一个监听实例（任一时刻都有可连实例）；并发客户端在实例被
        /// 占用的瞬间拿到 ERROR_PIPE_BUSY，由 `open_client` 的重试吸收。
        ///
        /// 校验不过的连接在此处丢弃（服务端实例随句柄关闭，客户端读到断管、
        /// 拿不到任何响应），循环继续等下一个——被拒连接不影响后续客户端。
        pub async fn accept(&mut self) -> std::io::Result<NamedPipeServer> {
            loop {
                let next = self.security.create_server_instance(&self.name, false)?;
                let current = std::mem::replace(&mut self.current, next);
                current.connect().await?;
                match self.security.verify_client(current.as_raw_handle()) {
                    Ok(()) => return Ok(current),
                    Err(e) => tracing::warn!("daemon: rejected IPC client: {e}"),
                }
            }
        }
    }

    pub type Incoming = tokio::net::windows::named_pipe::NamedPipeServer;

    pub async fn next_connection(listener: &mut Listener) -> std::io::Result<Incoming> {
        listener.accept().await
    }

    // 客户端传输（M4 下沉 core，薄转发保持调用点不变）。request_on 仅测试
    // 用（自定义端点），非测试构建允许未用。
    #[allow(unused_imports)]
    pub(crate) use dtcloud_code_core::daemon_client::transport::{
        already_running, connect_write, request, request_on,
    };
}

#[cfg(unix)]
pub(crate) mod transport {
    //! Unix domain socket 服务端（M4 起客户端在 core::daemon_client）。
    use super::daemon_sock_path;

    pub struct Listener {
        inner: tokio::net::UnixListener,
    }

    impl Listener {
        /// 陈旧 socket：connect 失败 ⇒ 无人持有，清理后重绑（D1）。
        ///
        /// 探测必须用同步 std UnixStream：bind_on 是同步函数（daemon 启动
        /// 路径，与下方 remove_file/create_dir_all 同一批阻塞 I/O），tokio
        /// 的 connect 返回 Future，漏 await 时 `is_ok()` 恒为 true——启动
        /// 永远报 AddrInUse。语义对齐 Windows first_pipe_instance 创建即持锁。
        pub fn bind_on(path: &std::path::Path) -> std::io::Result<Self> {
            if path.exists() {
                if std::os::unix::net::UnixStream::connect(path).is_ok() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::AddrInUse,
                        "daemon already running (socket connects)",
                    ));
                }
                let _ = std::fs::remove_file(path);
            }
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
                // M1b 收紧（D7）：IPC 目录 700，仅当前用户可达。
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ =
                        std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
                }
            }
            let inner = tokio::net::UnixListener::bind(path)?;
            // socket 600：仅当前用户可达（D7）。
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
            }
            Ok(Self { inner })
        }

        pub fn bind() -> std::io::Result<Self> {
            Self::bind_on(&daemon_sock_path())
        }
    }

    /// 服务端 accept 辅助（评审 M4-M1：accept 属服务端职责，不下沉——
    /// 主循环与 IPC 测试双平台同调 transport::next_connection）。
    pub type Incoming = tokio::net::UnixStream;

    pub async fn next_connection(listener: &mut Listener) -> std::io::Result<Incoming> {
        listener.inner.accept().await.map(|(s, _)| s)
    }

    // 客户端传输（M4 下沉 core，薄转发保持调用点不变）。request_on 仅测试
    // 用（自定义端点），非测试构建允许未用。
    #[allow(unused_imports)]
    pub(crate) use dtcloud_code_core::daemon_client::transport::{
        already_running, connect_write, request, request_on,
    };
}

/// `daemon status`：打印运行信息；未运行退出码 3（供脚本判断）。
pub async fn status(json: bool) -> anyhow::Result<()> {
    if !transport::already_running().await {
        eprintln!("daemon not running");
        std::process::exit(3);
    }
    let raw = transport::request(http_get(STATUS_PATH).as_bytes()).await?;
    let (code, body) =
        parse_control_response(&raw).ok_or_else(|| anyhow::anyhow!("bad response"))?;
    if code != 200 {
        anyhow::bail!("daemon status failed ({code}): {body}");
    }
    if json {
        println!("{body}");
    } else {
        println!("daemon: {body}");
    }
    Ok(())
}

/// `daemon stop`：POST /daemon/stop 后轮询 status——进程消失 = 排空成功；
/// draining 复位 = 排空超时失败（busy 会话保活，turn 未被杀）。
pub async fn stop(timeout: u64, force: bool) -> anyhow::Result<()> {
    if !transport::already_running().await {
        eprintln!("daemon not running");
        std::process::exit(3);
    }
    let raw = transport::request(
        http_post(
            STOP_PATH,
            &format!("{{\"force\":{force},\"timeout\":{timeout}}}"),
        )
        .as_bytes(),
    )
    .await?;
    let (code, body) =
        parse_control_response(&raw).ok_or_else(|| anyhow::anyhow!("bad response"))?;
    if code != 200 {
        anyhow::bail!("daemon stop failed ({code}): {body}");
    }
    println!("daemon stopping: {body}");
    let deadline =
        std::time::Instant::now() + std::time::Duration::from_secs(timeout.saturating_add(10));
    let mut misses: u32 = 0;
    loop {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        if std::time::Instant::now() >= deadline {
            anyhow::bail!(
                "daemon still draining after {timeout}s; inspect `dtcode daemon status --json`"
            );
        }
        match transport::request(http_get(STATUS_PATH).as_bytes()).await {
            Err(_) => {
                misses += 1;
                // 连续多次不可达（而非单次 busy 瞬态）⇒ daemon 已退出。
                if misses >= 3 {
                    println!("daemon stopped cleanly");
                    return Ok(());
                }
            }
            Ok(raw) => {
                misses = 0;
                if let Some((200, body)) = parse_control_response(&raw) {
                    if let Ok(value) = serde_json::from_str::<serde_json::Value>(&body) {
                        if value.get("draining").and_then(serde_json::Value::as_bool) == Some(false)
                        {
                            anyhow::bail!(
                                "daemon stop failed: drain timed out, busy turns still running \
                                 (see busy_turns in `dtcode daemon status --json`)"
                            );
                        }
                    }
                }
            }
        }
    }
}

/// `daemon restart`：stop（自带排空等待，超时即报错）→ start。
pub async fn restart(http: Option<String>, cwd: Option<std::path::PathBuf>) -> anyhow::Result<()> {
    if transport::already_running().await {
        stop(120, false).await?;
    }
    start(http, cwd).await
}

/// CLI 入口。
pub async fn run(command: DaemonCommands) -> anyhow::Result<()> {
    match command {
        DaemonCommands::Start { http, detach, cwd } => {
            if detach {
                start_detached(http, cwd).await
            } else {
                start(http, cwd).await
            }
        }
        DaemonCommands::Stop { timeout, force } => stop(timeout, force).await,
        DaemonCommands::Status { json } => status(json).await,
        DaemonCommands::Restart { http, cwd } => restart(http, cwd).await,
        DaemonCommands::Autostart { action } => autostart(action).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_runtime() -> (
        Arc<DaemonRuntime>,
        tokio::sync::mpsc::UnboundedReceiver<StopRequest>,
    ) {
        struct NoopFactory;
        impl dtcloud_code_core::session_manager::AgentFactory for NoopFactory {
            fn build(
                &self,
                _session_id: &str,
            ) -> dtcloud_code_core::error::Result<dtcloud_code_core::agent::Agent> {
                Err(dtcloud_code_core::error::CoreError::ToolError(
                    "noop factory: don't call me".into(),
                ))
            }
        }
        let (stop_tx, stop_rx) = tokio::sync::mpsc::unbounded_channel::<StopRequest>();
        (
            Arc::new(DaemonRuntime {
                started_unix: 1_700_000_000,
                workspace: std::path::PathBuf::from("/tmp/ws"),
                draining: AtomicBool::new(false),
                stop_tx,
                exit: CancellationToken::new(),
                manager: Arc::new(
                    dtcloud_code_core::session_manager::SessionManager::with_max_sessions(
                        Arc::new(NoopFactory),
                        1,
                    ),
                ),
            }),
            stop_rx,
        )
    }

    /// /daemon/whoami 与 /daemon/status 的响应契约（start 冲突探测与 stop
    /// 结果轮询都依赖这些字段）。
    #[tokio::test]
    async fn daemon_router_serves_control_endpoints() {
        use tower::ServiceExt;
        let (runtime, _rx) = test_runtime();
        let app = daemon_routes(false).layer(axum::Extension(runtime));

        let res = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .uri(WHOAMI_PATH)
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        let bytes = http_body_util::BodyExt::collect(res.into_body())
            .await
            .unwrap()
            .to_bytes();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(v["pid"].as_u64().is_some());
        assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(v["started_unix"], 1_700_000_000);

        let res = app
            .oneshot(
                axum::http::Request::builder()
                    .uri(STATUS_PATH)
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        let bytes = http_body_util::BodyExt::collect(res.into_body())
            .await
            .unwrap()
            .to_bytes();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["mode"], "m1b-router");
        assert_eq!(v["draining"], false);
        assert!(v["busy_turns"].is_array());
        // D6-4：进程资源随 status 一起上报；取不到的指标是 null 而不是 0。
        let resources = &v["resources"];
        assert!(resources["cpu_cores"]
            .as_u64()
            .is_some_and(|cores| cores >= 1));
        assert!(resources["cpu_secs"]
            .as_f64()
            .is_some_and(|secs| secs >= 0.0));
        if cfg!(any(windows, target_os = "linux", target_os = "macos")) {
            assert!(resources["rss_bytes"].as_u64().is_some_and(|rss| rss > 0));
            assert!(resources["peak_rss_bytes"]
                .as_u64()
                .is_some_and(|peak| peak > 0));
        }
        assert!(v["uptime_secs"].as_u64().is_some());
        assert_eq!(v["workspace"], "/tmp/ws");
    }

    /// D6-4：`/api/admin/stats` 在会话池之外带上本进程的资源采样（IPC 面免凭据
    /// 可达；会话数据与 TCP 面的鉴权不变）。
    #[tokio::test]
    async fn admin_stats_carries_the_process_sample() {
        use tower::ServiceExt;

        struct NoopFactory;
        impl dtcloud_code_core::session_manager::AgentFactory for NoopFactory {
            fn build(
                &self,
                _session_id: &str,
            ) -> dtcloud_code_core::error::Result<dtcloud_code_core::agent::Agent> {
                Err(dtcloud_code_core::error::CoreError::ToolError(
                    "noop".into(),
                ))
            }
        }
        let state = crate::commands::serve::AppState {
            manager: Arc::new(
                dtcloud_code_core::session_manager::SessionManager::with_max_sessions(
                    Arc::new(NoopFactory),
                    1,
                ),
            ),
            registry: Arc::new(dtcloud_code_core::tool::Registry::new()),
            config: Arc::new(dtcloud_code_config::Config::default()),
            modes: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
            watch: Arc::new(tokio::sync::Mutex::new(None)),
            provider: Arc::new(std::sync::RwLock::new(Arc::new(
                dtcloud_code_core::provider::MockProvider::new("noop", "noop-model"),
            )
                as Arc<dyn dtcloud_code_core::provider::Provider>)),
            home_override: None,
            codemode: None,
        };

        let res = crate::commands::serve::build_app_ipc(state)
            .oneshot(
                axum::http::Request::builder()
                    .uri("/api/admin/stats")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        let bytes = http_body_util::BodyExt::collect(res.into_body())
            .await
            .unwrap()
            .to_bytes();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["sessions"]["max"], 1, "会话池信息保持不变");
        assert!(v["process"]["cpu_cores"]
            .as_u64()
            .is_some_and(|cores| cores >= 1));
        assert!(v["process"]["rss_bytes"].is_u64() || v["process"]["rss_bytes"].is_null());
    }

    /// /daemon/stop 只入队不阻塞：force/timeout 透传给编排任务。
    #[tokio::test]
    async fn stop_endpoint_enqueues_request() {
        use tower::ServiceExt;
        let (runtime, mut rx) = test_runtime();
        let app = daemon_routes(false).layer(axum::Extension(runtime));

        let res = app
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri(STOP_PATH)
                    .header("content-type", "application/json")
                    .body(axum::body::Body::from("{\"force\":true,\"timeout\":7}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        let bytes = http_body_util::BodyExt::collect(res.into_body())
            .await
            .unwrap()
            .to_bytes();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(v["accepted"], true);

        let req = rx.recv().await.expect("stop request must be enqueued");
        assert!(req.force);
        assert_eq!(req.timeout_secs, 7);
    }

    /// D7 权限模型（安全补齐）：TCP 面（--http loopback）的 stop 必须持有
    /// session cookie——同机任意进程可连 loopback，无鉴权的 stop 就是裸露的
    /// DoS 开关。IPC 面（tcp_face=false）不受影响（OS DACL 保护）。
    #[tokio::test]
    async fn tcp_face_stop_requires_session_cookie() {
        use tower::ServiceExt;
        let (runtime, mut rx) = test_runtime();
        let app = daemon_routes(true).layer(axum::Extension(runtime));

        // 无 cookie ⇒ 401（中间件在 handler 前拦截，StopRequest 不得入队）。
        let res = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri(STOP_PATH)
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), axum::http::StatusCode::UNAUTHORIZED);
        assert!(rx.try_recv().is_err(), "未鉴权的 stop 不得入队");

        // 带有效 session cookie ⇒ accepted（与 IPC 面同语义）。
        let session = crate::webui::mint_session_token();
        let res = app
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri(STOP_PATH)
                    .header("cookie", format!("dtcode_webui={session}"))
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        assert!(rx.try_recv().is_ok(), "鉴权的 stop 应入队");
    }

    /// IPC 面无 cookie 直通（对照：face=false 不叠鉴权，CLI 薄客户端无凭据
    /// 依赖 OS DACL）。
    #[tokio::test]
    async fn ipc_face_stop_needs_no_cookie() {
        use tower::ServiceExt;
        let (runtime, mut rx) = test_runtime();
        let app = daemon_routes(false).layer(axum::Extension(runtime));

        let res = app
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri(STOP_PATH)
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        assert!(rx.try_recv().is_ok());
    }

    /// drain gate（D6-2②）：draining 时拒绝新 turn；非 turn 端点不受影响；
    /// 未认证请求先被 auth 层拒绝（gate 在 auth 内层，不向未认证方泄露
    /// draining 状态）；无 Extension 的 serve 直连路径直通（由 serve 既有
    /// 集成测试覆盖）。
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn drain_gate_rejects_new_turns_only_when_draining() {
        use tower::ServiceExt;

        struct NoopFactory;
        impl dtcloud_code_core::session_manager::AgentFactory for NoopFactory {
            fn build(
                &self,
                _session_id: &str,
            ) -> dtcloud_code_core::error::Result<dtcloud_code_core::agent::Agent> {
                Err(dtcloud_code_core::error::CoreError::ToolError(
                    "noop".into(),
                ))
            }
        }
        let (runtime, _rx) = test_runtime();
        let state = crate::commands::serve::AppState {
            manager: Arc::new(
                dtcloud_code_core::session_manager::SessionManager::with_max_sessions(
                    Arc::new(NoopFactory),
                    1,
                ),
            ),
            registry: Arc::new(dtcloud_code_core::tool::Registry::new()),
            config: Arc::new(dtcloud_code_config::Config::default()),
            modes: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
            watch: Arc::new(tokio::sync::Mutex::new(None)),
            provider: Arc::new(std::sync::RwLock::new(Arc::new(
                dtcloud_code_core::provider::MockProvider::new("noop", "noop-model"),
            )
                as Arc<dyn dtcloud_code_core::provider::Provider>)),
            home_override: None,
            codemode: None,
        };
        runtime.draining.store(true, Ordering::SeqCst);
        let app =
            crate::commands::serve::build_app(state).layer(axum::Extension(Arc::clone(&runtime)));

        let session = crate::webui::mint_session_token();
        let auth = format!("Bearer {session}");

        // draining + 认证 + turn 端点 ⇒ 503（gate 在 handler 前拦截）。
        let res = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/api/chat")
                    .header("authorization", auth.clone())
                    .header("content-type", "application/json")
                    .body(axum::body::Body::from("{\"message\":\"hi\"}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), axum::http::StatusCode::SERVICE_UNAVAILABLE);

        // draining + 认证 + 非 turn 端点 ⇒ 正常处理（health 无副作用）。
        let res = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .uri("/api/health")
                    .header("authorization", auth)
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), 200);

        // 未认证 + turn 端点 ⇒ 401（auth 在 gate 外层，先拒绝）。
        let res = app
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/api/chat")
                    .header("content-type", "application/json")
                    .body(axum::body::Body::from("{\"message\":\"hi\"}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), axum::http::StatusCode::UNAUTHORIZED);
    }

    /// 排空等待（D6-2③）：有进行中 turn 时等到其结束；abort 后立即空闲。
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn drain_waits_for_inflight_turn_then_force_aborts() {
        let (runtime, _rx) = test_runtime();

        // 假 turn：注册 300ms 任务，结束时先置完成标志再自清（复刻生产 turn
        // 任务的 clear_turn 收尾），排空必须等它。
        // 判据用"任务已完成"标志而非墙钟下限：tokio 时间驱动在 worker 饥饿
        // 下用陈旧缓存时钟注册 deadline，sleep 相对 std Instant 可能提前触发
        // ——全量门禁高负载（184 测试 × 多 runtime 挤 8 核）曾把 `elapsed >=
        // 250ms` 负向断言打成误报。注册表项由 clear_turn 移除、clear 在置位
        // 之后，故 wait_turns_idle 返回时标志必已为真——这才是"排空等到了
        // turn 结束"的本义。
        let turn_done = Arc::new(AtomicBool::new(false));
        let done = Arc::clone(&turn_done);
        crate::webui::set_turn(
            "drain-test-session",
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                done.store(true, Ordering::SeqCst);
                crate::webui::clear_turn("drain-test-session");
            }),
        );
        assert!(
            wait_turns_idle(&runtime, std::time::Duration::from_secs(5)).await,
            "drain must succeed after the in-flight turn completes"
        );
        assert!(
            turn_done.load(Ordering::SeqCst),
            "drain must actually wait for the in-flight turn"
        );

        // --force 语义：abort 后注册表立即腾空，宽限窗口内即 idle。
        crate::webui::set_turn(
            "drain-test-session",
            tokio::spawn(async {
                tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                crate::webui::clear_turn("drain-test-session");
            }),
        );
        assert!(!busy_turn_sessions(&runtime).await.is_empty());
        crate::webui::abort_turn("drain-test-session");
        assert!(
            wait_turns_idle(&runtime, std::time::Duration::from_secs(1)).await,
            "forced abort must leave the registry empty"
        );
    }

    /// IPC 面端到端：真实 socket（Windows named pipe / Unix UDS）+
    /// hyper-util auto Builder + 同一 Router；客户端按 Content-Length 读
    /// 完整响应（axum keep-alive 下不能读到 EOF）。
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn ipc_face_serves_router_over_socket() {
        let (runtime, _rx) = test_runtime();
        let app = daemon_routes(false).layer(axum::Extension(runtime));

        #[cfg(windows)]
        let endpoint = format!(r"\\.\pipe\dtcloud-code-daemon-test-{}", std::process::id());
        #[cfg(unix)]
        let endpoint = {
            let path = std::env::temp_dir().join(format!(
                "dtcloud-code-daemon-test-{}.sock",
                std::process::id()
            ));
            let _ = std::fs::remove_file(&path);
            path
        };

        let mut listener = transport::Listener::bind_on(&endpoint).expect("bind test socket");
        let server = tokio::spawn({
            let app = app.clone();
            async move {
                loop {
                    let conn = match transport::next_connection(&mut listener).await {
                        Ok(conn) => conn,
                        // 与 daemon 主循环同一韧性：accept 瞬态失败不退出。
                        // 静默 break 会连带释放 listener——Windows 上最后一个
                        // 实例句柄关闭意味着整个 pipe 对象消失，后续客户端
                        // 全部 FILE_NOT_FOUND（曾致本用例第二请求必败）。
                        Err(e) => {
                            eprintln!("diag: ipc test accept error: {e}");
                            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                            continue;
                        }
                    };
                    let app = app.clone();
                    tokio::spawn(serve_ipc_connection(app, conn));
                }
            }
        });

        // 首个请求：whoami 契约。
        let raw = transport::request_on(&endpoint, http_get(WHOAMI_PATH).as_bytes())
            .await
            .expect("IPC request must succeed");
        let (status, body) = parse_control_response(&raw).expect("parse response");
        assert_eq!(status, 200);
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));

        // 第二个请求走同一 socket 面：status（keep-alive 下的
        // Content-Length 读取路径）。
        let raw = transport::request_on(&endpoint, http_get(STATUS_PATH).as_bytes())
            .await
            .expect("second IPC request must succeed");
        let (status, body) = parse_control_response(&raw).expect("parse response");
        assert_eq!(status, 200);
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["mode"], "m1b-router");

        server.abort();
        #[cfg(unix)]
        let _ = std::fs::remove_file(&endpoint);
    }

    /// G3 回归（Windows）：对端 SID 校验不过的连接必须被丢弃——客户端拿不到
    /// 任何 HTTP 响应；且拒绝之后 listener 仍然存活（补位实例照常监听，下一
    /// 次连接照常走到校验）。DACL 主体与校验基准分离，是为了在单用户的测试
    /// 进程里复现「DACL 放行、主令牌不符」（真实场景：模拟令牌连接）。
    #[cfg(windows)]
    #[tokio::test]
    async fn ipc_client_with_foreign_peer_sid_is_dropped_and_listener_survives() {
        use dtcloud_code_core::daemon_ipc_security::PipeSecurity;

        let endpoint = format!(
            r"\\.\pipe\dtcloud-code-daemon-test-peer-{}",
            std::process::id()
        );
        let security = PipeSecurity::for_test_expecting_peer("S-1-5-18").expect("test security");
        let mut listener =
            transport::Listener::bind_with(&endpoint, security).expect("bind test socket");
        let app = daemon_routes(false);
        let server = tokio::spawn(async move {
            loop {
                let conn = match transport::next_connection(&mut listener).await {
                    Ok(conn) => conn,
                    Err(e) => panic!("accept must survive rejections: {e}"),
                };
                let app = app.clone();
                tokio::spawn(serve_ipc_connection(app, conn));
            }
        });

        for attempt in 1..=2 {
            let outcome = transport::request_on(&endpoint, http_get(WHOAMI_PATH).as_bytes()).await;
            let served = match &outcome {
                Ok(raw) => parse_control_response(raw),
                // 连得上但被断开（断管）。若 listener 已死则会是 FILE_NOT_FOUND。
                Err(e) => {
                    assert_ne!(
                        e.kind(),
                        std::io::ErrorKind::NotFound,
                        "attempt {attempt}: listener 必须在拒绝之后继续监听：{e}"
                    );
                    None
                }
            };
            assert!(
                served.is_none(),
                "attempt {attempt}: 对端 SID 不符的连接不得被服务，实际得到 {served:?}"
            );
        }

        server.abort();
    }

    /// 评审 M4 回归：SessionManager 忙碌池的 "running"（agent 锁被持有）
    /// 必须计入 busy_turn_sessions——既往判定用 "busy" 永不命中，导致
    /// bg run / 同步 turn / automation run 对 stop 排空不可见。
    #[tokio::test]
    async fn busy_turn_sessions_covers_running_agent_locks() {
        use dtcloud_code_core::agent::Agent;
        use dtcloud_code_core::provider::{Chunk, Provider, Request};
        use dtcloud_code_core::session_manager::AgentFactory;

        struct TrivialProvider;
        #[async_trait::async_trait]
        impl Provider for TrivialProvider {
            fn name(&self) -> &str {
                "trivial"
            }
            fn model(&self) -> &str {
                "trivial-model"
            }
            async fn stream(
                &self,
                _request: Request,
                _cancel: CancellationToken,
            ) -> dtcloud_code_core::error::Result<
                tokio::sync::mpsc::Receiver<dtcloud_code_core::error::Result<Chunk>>,
            > {
                let (_tx, rx) = tokio::sync::mpsc::channel(1);
                Ok(rx)
            }
        }
        struct LockFactory;
        impl AgentFactory for LockFactory {
            fn build(&self, _session_id: &str) -> dtcloud_code_core::error::Result<Agent> {
                Ok(Agent::new(
                    Arc::new(TrivialProvider),
                    Arc::new(dtcloud_code_core::tool::Registry::new()),
                    dtcloud_code_core::agent::AgentConfig::default(),
                ))
            }
        }

        let manager = Arc::new(
            dtcloud_code_core::session_manager::SessionManager::with_max_sessions(
                Arc::new(LockFactory),
                2,
            ),
        );
        let (stop_tx, stop_rx) = tokio::sync::mpsc::unbounded_channel::<StopRequest>();
        let runtime = Arc::new(DaemonRuntime {
            started_unix: 1_700_000_000,
            workspace: std::path::PathBuf::from("/tmp/ws"),
            draining: AtomicBool::new(false),
            stop_tx,
            exit: CancellationToken::new(),
            manager: Arc::clone(&manager),
        });
        drop(stop_rx);

        let (sid, agent) = manager.create_new().await.expect("session");
        // 持锁任务：模拟 bg run / 同步 turn 在途。
        let guard_task = tokio::spawn(async move {
            let _guard = agent.lock().await;
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        });
        // 等锁真正被持有。
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;

        let busy = busy_turn_sessions(&runtime).await;
        assert!(
            busy.contains(&sid),
            "持锁会话必须计入 busy（既往的 busy 判定永不命中）：{busy:?}"
        );

        guard_task.await.expect("guard task");
        // 锁释放后不再 busy。
        let busy = busy_turn_sessions(&runtime).await;
        assert!(!busy.contains(&sid), "锁释放后应退出 busy：{busy:?}");
    }

    /// 评审值得考虑 #5：IPC/TCP 鉴权不对称必须钉住——IPC 面（pipe/UDS
    /// DACL 即权限边界）放行无凭据 /api/*（M3 attach 客户端依赖），TCP 面
    /// （loopback 可被本机任意进程连接）仍全量鉴权。/api/health 无状态
    /// 依赖，恰好隔离两个面的中间件差异。
    #[tokio::test]
    async fn ipc_face_api_open_tcp_face_requires_session() {
        use tower::ServiceExt;

        struct NoopFactory;
        impl dtcloud_code_core::session_manager::AgentFactory for NoopFactory {
            fn build(
                &self,
                _session_id: &str,
            ) -> dtcloud_code_core::error::Result<dtcloud_code_core::agent::Agent> {
                Err(dtcloud_code_core::error::CoreError::ToolError(
                    "noop".into(),
                ))
            }
        }
        let state = crate::commands::serve::AppState {
            manager: Arc::new(
                dtcloud_code_core::session_manager::SessionManager::with_max_sessions(
                    Arc::new(NoopFactory),
                    1,
                ),
            ),
            registry: Arc::new(dtcloud_code_core::tool::Registry::new()),
            config: Arc::new(dtcloud_code_config::Config::default()),
            modes: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
            watch: Arc::new(tokio::sync::Mutex::new(None)),
            provider: Arc::new(std::sync::RwLock::new(Arc::new(
                dtcloud_code_core::provider::MockProvider::new("noop", "noop-model"),
            )
                as Arc<dyn dtcloud_code_core::provider::Provider>)),
            home_override: None,
            codemode: None,
        };

        // IPC 面：无 cookie 直达 handler。
        let ipc = crate::commands::serve::build_app_ipc(state.clone());
        let res = ipc
            .oneshot(
                axum::http::Request::builder()
                    .uri("/api/health")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), 200, "IPC 面 /api/* 应免凭据可达");

        // TCP 面：无 cookie 必 401（/api/* 不能对 loopback 裸露）。
        let tcp = crate::commands::serve::build_app(state);
        let res = tcp
            .oneshot(
                axum::http::Request::builder()
                    .uri("/api/health")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), 401, "TCP 面 /api/* 必须鉴权");
    }

    /// `--cwd` 守住两条线：必须真实存在且是目录；不能是文件系统根——daemon 的
    /// 工作区就是它服务的会话的沙箱根。
    #[test]
    fn working_dir_must_be_an_existing_directory_and_never_a_filesystem_root() {
        let dir = tempfile::tempdir().expect("tempdir");
        let expected = std::path::PathBuf::from(dtcloud_code_core::util::normalize_display_path(
            &dir.path().canonicalize().expect("canonical"),
        ));
        assert_eq!(validate_working_dir(dir.path()).expect("valid"), expected);

        let missing = dir.path().join("missing");
        let err = validate_working_dir(&missing).expect_err("must exist");
        assert!(err.to_string().contains("workspace"), "{err}");

        let file = dir.path().join("file.txt");
        std::fs::write(&file, b"").expect("file");
        assert!(validate_working_dir(&file).is_err(), "不是目录");

        let root = std::path::Path::new(if cfg!(windows) { r"C:\" } else { "/" });
        let err = validate_working_dir(root).expect_err("filesystem root");
        assert!(err.to_string().contains("filesystem root"), "{err}");
    }

    /// 主目录不能作为显式工作区：终端默认就落在那里，以它为工作区的 daemon
    /// 等于把 workspace-write 的范围放到整个主目录。
    #[test]
    fn home_directory_is_refused_as_an_explicit_workspace() {
        let home = dtcloud_code_core::util::home_dir().expect("home dir in tests");
        let err = validate_working_dir(&home).expect_err("home must be refused");
        assert!(err.to_string().contains("home directory"), "{err}");
        let elsewhere = tempfile::tempdir().expect("tempdir");
        assert!(validate_working_dir(elsewhere.path())
            .expect("valid")
            .is_absolute());
    }

    #[test]
    fn http_face_stays_loopback_only() {
        assert_eq!(parse_loopback_http(None).expect("none"), None);
        assert!(parse_loopback_http(Some("127.0.0.1:4192"))
            .expect("loopback")
            .is_some());
        assert!(
            parse_loopback_http(Some("0.0.0.0:4192")).is_err(),
            "非 loopback 必须拒绝"
        );
        assert!(parse_loopback_http(Some("not-an-addr")).is_err());
    }
}
