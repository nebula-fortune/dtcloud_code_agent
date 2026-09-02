import type { Page } from "@playwright/test";

export interface TauriCall {
  cmd: string;
  args: Record<string, unknown>;
}

export async function installTauriMock(page: Page) {
  await page.addInitScript(() => {
    localStorage.setItem("dtcloud-language", "zh-CN");
    localStorage.setItem("dtcloud-last-update-check", String(Date.now()));

    const callbacks = new Map<number, (payload: unknown) => void>();
    const eventHandlers = new Map<string, number>();
    let callbackId = 0;
    let eventId = 0;
    let projectPath = "";
    const calls: Array<{ cmd: string; args: Record<string, unknown> }> = [];

    const state = {
      calls,
      emit(event: string, payload: unknown) {
        const handlerId = eventHandlers.get(event);
        if (handlerId !== undefined) callbacks.get(handlerId)?.({ event, payload, id: eventId });
      },
    };

    Object.assign(window, { __DT_E2E__: state, __TAURI_EVENT_PLUGIN_INTERNALS__: { unregisterListener() {} } });
    Object.assign(window, {
      __TAURI_INTERNALS__: {
        metadata: {
          currentWindow: { label: "main" },
          currentWebview: { label: "main" },
        },
        transformCallback(callback: (payload: unknown) => void) {
          const id = ++callbackId;
          callbacks.set(id, callback);
          return id;
        },
        unregisterCallback(id: number) {
          callbacks.delete(id);
        },
        convertFileSrc(path: string) {
          return path;
        },
        async invoke(cmd: string, args: Record<string, unknown> = {}) {
          calls.push({ cmd, args });
          if (cmd === "plugin:event|listen") {
            eventHandlers.set(String(args.event), Number(args.handler));
            return ++eventId;
          }
          if (cmd === "plugin:event|unlisten") return null;
          if (cmd === "plugin:dialog|open") return "/workspace/demo";
          if (cmd === "get_project_path") return projectPath;
          if (cmd === "set_project_path") {
            projectPath = String(args.path);
            return projectPath;
          }
          if (cmd === "list_directory") {
            return [
              { name: "src", path: "/workspace/demo/src", is_dir: true },
              { name: "README.md", path: "/workspace/demo/README.md", is_dir: false },
            ];
          }
          if (cmd === "read_file") return "# Demo project\n\nInitial content.\n";
          if (cmd === "git_info") {
            return {
              branch: "master",
              commits: [
                { hash: "a1b2c3d", message: "初始提交", author: "e2e", date: "2026-09-01" },
              ],
            };
          }
          if (cmd === "git_commit") return null;
          if (cmd === "chat_pending_turn") return null;
          if (cmd === "get_model_config") return { defaultModel: "", providers: [] };
          if (cmd === "qa_lookup") return null;
          if (cmd === "workspace_fingerprint") return "e2e-workspace";
          return null;
        },
      },
    });
  });
}

export async function tauriCalls(page: Page): Promise<TauriCall[]> {
  return page.evaluate(() => (
    (window as unknown as { __DT_E2E__: { calls: TauriCall[] } }).__DT_E2E__.calls
  ));
}
