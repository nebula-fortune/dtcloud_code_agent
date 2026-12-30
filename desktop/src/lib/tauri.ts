import { invoke as rawInvoke } from "@tauri-apps/api/core";
import { listen as rawListen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { FileNode, GitInfo, GitStatus, SearchResult, ChatEvent, ModelConfig } from "../types";
import type { ResourceSnapshot } from "./resourceStats";

// ── Tauri 运行时检测 ──
// 纯浏览器（无 Tauri 壳）里 __TAURI_INTERNALS__ 不存在，裸调用 invoke / listen 会抛
// "Cannot read properties of undefined (reading 'transformCallback')"——
// 这种内部错误对用户毫无意义。统一在此拦截，抛出带 code 标记的友好错误，
// formatError() 会识别 code 返回本地化兜底文案，所有调用点自动获益。
export const RUNTIME_UNAVAILABLE_CODE = "RUNTIME_UNAVAILABLE";

function isTauriAvailable(): boolean {
  return typeof window !== "undefined"
    && !!(window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
}

function runtimeUnavailableError(): Error {
  const err = new Error("Tauri runtime unavailable");
  // 自定义 code 供 formatError 识别；保留英文 message 供日志/调试
  (err as Error & { code?: string }).code = RUNTIME_UNAVAILABLE_CODE;
  return err;
}

// 包裹后的 invoke：运行时缺失时直接 reject 友好错误，不进 Tauri 内部
function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (!isTauriAvailable()) {
    return Promise.reject(runtimeUnavailableError());
  }
  return rawInvoke<T>(cmd, args);
}

// 包裹后的 listen：同上。事件订阅在浏览器里也会触发 transformCallback 注册。
// 保持与 @tauri-apps/api/event 一致的事件对象透传，各 onXxx 自行解 payload。
function listen<T>(event: string, handler: (payload: { payload: T }) => void): Promise<UnlistenFn> {
  if (!isTauriAvailable()) {
    return Promise.reject(runtimeUnavailableError());
  }
  return rawListen<T>(event, handler);
}

// ── File Operations ──
export const tauriListDirectory = (path: string) =>
  invoke<FileNode[]>("list_directory", { path });

export const tauriReadFile = (path: string) =>
  invoke<string>("read_file", { path });

export const tauriWriteFile = (path: string, content: string) =>
  invoke<void>("write_file", { path, content });

export const tauriDeleteFile = (path: string) =>
  invoke<void>("delete_file", { path });

export const tauriRenameFile = (oldPath: string, newPath: string) =>
  invoke<void>("rename_file", { oldPath, newPath });

export const tauriSearchFiles = (rootPath: string, query: string) =>
  invoke<FileNode[]>("search_files", { rootPath, query });

export const tauriGetProjectPath = () =>
  invoke<string>("get_project_path");

export const tauriSetProjectPath = (path: string) =>
  invoke<string>("set_project_path", { path });

// ── Chat ──
export const tauriChatSend = (
  message: string,
  mode: "build" | "plan" = "build",
  expectedWorkspaceFingerprint?: string,
  sessionId?: string,
) => invoke<void>("chat_send", {
  message,
  mode,
  expectedWorkspaceFingerprint: expectedWorkspaceFingerprint ?? null,
  sessionId: sessionId ?? null,
});

export const tauriChatRegenerate = (mode: "build" | "plan" = "build") =>
  invoke<void>("chat_regenerate", { mode });

export const tauriWorkspaceFingerprint = () =>
  invoke<string>("workspace_fingerprint");

export const tauriChatCancel = (sessionId?: string) =>
  invoke<void>("chat_cancel", { sessionId: sessionId ?? null });

export const tauriChatPendingTurn = () =>
  invoke<{ input: string; started_at: string } | null>("chat_pending_turn");

export const tauriChatResumeTurn = () =>
  invoke<boolean>("chat_resume_turn");

// ── 会话线程（历史 / 切换 / 新建）──
export interface HistoryMessageDto {
  role: "user" | "assistant" | "tool";
  content: string;
  id: string;
  seq: number;
}

export const tauriChatHistory = (sessionId: string) =>
  invoke<HistoryMessageDto[]>("chat_history", { sessionId });

export const tauriSessionOpen = (sessionId: string) =>
  invoke<HistoryMessageDto[]>("session_open", { sessionId });

export const tauriSessionNew = () => invoke<string>("session_new");

export const tauriActiveSessionId = () => invoke<string>("active_session_id");

/** 会话运行态：并行下前端据此显示「运行中 / 排队中 / 完成 / 失败」。 */
export interface SessionRuntimeDto {
  session_id: string;
  status: "idle" | "running" | "queued" | "done" | "failed";
  elapsed_secs: number | null;
  /** 有独立工作区时才有值：会话列表据此显示分支名。 */
  worktree_branch?: string | null;
  worktree_path?: string | null;
}

export const tauriSessionRuntimeList = () =>
  invoke<SessionRuntimeDto[]>("session_runtime_list");

/** 为会话创建独立 git worktree（「在独立工作区中运行」）。 */
export const tauriSessionWorktreeCreate = (sessionId: string) =>
  invoke<{ session_id: string; path: string; branch: string }>("session_worktree_create", {
    sessionId,
  });

/** 释放会话的 worktree；`discard` 为 true 时连分支一起删，否则保留。 */
export const tauriSessionWorktreeRelease = (sessionId: string, discard: boolean) =>
  invoke<boolean>("session_worktree_release", { sessionId, discard });

/** 孤儿 worktree：磁盘上残留、注册表没记的受管工作区（多为进程崩溃留下的）。 */
export interface OrphanWorktreeDto {
  path: string;
  branch: string;
}

export const tauriSessionWorktreeOrphans = () =>
  invoke<OrphanWorktreeDto[]>("session_worktree_orphans");

/** 清理所有孤儿 worktree，返回清理条数。 */
export const tauriSessionWorktreePrune = () =>
  invoke<number>("session_worktree_prune");

/** 事件缓冲里的一条事件（seq 单调递增）。 */
export interface BufferedEventDto {
  seq: number;
  event_type: string;
  data: string;
}

/**
 * 取某会话在 `afterSeq` 之后产生的事件。
 *
 * 传一个极大的 afterSeq 时事件为空、只用来读当前水位（切走时记 head）。
 */
export const tauriSessionEventsSince = (sessionId: string, afterSeq: number) =>
  invoke<{ head_seq: number; events: BufferedEventDto[] }>("session_events_since", {
    sessionId,
    afterSeq,
  });

// ── Daemon 连接模式（M4，RFC §D3 Desktop 行）──
export const tauriGetDaemonConnectionMode = () =>
  invoke<string>("get_daemon_connection_mode");

export const tauriSetDaemonConnectionMode = (mode: string) =>
  invoke<void>("set_daemon_connection_mode", { mode });

export const tauriListSessions = () =>
  invoke<{ sessions: { id: string; task_summary: string; status: string; model: string; updated_at: string; message_count: number; turn_count: number; recovery_point: string }[] }>("list_sessions");

// ── Daemon 登录自启（平台矩阵缺口 G1）──
/** `get_daemon_autostart` 的取值；以 OS 启动项为准，不读配置。 */
export type DaemonAutostartState = "enabled" | "disabled" | "unsupported";

const DAEMON_AUTOSTART_STATES: readonly DaemonAutostartState[] = ["enabled", "disabled", "unsupported"];

/** 后端枚举是契约源；未知值按「不支持」处理（开关禁用，不猜测）。 */
export function isDaemonAutostartState(value: string): value is DaemonAutostartState {
  return (DAEMON_AUTOSTART_STATES as readonly string[]).includes(value);
}

export const tauriGetDaemonAutostart = () =>
  invoke<string>("get_daemon_autostart");

/**
 * 开 / 关登录自启。开启时把 `projectPath` 登记为 daemon 的工作区（daemon 是
 * 单工作区的，自启项必须钉住一个）；只登记、不启动。
 */
export const tauriSetDaemonAutostart = (enabled: boolean, projectPath: string | null) =>
  invoke<void>("set_daemon_autostart", { enabled, projectPath });

// ── Terminal ──
export const tauriTerminalCreate = (cwd?: string) =>
  invoke<number>("terminal_create", { cwd: cwd ?? null });

export const tauriTerminalWrite = (id: number, data: string) =>
  invoke<void>("terminal_write", { id, data });

export const tauriTerminalKill = (id: number) =>
  invoke<void>("terminal_kill", { id });

// ── 资源面板（平台矩阵缺口 G2）──
/** 一次资源快照：共享模式看 daemon，本进程模式看应用自己。 */
export const tauriResourceStats = () =>
  invoke<ResourceSnapshot>("resource_stats");

// ── Git ──
export const tauriGitInfo = () =>
  invoke<GitInfo>("git_info");

export const tauriGitCommit = (message: string) =>
  invoke<void>("git_commit", { message });

export const tauriGitPush = () =>
  invoke<string>("git_push");

export const tauriGitPull = () =>
  invoke<string>("git_pull");

// ── Code Completion ──
export const tauriCodeCompletion = (
  filePath: string, prefix: string, suffix: string, language: string
) =>
  invoke<string>("code_completion", { filePath, prefix, suffix, language });

// ── Global Search ──
export const tauriGlobalSearch = (
  rootPath: string, query: string, caseSensitive: boolean, regexMode: boolean
) =>
  invoke<SearchResult[]>("global_search", { rootPath, query, caseSensitive, regexMode });

// ── Event Listeners ──
export function onChatEvent(handler: (event: ChatEvent) => void): Promise<UnlistenFn> {
  return listen<ChatEvent>("chat-event", (e) => handler(e.payload));
}

export function onTerminalOutput(handler: (data: { id: number; data: string }) => void): Promise<UnlistenFn> {
  return listen<{ id: number; data: string }>("terminal-output", (e) => handler(e.payload));
}

// ── Model / Config ──
export const tauriGetModelConfig = () =>
  invoke<ModelConfig>("get_model_config");

export const tauriSetModelConfig = (config: ModelConfig) =>
  invoke<void>("set_model_config", { config });

export const tauriSwitchModel = (modelName: string) =>
  invoke<string>("switch_model", { modelName });

// ── 公众号激活（免费通道配额绑定；见 src-tauri commands/activation.rs）──

export const tauriFetchGatewayQrcode = () =>
  invoke<{ qr_svg: string; url: string }>("fetch_gateway_qrcode");

export const tauriFetchGatewayActivation = () =>
  invoke<{
    activated: boolean;
    tier?: string | null;
    daily_limit: number;
    used_today: number;
    remaining_today: number;
    unlimited?: boolean;
    trial_ends_at: string | null;
  }>("fetch_gateway_activation");

// ── Git Diff ──
export const tauriGitDiff = (path: string) =>
  invoke<string>("git_diff", { path });

export const tauriGitStatus = () =>
  invoke<GitStatus>("git_status");

export const tauriGitStage = (paths: string[]) =>
  invoke<void>("git_stage", { paths });

export const tauriGitUnstage = (paths: string[]) =>
  invoke<void>("git_unstage", { paths });

export const tauriGitDiscard = (paths: string[]) =>
  invoke<import("../types").GitDiscardResult>("git_discard", { paths });

// ── Review ──
export const tauriCodeReview = (paths: string[] = []) =>
  invoke<void>("code_review", { paths });

// ── Spec ──
export const tauriSpecGenerate = (requirement: string) =>
  invoke<void>("spec_generate", { requirement });

// ── Solo ──
export const tauriSoloStart = (prompt: string) =>
  invoke<void>("solo_start", { prompt });

export const tauriSoloConfirm = () =>
  invoke<void>("solo_confirm");

export const tauriSoloCancel = () =>
  invoke<void>("solo_cancel");

// ── Tasks ──
export const tauriTaskCreate = (title: string, prompt: string) =>
  invoke<string>("task_create", { title, prompt });

export const tauriListTasks = () =>
  invoke<Array<{ id: string; title: string; status: string }>>("list_tasks");

export const tauriDeleteTask = (id: string) =>
  invoke<void>("delete_task", { id });

// ── Agents ──
export const tauriListAgents = () =>
  invoke<Array<{ name: string; description: string; model?: string; builtin: boolean }>>("list_agents");

export const tauriCreateAgent = (name: string, description: string, systemPrompt: string, model?: string) =>
  invoke<void>("create_agent", { name, description, systemPrompt, model: model ?? null });

export const tauriDeleteAgent = (name: string) =>
  invoke<void>("delete_agent", { name });

export const tauriListSubagents = () =>
  invoke<Array<Record<string, unknown>>>("list_subagents");

export const tauriSubagentRun = (agentName: string, task: string) =>
  invoke<string>("subagent_run", { agentName, task });

// ── 子代理运行态（15.3b：与 15.3a 的 SubagentSnapshot 快照同构）──
export interface SubagentSnapshot {
  id: string;
  /** inline = desktop 内嵌运行；cross_process = task_registry 任务 */
  kind: "inline" | "cross_process";
  role: string;
  status: "running" | "pending" | "done" | "cancelled" | "blocked" | "error" | string;
  prompt: string;
  result: string | null;
  error?: string | null;
  tokens_prompt: number | null;
  tokens_completion: number | null;
  session_id?: string | null;
  started_at?: string | null;
  last_activity?: string | null;
  finished_at?: string | null;
  result_ref?: string | null;
}

export const tauriSubagentsList = () =>
  invoke<SubagentSnapshot[]>("subagents_list");

export const tauriSubagentCancel = (id: string) =>
  invoke<boolean>("subagent_cancel", { id });

/** `subagent-event` 事件负载（Rust 侧 emit JSON 对象——
 * 历史上前端把它当 string 收，G3 契约错位已修正）。 */
export interface SubagentEventPayload {
  event_type: "start" | "text" | "done" | "error" | "cancelled";
  id: string;
  agent?: string;
  task?: string;
  data?: string;
  result?: string;
}

export function isSubagentEventPayload(value: unknown): value is SubagentEventPayload {
  if (typeof value !== "object" || value === null) return false;
  const v = value as Record<string, unknown>;
  if (typeof v.id !== "string") return false;
  const known = ["start", "text", "done", "error", "cancelled"];
  return typeof v.event_type === "string" && known.includes(v.event_type);
}

// ── Skills ──
export const tauriListSkills = () =>
  invoke<Array<{ name: string; description: string; source: string; content: string }>>("list_skills");

export const tauriCreateSkill = (name: string, description: string, content: string) =>
  invoke<void>("create_skill", { name, description, content });

export const tauriDeleteSkill = (name: string) =>
  invoke<void>("delete_skill", { name });

// ── Rules ──
export const tauriListRules = () =>
  invoke<Array<{ path: string; name: string; source: "global" | "project"; content: string }>>("list_rules");

export const tauriSaveRule = (path: string, content: string) =>
  invoke<void>("save_rule", { path, content });

export const tauriCreateRule = (name: string, content: string) =>
  invoke<void>("create_rule", { name, content });

export const tauriDeleteRule = (path: string) =>
  invoke<void>("delete_rule", { path });

// ── Memories ──
export const tauriListMemories = () =>
  invoke<Array<{ key: string; value: string }>>("list_memories");

export const tauriSetMemory = (key: string, value: string) =>
  invoke<void>("set_memory", { key, value });

export const tauriDeleteMemory = (key: string) =>
  invoke<void>("delete_memory", { key });

// ── MCP ──
export interface McpServer {
  name: string;
  command: string;
  args: string[];
  env: Record<string, string>;
  source: string;
}

export const tauriListMcpServers = () =>
  invoke<McpServer[]>("list_mcp_servers");

export const tauriInstallMcpServer = (gitUrl: string, name?: string) =>
  invoke<void>("install_mcp_server", { gitUrl, name: name ?? null });

export const tauriUninstallMcpServer = (name: string) =>
  invoke<void>("uninstall_mcp_server", { name });

// ── Figma ──
export const tauriFigmaToCode = (figmaUrl: string, framework: string, componentOnly: boolean) =>
  invoke<void>("figma_to_code", { figmaUrl, framework, componentOnly });

// ── SSH ──
export const tauriSshTest = (host: string, port: number, user: string, password?: string) =>
  invoke<string>("ssh_test", { host, port, user, password: password ?? null });

export const tauriSshSave = (name: string, host: string, port: number, user: string) =>
  invoke<void>("ssh_save", { name, host, port, user });

export const tauriSshDelete = (name: string) =>
  invoke<void>("ssh_delete", { name });

export const tauriSshList = () =>
  invoke<Array<{ name: string; host: string; port: number; user: string }>>("ssh_list");

// ── 内置离线问答库（不走大模型的高频问答）──
export interface QaLookupResult {
  question: string;
  answer: string;
  matched: "exact" | "contains";
}

export const tauriQaLookup = (query: string) =>
  invoke<QaLookupResult | null>("qa_library_lookup", { query });

export const tauriQaRecordPending = (query: string) =>
  invoke<void>("qa_library_record_pending", { query });

export const tauriQaStats = () =>
  invoke<{ qa_count: number; pending_count: number; pending_preview: string[] }>("qa_library_stats");

// ── DTCloud ──
export interface DtcloudEnvironment {
  dtcloud_installed: boolean;
  db_available: boolean;
  db_running: boolean;
  db_user_exists: boolean;
  db_exists: boolean;
  db_ready: boolean;
  venv_ok: boolean;
}

export const tauriCheckDtcloudEnvironment = () =>
  invoke<DtcloudEnvironment>("check_dtcloud_environment");

export const tauriSetupDtcloudFramework = (mode: string, path?: string) =>
  invoke<string>("setup_dtcloud_framework", { mode, path: path ?? null });
export const tauriDtcloudCreateModule = (moduleName: string, targetDir?: string) =>
  invoke<string>("dtcloud_create_module", { moduleName, targetDir: targetDir ?? null });

export const tauriDtcloudDeleteModule = (moduleName: string) =>
  invoke<void>("dtcloud_delete_module", { moduleName });

export const tauriDtcloudListModules = () =>
  invoke<Array<{ name: string; path: string; version?: string; description?: string }>>("dtcloud_list_modules");

export const tauriDtcloudParseManifest = (modulePath: string) =>
  invoke<Record<string, unknown>>("dtcloud_parse_manifest", { modulePath });

// ── dt_frame ──
// 字段与 Rust 侧 `commands::dtframe::DtframeEnvironment` / core 的
// `dtframe::{BusinessModule, ScaffoldOutput}` 一一对应；缺失值显式为 null，不缺键。
export interface DtframeEnvironment {
  in_workspace: boolean;
  is_checkout: boolean;
  workspace: string | null;
  version: string | null;
  cargo: string | null;
  rustc: string | null;
  reference_installed: boolean;
}

export interface DtframeModule {
  name: string;
  path: string;
  doc: string | null;
  routes: string[];
  perms: string[];
  tables: string[];
  generated: boolean;
}

export interface DtframeScaffoldOutput {
  module: string;
  handler_path: string;
  snippet_dir: string;
  snippets: { file: string; target: string; anchor: string }[];
}

export const tauriDtframeDetectWorkspace = () =>
  invoke<DtframeEnvironment>("dtframe_detect_workspace");

export const tauriDtframeListModules = () =>
  invoke<DtframeModule[]>("dtframe_list_modules");

export const tauriDtframeCreateModule = (moduleName: string, label?: string) =>
  invoke<DtframeScaffoldOutput>("dtframe_create_module", { moduleName, label: label ?? null });

export const tauriDtframeDeleteModule = (moduleName: string) =>
  invoke<void>("dtframe_delete_module", { moduleName });

export const tauriDtframeSetupReference = () =>
  invoke<string>("dtframe_setup_reference");

// ── Additional Event Listeners ──
// 面板流式事件统一契约：后端 emit JSON 对象 {"event_type": "...", "data": "..."}。
// Review/Figma：event_type 为 "chunk"（追加文本）/ "done" / "error"。
// Tasks：扁平对象 {"event_type","id","status":"running|done|error",...}（无 data 包装）。
// 契约类型本体在 shared-ui/types/review，经 ../types re-export 供各面板使用。
export type { PanelStreamEvent } from "../types";
import type { PanelStreamEvent } from "../types";

export function onReviewEvent(handler: (event: PanelStreamEvent) => void): Promise<UnlistenFn> {
  return listen<PanelStreamEvent>("review-event", (e) => handler(e.payload));
}

export function onSpecEvent(handler: (data: string) => void): Promise<UnlistenFn> {
  return listen<string>("spec-event", (e) => handler(e.payload));
}

export function onModelChanged(handler: () => void): Promise<UnlistenFn> {
  return listen("model-changed", () => handler());
}

export function onSoloEvent(handler: (data: { event_type: string; data: string }) => void): Promise<UnlistenFn> {
  return listen<{ event_type: string; data: string }>("solo-event", (e) => handler(e.payload));
}

/**
 * Tasks 事件负载的运行时校验：契约是扁平对象 {"event_type","id","status",...}
 * （见上方注释），但事件来自后端 emit，字段缺失时必须显式忽略而不是静默吞掉。
 */
export interface TaskEventPayload {
  event_type: string;
  id: string;
  status: string;
}

export function isTaskEventPayload(value: unknown): value is TaskEventPayload {
  if (typeof value !== "object" || value === null) return false;
  const record = value as Record<string, unknown>;
  return (
    typeof record.event_type === "string" &&
    typeof record.id === "string" && record.id.length > 0 &&
    typeof record.status === "string" && record.status.length > 0
  );
}

export function onTaskEvent(handler: (event: unknown) => void): Promise<UnlistenFn> {
  return listen<unknown>("task-event", (e) => handler(e.payload));
}

export function onSubagentEvent(handler: (data: SubagentEventPayload) => void): Promise<UnlistenFn> {
  return listen<unknown>("subagent-event", (e) => {
    // 负载不符合契约时记录并忽略，不做类型断言硬转（同 TasksPanel 范式）。
    if (isSubagentEventPayload(e.payload)) {
      handler(e.payload);
    } else {
      console.warn("[tauri] 忽略非法 subagent-event 负载:", e.payload);
    }
  });
}

export function onFigmaEvent(handler: (event: PanelStreamEvent) => void): Promise<UnlistenFn> {
  return listen<PanelStreamEvent>("figma-event", (e) => handler(e.payload));
}

// ── Window Controls ──
export const windowMinimize = () => getCurrentWindow().minimize();
export const windowToggleMaximize = () => getCurrentWindow().toggleMaximize();
export const windowClose = () => getCurrentWindow().close();

// ── Self Update (tauri-plugin-updater) ──
// 跨平台包装：Linux / Windows / macOS 都走同一接口。
// 若当前平台不支持（如 web / 移动端），check() 返回 null，调用方直接忽略。
export interface UpdateInfo {
  /** 是否存在可用的新版本 */
  available: boolean;
  /** 新版本号；available=false 时为空 */
  version: string;
  /** 发布日期（ISO 8601）；available=false 时为空 */
  date: string;
  /** 更新说明；available=false 时为空 */
  body: string;
}

/**
 * 检查是否有新版本。
 * 返回 null 表示当前平台不支持（web / mobile）；桌面端检查失败时抛出错误，
 * 由调用方决定提示用户或执行退避重试。
 */
export async function checkForUpdate(): Promise<UpdateInfo | null> {
  if (!isTauriAvailable()) return null;

  try {
    const { check } = await import("@tauri-apps/plugin-updater");
    const update = await check();
    if (!update) return { available: false, version: "", date: "", body: "" };
    return {
      available: true,
      version: update.version,
      date: update.date ?? "",
      body: update.body ?? "",
    };
  } catch (e) {
    console.debug("[updater] check failed:", e);
    throw e;
  }
}

export interface UpdateProgress {
  /** 累计已下载字节 */
  downloaded: number;
  /** 总字节数（未知时为 0） */
  contentLength: number;
  /** 0..1 */
  ratio: number;
}

export type UpdateProgressCallback = (p: UpdateProgress) => void;

/**
 * 下载并安装更新；安装后自动调用 relaunch 重启应用。
 * 返回更新后的版本号；无更新或失败时返回 null。
 */
export async function downloadAndInstallUpdate(
  onProgress?: UpdateProgressCallback,
): Promise<string | null> {
  try {
    const { check } = await import("@tauri-apps/plugin-updater");
    const { relaunch } = await import("@tauri-apps/plugin-process");
    const update = await check();
    if (!update) return null;
    let downloaded = 0;
    let contentLength = 0;
    await update.downloadAndInstall((event) => {
      switch (event.event) {
        case "Started":
          contentLength = event.data.contentLength ?? 0;
          break;
        case "Progress":
          downloaded += event.data.chunkLength;
          if (onProgress) {
            onProgress({
              downloaded,
              contentLength,
              ratio: contentLength > 0 ? downloaded / contentLength : 0,
            });
          }
          break;
        case "Finished":
          if (onProgress) onProgress({ downloaded, contentLength, ratio: 1 });
          break;
      }
    });
    await relaunch();
    return update.version;
  } catch (e) {
    console.error("[updater] downloadAndInstall failed:", e);
    return null;
  }
}
