import type { GitInfo, GitStatus, GitDiscardResult } from "@dtcloud/shared-ui/types/git";
import type { SearchResult } from "@dtcloud/shared-ui/types/search";
import type { PanelStreamEvent } from "@dtcloud/shared-ui/types/review";
import type { GitTransport } from "@dtcloud/shared-ui/components/panels/GitPanel";
import type { DiffTransport } from "@dtcloud/shared-ui/components/panels/DiffPanel";
import type { ReviewTransport } from "@dtcloud/shared-ui/components/panels/ReviewPanel";
import type { RulesTransport, RuleFile } from "@dtcloud/shared-ui/components/panels/RulesPanel";
import type { MemoriesTransport, MemoryEntry } from "@dtcloud/shared-ui/components/panels/MemoriesPanel";
import type {
  AutomationsTransport,
  AutomationRecord,
  AutomationRunRecord,
} from "@dtcloud/shared-ui/components/panels/AutomationsPanel";
import type { GatewayTransport } from "@dtcloud/shared-ui/components/settings/OfficialAccountSection";
import type { ModelTransport } from "@dtcloud/shared-ui/components/settings/SettingsModelSection";

// 面板区 HTTP 适配层：与 desktop 的 Tauri 命令一一对应，
// 共享面板组件（Git/Diff/Review）经 transport 注入复用。

async function jsonFetch<T>(url: string, init?: RequestInit): Promise<T> {
  const response = await fetch(url, { credentials: "include", ...init });
  if (!response.ok) {
    const body = await response.json().catch(() => null) as { error?: string } | null;
    throw new Error(body?.error ?? `${url}: HTTP ${response.status}`);
  }
  return response.json() as Promise<T>;
}

async function postJson<T>(url: string, body: unknown): Promise<T> {
  return jsonFetch<T>(url, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
  });
}

export const httpGitTransport: GitTransport = {
  info: () => jsonFetch<GitInfo>("/api/git/info"),
  status: () => jsonFetch<GitStatus>("/api/git/status"),
  diff: (path) =>
    jsonFetch<{ diff: string }>(`/api/git/diff?path=${encodeURIComponent(path)}`)
      .then((data) => data.diff ?? ""),
  stage: (paths) => postJson("/api/git/stage", { paths }),
  unstage: (paths) => postJson("/api/git/unstage", { paths }),
  discard: (paths) => postJson<GitDiscardResult>("/api/git/discard", { paths }),
  commit: (message) => postJson("/api/git/commit", { message }),
  // push/pull 不提供：网络凭证不宜走 HTTP（desktop 专属）
};

export const httpDiffTransport: DiffTransport = {
  status: httpGitTransport.status,
  diff: httpGitTransport.diff,
  stage: httpGitTransport.stage,
  discard: httpGitTransport.discard,
};

/** 行级内容搜索（/api/search 行级端点）。 */
export async function searchProjectContent(
  query: string,
  options: { caseSensitive?: boolean; regexMode?: boolean } = {},
  signal?: AbortSignal,
): Promise<SearchResult[]> {
  const params = new URLSearchParams({ q: query });
  if (options.caseSensitive) params.set("case", "1");
  if (options.regexMode) params.set("regex", "1");
  const data = await jsonFetch<{ results?: SearchResult[] }>(
    `/api/search?${params.toString()}`,
    { signal },
  );
  return data.results ?? [];
}

/**
 * AI 审查 SSE 适配：POST /api/review，解析 text/event-stream 帧并映射为
 * PanelStreamEvent（与 desktop 的 review-event 契约一致）。
 * 响应头到达即 resolve（返回清理函数）；事件流在后台消费，
 * 中断/网络错误经 onEvent(error) 上报。清理函数中断请求——
 * 服务端收到断开后经 CancellationToken 取消在途 LLM 调用。
 */
export async function startReviewStream(
  paths: string[],
  onEvent: (event: PanelStreamEvent) => void,
): Promise<() => void> {
  const controller = new AbortController();
  const response = await fetch("/api/review", {
    method: "POST",
    credentials: "include",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ paths }),
    signal: controller.signal,
  });
  if (!response.ok || !response.body) {
    const body = await response.json().catch(() => null) as { error?: string } | null;
    throw new Error(body?.error ?? `review: HTTP ${response.status}`);
  }
  const reader = response.body.getReader();
  const decoder = new TextDecoder();
  const pump = (async () => {
    let buffer = "";
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      buffer += decoder.decode(value, { stream: true });
      let boundary;
      while ((boundary = buffer.indexOf("\n\n")) !== -1) {
        const frame = buffer.slice(0, boundary);
        buffer = buffer.slice(boundary + 2);
        let eventType = "message";
        const dataLines: string[] = [];
        for (const line of frame.split("\n")) {
          if (line.startsWith("event:")) eventType = line.slice(6).trim();
          else if (line.startsWith("data:")) dataLines.push(line.slice(5).replace(/^ /, ""));
        }
        if (eventType !== "message" || dataLines.length > 0) {
          onEvent({ event_type: eventType, data: dataLines.join("\n") });
        }
      }
    }
  })();
  pump.catch((error: unknown) => {
    if ((error as Error).name === "AbortError") return;
    onEvent({ event_type: "error", data: (error as Error).message || "review stream aborted" });
  });
  return () => controller.abort();
}

