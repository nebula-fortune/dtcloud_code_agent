import { useState, useEffect } from "react";
import { useTranslation } from "react-i18next";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { Tooltip } from "@dtcloud/shared-ui/components/overlay/Tooltip";
import { useTheme } from "@dtcloud/shared-ui/hooks/useTheme";
import { formatShortcut } from "@dtcloud/shared-ui/shell/shortcuts";
import {
  windowMinimize,
  windowToggleMaximize,
  windowClose,
  tauriGetProjectPath,
  tauriGetModelConfig,
  onModelChanged,
} from "../../lib/tauri";
import type { AppMode } from "../../types";
import { projectNameFromPath } from "./titleBarUtils";

interface TitleBarProps {
  mode: AppMode;
  onModeChange: (mode: AppMode) => void;
  compact?: boolean;
  onOpenCommandPalette?: () => void;
  onToggleChat?: () => void;
  chatVisible?: boolean;
}

export function TitleBar({ mode, onModeChange, compact = false, onOpenCommandPalette, onToggleChat, chatVisible = true }: TitleBarProps) {
  const { t } = useTranslation();
  const { resolvedTheme, toggleTheme } = useTheme();
  const [projectName, setProjectName] = useState("");
  // 初始为空：模型名一律来自后端持久化配置（fetchModel），不接受硬编码初始值，
  // 避免多 provider 配置下先闪一个错误名字再跳变。
  const [currentModel, setCurrentModel] = useState("");

  // 拉取当前激活模型并刷新显示（切换模型后也会被调用）
  const fetchModel = () => {
    tauriGetModelConfig()
      .then((config) => {
        const provider = config.providers.find((p) => p.name === config.defaultModel);
        if (provider) {
          setCurrentModel(`${provider.name}/${provider.model}`);
        } else {
          setCurrentModel(config.defaultModel || "");
        }
      })
      .catch(() => {});
  };

  useEffect(() => {
    tauriGetProjectPath()
      .then((p) => {
        setProjectName(projectNameFromPath(p));
      })
      .catch(() => {});
    fetchModel();
    // 订阅后端 model-changed 事件：set_model_config / switch_model 后实时刷新
    const promise = onModelChanged(() => fetchModel());
    return () => {
      promise.then((unlisten) => unlisten());
    };
  }, []);

  return (
    <header
      className={`flex h-12 shrink-0 select-none items-center border-b border-border bg-surface ${compact ? "gap-1.5 px-2" : "gap-3 px-3"}`}
      data-layout={compact ? "compact" : "comfortable"}
      data-tauri-drag-region
    >
      {/* Logo */}
      <div className="flex min-w-0 shrink-0 items-center gap-2" data-tauri-drag-region>
        {/* 与任务栏/安装包共用同一份品牌图标（public/icons/icon.png，源自 src-tauri/icons） */}
        <img src="/icons/icon.png" alt="" aria-hidden="true" className="h-7 w-7" />
        <span className="text-sm font-semibold text-content" data-tauri-drag-region>DTCode</span>
        {projectName && !compact && (
          <span className="max-w-48 truncate border-l border-border pl-2 text-xs text-muted" data-tauri-drag-region>
            {projectName}
          </span>
        )}
      </div>

      {/* Mode toggle：激活态用 primary 高亮（bg-primary-light + text-primary +
          semibold），与 ActivityBar 选中态同一视觉语言；纯灰底看不出当前模式。 */}
      <div className={`${compact ? "ml-0" : "ml-2"} flex items-center gap-0.5 rounded-md border border-border bg-base p-0.5`} role="group" aria-label={t("app.modeLabel")}>
        <button
          onClick={() => onModeChange("build")}
          aria-pressed={mode === "build"}
          className={`rounded px-2.5 py-1 text-xs transition-colors ${
            mode === "build" ? "bg-primary-light font-semibold text-primary" : "font-medium text-muted hover:text-content"
          }`}
        >
          {t("app.mode.build")}
        </button>
        <button
          onClick={() => onModeChange("plan")}
          aria-pressed={mode === "plan"}
          className={`rounded px-2.5 py-1 text-xs transition-colors ${
            mode === "plan" ? "bg-primary-light font-semibold text-primary" : "font-medium text-muted hover:text-content"
          }`}
        >
          {t("app.mode.plan")}
        </button>
      </div>

      {currentModel && !compact && (
        <Tooltip content={currentModel}>
          <span className="max-w-64 shrink-0 truncate rounded border border-border bg-base px-2 py-0.5 font-mono text-xs text-muted">
            {currentModel}
          </span>
        </Tooltip>
      )}

      {!compact && onOpenCommandPalette && (
        <button
          type="button"
          onClick={onOpenCommandPalette}
          className="mx-auto flex h-8 min-w-0 max-w-sm flex-1 items-center gap-2 rounded-md border border-border bg-base px-2.5 text-xs text-muted hover:border-border-light hover:text-content"
        >
          <Icon name="search" size={15} />
          <span className="truncate">{t("app.commandHint")}</span>
          <kbd className="ml-auto rounded border border-border bg-surface-2 px-1.5 py-0.5 font-mono text-xs">{formatShortcut("mod+p")}</kbd>
        </button>
      )}

      {/* Right side: chat toggle + theme + window controls（图标按钮的提示统一走 shared Tooltip，不再用原生 title） */}
      <div className="ml-auto flex items-center gap-1">
        {onToggleChat && !compact && (
          <Tooltip content={chatVisible ? t("titleBar.hideChat") : t("titleBar.showChat")} side="bottom">
            <button
              onClick={onToggleChat}
              className={`grid h-8 w-8 place-items-center rounded-md ${chatVisible ? "bg-primary-light text-primary" : "text-muted hover:bg-surface-3 hover:text-content"}`}
              aria-label={chatVisible ? t("titleBar.hideChat") : t("titleBar.showChat")}
              aria-pressed={chatVisible}
            >
              <Icon name="chat" size={18} />
            </button>
          </Tooltip>
        )}
        <Tooltip content={t("titleBar.toggleTheme")} side="bottom">
          <button
            onClick={toggleTheme}
            className="grid h-8 w-8 place-items-center rounded-md text-muted hover:bg-surface-3 hover:text-content"
            aria-label={t("titleBar.toggleTheme")}
          >
            <Icon name={resolvedTheme === "dark" ? "sun" : "moon"} size={18} />
          </button>
        </Tooltip>

        <div className="ml-1 flex items-center border-l border-border pl-1">
          <Tooltip content={t("titleBar.minimize")} side="bottom">
            <button
              onClick={windowMinimize}
              className="flex h-8 w-9 items-center justify-center rounded text-muted hover:bg-surface-3 hover:text-content"
              aria-label={t("titleBar.minimize")}
            >
              <svg width="12" height="12" viewBox="0 0 12 12">
                <rect y="5" width="12" height="2" fill="currentColor" />
              </svg>
            </button>
          </Tooltip>
          <Tooltip content={t("titleBar.maximize")} side="bottom">
            <button
              onClick={windowToggleMaximize}
              className="flex h-8 w-9 items-center justify-center rounded text-muted hover:bg-surface-3 hover:text-content"
              aria-label={t("titleBar.maximize")}
            >
              <svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.5">
                <rect x="1" y="1" width="10" height="10" />
              </svg>
            </button>
          </Tooltip>
          <Tooltip content={t("titleBar.close")} side="bottom">
            <button
              onClick={windowClose}
              className="flex h-8 w-9 items-center justify-center rounded text-muted hover:bg-danger hover:text-white"
              aria-label={t("titleBar.close")}
            >
              <svg width="12" height="12" viewBox="0 0 12 12">
                <line x1="1" y1="1" x2="11" y2="11" stroke="currentColor" strokeWidth="1.5" />
                <line x1="11" y1="1" x2="1" y2="11" stroke="currentColor" strokeWidth="1.5" />
              </svg>
            </button>
          </Tooltip>
        </div>
      </div>
    </header>
  );
}
