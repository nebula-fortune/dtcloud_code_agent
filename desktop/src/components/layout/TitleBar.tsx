import { useState, useEffect } from "react";
import { useTranslation } from "react-i18next";
import { Icon } from "../common/Icons";
import { useTheme } from "../../hooks/useTheme";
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
  model?: string;
}

export function TitleBar({ mode, onModeChange, model }: TitleBarProps) {
  const { t } = useTranslation();
  const { theme, toggleTheme } = useTheme();
  const [projectName, setProjectName] = useState("");
  const [currentModel, setCurrentModel] = useState(model || "");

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
      className="flex items-center gap-3 px-4 h-12 bg-surface-2 border-b border-border shrink-0 select-none"
      data-tauri-drag-region
    >
      {/* Logo */}
      <div className="flex items-center gap-2 shrink-0" data-tauri-drag-region>
        <img
          src="/icons/icon.png"
          alt="DTCloud"
          className="w-7 h-7 rounded"
          onError={(e) => {
            (e.target as HTMLImageElement).style.display = "none";
          }}
        />
        <span className="text-sm font-bold text-content" data-tauri-drag-region>
          {t("app.name")}
        </span>
        {projectName && (
          <span className="text-xs text-muted" data-tauri-drag-region>
            — {projectName}
          </span>
        )}
      </div>

      {/* Mode toggle */}
      <div className="flex items-center gap-0.5 bg-base rounded p-0.5 ml-2">
        <button
          onClick={() => onModeChange("build")}
          className={`px-3 py-1 rounded text-xs font-medium transition-colors ${
            mode === "build" ? "text-white" : "text-muted hover:text-content"
          }`}
          style={mode === "build" ? { background: "var(--color-success)" } : undefined}
        >
          {t("app.mode.build")}
        </button>
        <button
          onClick={() => onModeChange("plan")}
          className={`px-3 py-1 rounded text-xs font-medium transition-colors ${
            mode === "plan" ? "text-white" : "text-muted hover:text-content"
          }`}
          style={mode === "plan" ? { background: "var(--color-warning)" } : undefined}
        >
          {t("app.mode.plan")}
        </button>
      </div>

      {currentModel && (
        <span className="text-xs px-2 py-0.5 rounded bg-surface-3 text-muted shrink-0">
          {currentModel}
        </span>
      )}

      {/* Right side: theme + window controls */}
      <div className="ml-auto flex items-center gap-1">
        <button
          onClick={toggleTheme}
          className="p-1.5 rounded text-muted hover:text-content hover:bg-surface-3 transition-colors"
          title={t("titleBar.toggleTheme")}
          aria-label={t("titleBar.toggleTheme")}
        >
          <Icon name={theme === "dark" ? "sun" : "moon"} size={18} />
        </button>

        <div className="flex items-center ml-2">
          <button
            onClick={windowMinimize}
            className="w-8 h-8 flex items-center justify-center text-muted hover:bg-surface-3 transition-colors"
            title={t("titleBar.minimize")}
            aria-label={t("titleBar.minimize")}
          >
            <svg width="12" height="12" viewBox="0 0 12 12">
              <rect y="5" width="12" height="2" fill="currentColor" />
            </svg>
          </button>
          <button
            onClick={windowToggleMaximize}
            className="w-8 h-8 flex items-center justify-center text-muted hover:bg-surface-3 transition-colors"
            title={t("titleBar.maximize")}
            aria-label={t("titleBar.maximize")}
          >
            <svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.5">
              <rect x="1" y="1" width="10" height="10" />
            </svg>
          </button>
          <button
            onClick={windowClose}
            className="w-8 h-8 flex items-center justify-center text-muted hover:bg-danger hover:text-white transition-colors"
            title={t("titleBar.close")}
            aria-label={t("titleBar.close")}
          >
            <svg width="12" height="12" viewBox="0 0 12 12">
              <line x1="1" y1="1" x2="11" y2="11" stroke="currentColor" strokeWidth="1.5" />
              <line x1="11" y1="1" x2="1" y2="11" stroke="currentColor" strokeWidth="1.5" />
            </svg>
          </button>
        </div>
      </div>
    </header>
  );
}