export const httpReviewTransport: ReviewTransport = {
  start: startReviewStream,
};

// 规则文件管理：serve /api/rules*（root 缺省为进程 cwd，webui 不传；
// create 重名 409 经 Error.message 透出给共享面板 toast）。
export const httpRulesTransport: RulesTransport = {
  list: () => jsonFetch<{ rules?: RuleFile[] }>("/api/rules").then((data) => data.rules ?? []),
  create: (name, content) => postJson<void>("/api/rules", { name, content }),
  save: (path, content) => postJson<void>("/api/rules/save", { path, content }),
  delete: (path) => postJson<void>("/api/rules/delete", { path }),
};

// 记忆条目管理：serve /api/memories*（set 语义为新增或覆盖）。
export const httpMemoriesTransport: MemoriesTransport = {
  list: () => jsonFetch<{ memories?: MemoryEntry[] }>("/api/memories").then((data) => data.memories ?? []),
  set: (key, value) => postJson<void>("/api/memories", { key, value }),
  delete: (key) => postJson<void>("/api/memories/delete", { key }),
};

// daemon automations 管理：/daemon/automation*（daemon --http 面，session
// cookie 鉴权；PATCH/DELETE 不走 postJson，直接 jsonFetch 指定 method）。
export const httpAutomationsTransport: AutomationsTransport = {
  list: () =>
    jsonFetch<{ automations?: AutomationRecord[] }>("/daemon/automation").then(
      (data) => data.automations ?? [],
    ),
  create: (input) => postJson<{ automation: AutomationRecord }>("/daemon/automation", input).then((d) => d.automation),
  patch: (id, patch) =>
    jsonFetch<{ automation: AutomationRecord }>(`/daemon/automation/${encodeURIComponent(id)}`, {
      method: "PATCH",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(patch),
    }).then((d) => d.automation),
  remove: (id) =>
    jsonFetch<{ deleted?: boolean }>(`/daemon/automation/${encodeURIComponent(id)}`, {
      method: "DELETE",
    }).then(() => undefined),
  runs: (id, limit = 50) =>
    jsonFetch<{ runs?: AutomationRunRecord[] }>(
      `/daemon/automation/${encodeURIComponent(id)}/runs?limit=${limit}`,
    ).then((data) => data.runs ?? []),
};

// 公众号激活（免费通道配额绑定）：serve /api/gateway/* 适配层。
export const httpGatewayTransport: GatewayTransport = {
  fetchQrCode: () => jsonFetch("/api/gateway/qrcode"),
  fetchActivation: () => jsonFetch("/api/gateway/activation"),
};

// 模型/Provider 管理（设置中心「模型」分区）：serve /api/model/* 适配层。
// 与 desktop 的 tauriModelTransport（desktop/src/lib/modelTransport.ts）同契约。
export const httpModelTransport: ModelTransport = {
  getConfig: () => jsonFetch("/api/model/config"),
  setConfig: (config) => postJson("/api/model/config", config),
  switchModel: (name) => postJson<{ message?: string }>("/api/model/switch", { model: name })
    .then((data) => data.message ?? ""),
};


// 子代理运行态（15.3b）：serve `/api/subagents*`（session cookie 鉴权）。
import type { SubagentsTransport } from "@dtcloud/shared-ui/components/panels/SubagentsPanel";
import type { SubagentSnapshotView } from "@dtcloud/shared-ui/components/panels/SubagentsPanel";

export const httpSubagentsTransport: SubagentsTransport = {
  list: () =>
    jsonFetch<{ subagents?: SubagentSnapshotView[] }>("/api/subagents").then(
      (data) => data.subagents ?? [],
    ),
  cancel: (id: string) =>
    jsonFetch<{ cancelled?: boolean }>("/api/subagents/cancel", {
      method: "POST",
      body: JSON.stringify({ id }),
    }).then((data) => data.cancelled === true),
};
