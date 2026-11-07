import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { ensureModelSectionI18n } from "./registerModelSectionI18n";
import { Icon } from "../Icons";
import { Tooltip } from "../overlay/Tooltip";
import { Menu } from "../overlay/Menu";
import { useToast } from "../Toast";
import { useConfirm } from "../../hooks/useConfirm";
import { ConfirmDialog } from "../ConfirmDialog";
import type { ModelConfig, ProviderConfig } from "./modelSettings";
import {
  CONTEXT_WINDOW_OPTIONS,
  PROVIDER_PRESETS,
  THINKING_OPTIONS,
  createProvider,
  diffModelConfig,
  hasDuplicateProviderNames,
  normalizeModelConfig,
  removeProvider,
  updateProvider,
} from "./modelSettings";

/**
 * 模型配置传输层（desktop/webui 双端注入，同 OfficialAccountSection 的
 * GatewayTransport 模式）：
 * - desktop：`desktop/src/lib/modelTransport.ts` 包 Tauri 命令
 *   （get_model_config / set_model_config / switch_model）；
 * - webui：`webui/src/lib/panelApi.ts` 的 httpModelTransport 打
 *   `GET|POST /api/model/config` + `POST /api/model/switch`。
 * 后端语义两端一致：api_key 掩码返回、明文永不出后端。
 */
export interface ModelTransport {
  /** 拉取模型配置（apiKey 已由后端掩码） */
  getConfig(): Promise<ModelConfig>;
  /** 全量保存；掩码 apiKey 原样传回时后端回填真实 key */
  setConfig(config: ModelConfig): Promise<void>;
  /** 切换活跃模型（"provider/model" 或 provider 名），返回结果消息 */
  switchModel(name: string): Promise<string>;
}

/** 未知错误 → 可展示文本。message → string 本身 → fallback。 */
function formatError(e: unknown, fallback: string): string {
  if (typeof e === "string") return e || fallback;
  if (e instanceof Error) return e.message || fallback;
  if (e && typeof e === "object") {
    const msg = (e as { message?: unknown }).message;
    if (typeof msg === "string" && msg) return msg;
    const str = String(e);
    if (str && str !== "[object Object]") return str;
  }
  return fallback;
}

/** 字段行：label 在上、控件全宽。设置中心内容区限宽 max-w-2xl，
 *  基础信息组用两列网格排布，长字段（baseUrl/apiKey）独占一行。 */
function Field({ label, htmlFor, hint, children, className }: {
  label: string;
  htmlFor: string;
  hint?: string;
  children: React.ReactNode;
  className?: string;
}) {
  const labelEl = (
    <label htmlFor={htmlFor} className="block text-xs font-medium text-content-2">{label}</label>
  );
  return (
    <div className={`space-y-1 ${className ?? ""}`}>
      {hint ? <Tooltip content={hint}>{labelEl}</Tooltip> : labelEl}
      {children}
    </div>
  );
}

const inputClass =
  "w-full rounded border border-border bg-base px-2 py-1.5 text-sm text-content outline-none focus:border-primary";

export interface SettingsModelSectionProps {
  transport: ModelTransport;
}

export function SettingsModelSection({ transport }: SettingsModelSectionProps) {
  // settings.model 命名空间随本组件懒加载（bundle 预算回收），渲染前注册。
  ensureModelSectionI18n();
  const { t } = useTranslation();
  const { toast } = useToast();
  const { confirm, state: confirmState, handleResult } = useConfirm();
  const [modelConfig, setModelConfig] = useState<ModelConfig>({ defaultModel: "", activeModel: "", providers: [] });
  // 加载完成后的原始配置快照，用于检测 dirty
  const loadedRef = useRef<ModelConfig | null>(null);
  const [selectedProviderIdx, setSelectedProviderIdx] = useState(0);
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);
  const [customModel, setCustomModel] = useState("");
  const [addMenuOpen, setAddMenuOpen] = useState(false);
  const [manageOpen, setManageOpen] = useState(false);
  const [showKey, setShowKey] = useState(false);
  // 配置加载失败时表单没有可信初值可编辑，宁可整段换成错误态 + 重试。
  const [loadError, setLoadError] = useState<string | null>(null);

  useEffect(() => {
    loadModelConfig();
  }, []);

  // 切换 provider 时收回明文显示状态，避免把上一家正在看的明文状态带过去
  useEffect(() => {
    setShowKey(false);
  }, [selectedProviderIdx]);

  const loadModelConfig = async () => {
    try {
      const config = normalizeModelConfig(await transport.getConfig());
      setModelConfig(config);
      loadedRef.current = config;
      setLoadError(null);
      if (config.providers.length > 0) {
        const idx = config.providers.findIndex((p) => p.name === config.defaultModel);
        setSelectedProviderIdx(idx >= 0 ? idx : 0);
      }
    } catch (e) {
      console.warn("[SettingsModelSection] load config failed", e);
      setLoadError(formatError(e, t("error.loadFailed")));
    }
  };

  // dirty 检测：当前 config 与加载时的快照不同
  const isDirty = useMemo(() => {
    if (!loadedRef.current) return false;
    return JSON.stringify(modelConfig) !== JSON.stringify(loadedRef.current);
  }, [modelConfig]);

  // 未保存差异摘要，悬停“未保存”标签时可见
  const dirtyDetails = useMemo(() => {
    if (!loadedRef.current || !isDirty) return "";
    return diffModelConfig(loadedRef.current, modelConfig);
  }, [isDirty, modelConfig]);

  // name 重复校验
  const nameExists = useMemo(() => hasDuplicateProviderNames(modelConfig.providers), [modelConfig.providers]);

  const currentProvider = modelConfig.providers[selectedProviderIdx];

  // 后端按安全设计把已保存的 key 掩码成 "sk-a****7890"（首末4位，短 key 为 "****"）
  // 返回，明文永不出后端，所以"显示"只对用户本次新输入的值有意义；
  // 掩码态（含 "****" 标记）下隐藏眼睛按钮并给提示。
  const keyMasked = (currentProvider?.apiKey ?? "").includes("****");
  const effectiveShowKey = showKey && !keyMasked;

  // ── 添加菜单：外点 / Esc / 滚动关闭与焦点还原统一走 shared Menu ──
  const addButtonRef = useRef<HTMLButtonElement>(null);

  const handleAddProvider = (presetName?: string) => {
    // 去重：同名 provider 已存在则不重复添加，直接选中它
    if (presetName) {
      const existingIdx = modelConfig.providers.findIndex((p) => p.name === presetName);
      if (existingIdx >= 0) {
        setSelectedProviderIdx(existingIdx);
        return;
      }
    }
    const next = {
      ...modelConfig,
      providers: [...modelConfig.providers, createProvider(presetName)],
    };
    setModelConfig(next);
    setSelectedProviderIdx(next.providers.length - 1);
  };

  const pendingDeleteRef = useRef<number | null>(null);
  const handleDeleteProvider = async (idx: number) => {
    const provider = modelConfig.providers[idx];
    if (!provider) return;
    pendingDeleteRef.current = idx;
    const ok = await confirm({
      message: t("settings.deleteProvider", { name: provider.name }),
      danger: true,
    });
    if (!ok || pendingDeleteRef.current === null) {
      pendingDeleteRef.current = null;
      return;
    }
    const deleteIdx = pendingDeleteRef.current;
    pendingDeleteRef.current = null;
    const next = removeProvider(modelConfig, deleteIdx);
    setModelConfig(next);
    setSelectedProviderIdx(Math.min(selectedProviderIdx, Math.max(0, next.providers.length - 1)));
  };

  const handleProviderChange = (field: keyof ProviderConfig, value: string | string[] | number) => {
    if (!currentProvider) return;
    setModelConfig(updateProvider(modelConfig, selectedProviderIdx, field, value));
  };

  const handleAddCustomModel = (modelName: string) => {
    if (!currentProvider || !modelName.trim()) return;
    if (currentProvider.models.includes(modelName.trim())) return;
    handleProviderChange("models", [...currentProvider.models, modelName.trim()]);
  };

  const handleRemoveModel = (modelName: string) => {
    if (!currentProvider) return;
    const models = currentProvider.models.filter((m) => m !== modelName);
    setModelConfig((prev) => {
      let next = updateProvider(prev, selectedProviderIdx, "models", models);
      // 删掉的是当前选中模型时回落到列表首个，避免 model 悬空指向不存在的名字
      const active = prev.providers[selectedProviderIdx];
      if (active && active.model === modelName) {
        next = updateProvider(next, selectedProviderIdx, "model", models[0] ?? "");
      }
      return next;
    });
  };

  const saveConfig = async () => {
    if (nameExists) return; // 名称重复时不允许保存
    setSaving(true);
    try {
      const providers = modelConfig.providers.map((p) => ({
        ...p,
        apiKey: p.apiKey.includes("****") ? "" : p.apiKey, // 掩码不传回
      }));
      await transport.setConfig({
        defaultModel: modelConfig.defaultModel || (providers[0]?.name ?? ""),
        activeModel: currentProvider ? `${currentProvider.name}/${currentProvider.model}` : "",
        providers,
      });
      toast(t("settings.configSaved"), "success");
      // 保存后从后端重新加载，使内存状态与磁盘保持一致，避免往返字段差异导致 dirty。
      await loadModelConfig();
    } catch (e) {
      toast(t("settings.saveFailed", { error: formatError(e, t("error.operationFailed")) }), "error");
    } finally {
      setSaving(false);
    }
  };

  const handleSwitchModel = async () => {
    if (!currentProvider || !currentProvider.model) return;
    setTesting(true);
    try {
      const result = await transport.switchModel(`${currentProvider.name}/${currentProvider.model}`);
      toast(t("settings.switched", { result }), "success");
    } catch (e) {
      toast(t("settings.switchFailed", { error: formatError(e, t("error.operationFailed")) }), "error");
    } finally {
      setTesting(false);
    }
  };

  const handleSetDefault = () => {
    if (!currentProvider) return;
    setModelConfig({ ...modelConfig, defaultModel: currentProvider.name });
  };

  const isActiveProvider = (p: ProviderConfig) => modelConfig.activeModel === `${p.name}/${p.model}`;
  const isDefaultProvider = (p: ProviderConfig) => modelConfig.defaultModel === p.name;

  if (loadError) {
    return (
      <div className="flex flex-col items-center gap-3 py-12 text-center">
        <p className="text-sm text-danger">{t("settings.modelLoadFailed")}</p>
        <p className="max-w-md break-all text-xs text-muted">{loadError}</p>
        <button
          type="button"
          onClick={() => void loadModelConfig()}
          className="rounded border border-border bg-surface-2 px-3 py-1.5 text-xs text-content-2 transition-colors hover:border-primary hover:text-primary"
        >
          {t("settings.modelLoadRetry")}
        </button>
      </div>
    );
  }

  return (
    <div className="flex flex-col gap-5">
      <div className="flex flex-col gap-5 md:flex-row">
      {/* ── Provider 列表：窄列（master），标题 + 收敛的添加入口 ── */}
      <section className="shrink-0 md:w-56">
        <div className="mb-2 flex items-center justify-between">
          <h3 className="text-xs font-semibold uppercase tracking-wide text-muted">{t("settings.aiModel")}</h3>
          <div>
            <button
              ref={addButtonRef}
              type="button"
              onClick={() => setAddMenuOpen((v) => !v)}
              aria-haspopup="menu"
              aria-expanded={addMenuOpen}
              className="flex items-center gap-1 rounded border border-border bg-surface-2 px-2 py-1 text-xs text-content-2 transition-colors hover:border-primary hover:text-primary"
            >
              {t("settings.addProviderButton")}
            </button>
            <Menu
              open={addMenuOpen}
              onClose={() => setAddMenuOpen(false)}
              anchorRef={addButtonRef}
              anchorSide="bottom-end"
              label={t("settings.aiModel")}
              items={[
                // 已添加的预设在行尾标 ✓（点击仍可选中查看，handleAddProvider 内部去重）
                ...Object.keys(PROVIDER_PRESETS).map((name) => ({
                  id: `preset:${name}`,
                  label: name,
                  trailing: modelConfig.providers.some((p) => p.name === name)
                    ? <span aria-hidden="true" className="text-primary">✓</span>
                    : undefined,
                })),
                { type: "separator" as const },
                { id: "custom", label: t("settings.addCustom") },
              ]}
              onSelect={(id) => {
                handleAddProvider(id === "custom" ? undefined : id.slice("preset:".length));
              }}
            />
          </div>
        </div>

        {modelConfig.providers.length === 0 ? (
          <div className="rounded border border-dashed border-border p-5 text-center">
            <p className="text-sm text-content-2">{t("settings.noProviders")}</p>
            <p className="mt-1 text-xs text-muted/70">{t("settings.noProvidersHint")}</p>
          </div>
        ) : (
          <ul className="space-y-1">
            {modelConfig.providers.map((p, idx) => {
              const isSelected = idx === selectedProviderIdx;
              return (
                <li key={`${p.name}-${idx}`}>
                  <div
                    role="button"
                    tabIndex={0}
                    aria-pressed={isSelected}
                    onClick={() => setSelectedProviderIdx(idx)}
                    onKeyDown={(e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); setSelectedProviderIdx(idx); } }}
                    className={`group flex cursor-pointer items-center gap-2 rounded border px-2.5 py-2 transition-colors ${
                      isSelected
                        ? "border-primary bg-primary/10"
                        : "border-border bg-surface-2 hover:border-primary/50"
                    }`}
                    style={isSelected ? { borderLeft: "3px solid var(--color-primary)" } : { borderLeft: "3px solid transparent" }}
                  >
                    <div className="min-w-0 flex-1">
                      <div className={`flex items-center gap-1.5 text-sm truncate ${isSelected ? "text-primary font-medium" : "text-content"}`}>
                        <span>{p.name}</span>
                        {isActiveProvider(p) && (
                          <Tooltip content={t("settings.activeBadge")}>
                            <span
                              className="inline-flex items-center gap-1 rounded px-1 py-px text-[10px] font-normal"
                              style={{ background: "var(--color-success-light, rgba(34,197,94,0.15))", color: "var(--color-success)" }}
                            >
                              ● {t("settings.activeBadge")}
                            </span>
                          </Tooltip>
                        )}
                      </div>
                      <div className="text-xs text-muted truncate">{p.model || "—"}</div>
                    </div>
                    {isDefaultProvider(p) && (
                      <Tooltip content={t("settings.defaultBadge")}>
                        <span
                          className="shrink-0 rounded px-1.5 py-0.5 text-[10px]"
                          style={{ background: "var(--color-primary)", color: "#fff", opacity: 0.85 }}
                        >
                          ★ {t("settings.defaultBadge")}
                        </span>
                      </Tooltip>
                    )}
                    <Tooltip content={t("settings.deleteProvider", { name: p.name })}>
                      <button
                        type="button"
                        onClick={(e) => { e.stopPropagation(); handleDeleteProvider(idx); }}
                        onKeyDown={(e) => e.stopPropagation()}
                        className="shrink-0 p-1 text-muted opacity-0 transition-opacity hover:text-danger focus-visible:opacity-100 group-hover:opacity-100"
                        aria-label={t("settings.deleteProvider", { name: p.name })}
                      >
                        <Icon name="trash" size={12} />
                      </button>
                    </Tooltip>
                  </div>
                </li>
              );
            })}
          </ul>
        )}
      </section>

      {/* ── 选中 Provider 详情：右侧主区，表单两列网格 ── */}
      {currentProvider && (
        <section className="min-w-0 flex-1 space-y-4 rounded-lg border border-border bg-surface-2 p-4">
          <div className="flex items-center justify-between gap-2">
            <h4 className="truncate text-sm font-semibold text-content">{currentProvider.name}</h4>
            <Tooltip content={t("settings.switchHint")}>
              <button
                type="button"
                onClick={handleSwitchModel}
                disabled={testing || !currentProvider.model}
                className="flex shrink-0 items-center gap-1 rounded border border-primary/40 px-2 py-1 text-xs text-primary transition-colors hover:bg-primary/10 disabled:cursor-not-allowed disabled:opacity-50"
              >
                <Icon name="refresh" size={12} />
                {testing ? t("settings.switching") : t("settings.switchModel")}
              </button>
            </Tooltip>
          </div>

          {/* 基本信息：两列网格，baseUrl 独占一行 */}
          <div className="space-y-3">
            <h5 className="text-[10px] font-semibold uppercase tracking-wide text-muted/70">{t("settings.groupBasic")}</h5>
            <div className="grid gap-x-4 gap-y-3 sm:grid-cols-2">
            <Field label={t("settings.name")} htmlFor="provider-name">
              <input
                id="provider-name"
                value={currentProvider.name}
                onChange={(e) => handleProviderChange("name", e.target.value)}
                className={`${inputClass} ${nameExists ? "border-danger" : ""}`}
              />
              {nameExists && (
                <div className="flex items-center gap-1.5 text-xs" style={{ color: "var(--color-danger)" }}>
                  <span aria-hidden="true"><Icon name="alert" size={12} /></span>
                  {t("settings.nameExists")}
                </div>
              )}
            </Field>
            <Field label={t("settings.kind")} htmlFor="provider-kind">
              <select
                id="provider-kind"
                value={currentProvider.kind}
                onChange={(e) => handleProviderChange("kind", e.target.value)}
                className={inputClass}
              >
                <option value="openai">{t("settings.kindOpenai")}</option>
                <option value="claude">{t("settings.kindClaude")}</option>
              </select>
            </Field>
            <Field label={t("settings.baseUrl")} htmlFor="provider-base-url" className="sm:col-span-2">
              <input
                id="provider-base-url"
                value={currentProvider.baseUrl}
                onChange={(e) => handleProviderChange("baseUrl", e.target.value)}
                className={`${inputClass} font-mono text-xs`}
              />
            </Field>
            <Field label={t("settings.contextWindow")} htmlFor="provider-context-window" hint={t("settings.contextWindowHint")}>
              <select
                id="provider-context-window"
                value={currentProvider.contextWindow ?? 0}
                onChange={(e) => handleProviderChange("contextWindow", parseInt(e.target.value))}
                className={inputClass}
              >
                {CONTEXT_WINDOW_OPTIONS.map((opt) => (
                  <option key={opt.value} value={opt.value}>{t(opt.labelKey)}</option>
                ))}
              </select>
            </Field>
            </div>
          </div>

          {/* 鉴权：apiKey 独占一行，env 引用独占一行 */}
          <div className="space-y-3 border-t border-border pt-3">
            <h5 className="text-[10px] font-semibold uppercase tracking-wide text-muted/70">{t("settings.groupAuth")}</h5>
            <Field label={t("settings.apiKey")} htmlFor="provider-api-key">
              <div className="relative">
                <input
                  id="provider-api-key"
                  type={keyMasked || effectiveShowKey ? "text" : "password"}
                  value={currentProvider.apiKey}
                  onChange={(e) => handleProviderChange("apiKey", e.target.value)}
                  onFocus={(e) => {
                    // 掩码态聚焦时全选，用户直接输入即整体替换，而不是 append 到掩码串后面。
                    // 鼠标点击会在 focus 之后才落光标，延迟一帧再选才能保住全选。
                    if (keyMasked) {
                      const el = e.currentTarget;
                      setTimeout(() => el.select(), 0);
                    }
                  }}
                  placeholder="sk-..."
                  className={`${inputClass} pr-8 font-mono text-xs`}
                />
                {/* 掩码态（含 "****" 标记）下没有可回显的明文，不渲染切换按钮——
                    点了也只能看到首末几位之间的星号，等于误导。 */}
                {!keyMasked && currentProvider.apiKey && (
                  <Tooltip
                    content={effectiveShowKey ? t("settings.hideApiKey") : t("settings.showApiKey")}
                    wrapperClassName="absolute right-1.5 top-1/2 -translate-y-1/2"
                  >
                    <button
                      type="button"
                      onClick={() => setShowKey((v) => !v)}
                      aria-label={effectiveShowKey ? t("settings.hideApiKey") : t("settings.showApiKey")}
                      aria-pressed={effectiveShowKey}
                      className="rounded p-1 font-mono text-[10px] text-muted hover:text-content"
                    >
                      {effectiveShowKey ? "abc" : "***"}
                    </button>
                  </Tooltip>
                )}
              </div>
              {keyMasked && (
                <div className="text-xs text-muted">{t("settings.apiKeySavedHint")}</div>
              )}
            </Field>
            <Field label={t("settings.apiKeyEnvLabel")} htmlFor="provider-api-key-env">
              <input
                id="provider-api-key-env"
                value={currentProvider.apiKeyEnv || ""}
                onChange={(e) => handleProviderChange("apiKeyEnv", e.target.value)}
                placeholder={t("settings.apiKeyEnvPlaceholder")}
                className={`${inputClass} font-mono text-xs`}
              />
              {currentProvider.apiKeyEnv && (
                <div className="flex items-center gap-1.5 text-xs"
                  style={{ color: currentProvider.apiKeyResolved ? "var(--color-success)" : "var(--color-warning)" }}>
                  <span aria-hidden="true">
                    <Icon name={currentProvider.apiKeyResolved ? "check" : "alert"} size={12} />
                  </span>
                  <span>
                    {currentProvider.apiKeyResolved
                      ? t("settings.apiKeyEnvResolved", { var: currentProvider.apiKeyEnv })
                      : t("settings.apiKeyEnvMissing", { var: currentProvider.apiKeyEnv })}
                  </span>
                </div>
              )}
            </Field>
          </div>

          {/* 模型 */}
          <div className="space-y-3 border-t border-border pt-3">
            <h5 className="text-[10px] font-semibold uppercase tracking-wide text-muted/70">{t("settings.groupModels")}</h5>
            <div className="grid gap-x-4 gap-y-3 sm:grid-cols-2">
            <Field label={t("settings.thinking")} htmlFor="provider-thinking" hint={t("settings.thinkingHint")}>
              <select
                id="provider-thinking"
                value={currentProvider.thinking ?? ""}
                onChange={(e) => handleProviderChange("thinking", e.target.value)}
                className={inputClass}
              >
                {THINKING_OPTIONS.map((opt) => (
                  <option key={opt.value} value={opt.value}>{t(opt.labelKey)}</option>
                ))}
              </select>
            </Field>
            <Field label={t("settings.groupModels")} htmlFor="provider-model">
              <select
                id="provider-model"
                value={currentProvider.model}
                onChange={(e) => handleProviderChange("model", e.target.value)}
                className={inputClass}
              >
                {!currentProvider.models.includes(currentProvider.model) && (
                  <option value={currentProvider.model}>{currentProvider.model || t("settings.modelPlaceholder")}</option>
                )}
                {currentProvider.models.map((m) => (
                  <option key={m} value={m}>{m}</option>
                ))}
              </select>
            </Field>
            </div>

            {/* 模型管理：增删模型名，收进折叠区避免平铺 chips 挤占表单 */}
            <div>
              <button
                type="button"
                onClick={() => setManageOpen((v) => !v)}
                aria-expanded={manageOpen}
                className="flex w-full items-center gap-1 rounded px-0.5 py-0.5 text-xs text-muted transition-colors hover:text-content"
              >
                <Icon name={manageOpen ? "chevronDown" : "chevronRight"} size={12} />
                {t("settings.manageModels", { count: currentProvider.models.length })}
              </button>
              {manageOpen && (
                <div className="mt-2 space-y-2">
                  {currentProvider.models.length === 0 && (
                    <p className="text-xs text-muted/70">{t("settings.noModelsHint")}</p>
                  )}
                  <div className="flex flex-wrap gap-1.5">
                    {currentProvider.models.map((m) => (
                      <span
                        key={m}
                        className={`inline-flex items-center gap-1 rounded border px-2 py-1 text-xs transition-colors ${
                          currentProvider.model === m
                            ? "border-primary bg-primary/10 text-primary"
                            : "border-border bg-base text-muted"
                        }`}
                      >
                        {m}
                        <button
                          type="button"
                          onClick={() => handleRemoveModel(m)}
                          aria-label={t("settings.removeModel", { model: m })}
                          className="text-muted hover:text-danger"
                        >
                          <Icon name="close" size={11} />
                        </button>
                      </span>
                    ))}
                  </div>
                  <div className="flex gap-2">
                    <input
                      value={customModel}
                      onChange={(e) => setCustomModel(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === "Enter" && customModel.trim() && !e.nativeEvent.isComposing) {
                          handleAddCustomModel(customModel);
                          setCustomModel("");
                        }
                      }}
                      placeholder={t("settings.customModelPlaceholder")}
                      aria-label={t("settings.customModelPlaceholder")}
                      className={`${inputClass} flex-1`}
                    />
                    <button
                      type="button"
                      onClick={() => {
                        if (customModel.trim()) { handleAddCustomModel(customModel); setCustomModel(""); }
                      }}
                      className="shrink-0 rounded border border-border px-3 text-xs text-muted transition-colors hover:text-content"
                    >
                      {t("common.add")}
                    </button>
                  </div>
                </div>
              )}
            </div>
          </div>
        </section>
      )}
      </div>

      {/* ── 底部操作条：sticky 贴住滚动区底，dirty 状态就地可见 ── */}
      {currentProvider && (
        <div className="sticky bottom-0 -mx-8 -mb-6 mt-4 border-t border-border bg-surface px-8 py-3">
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={handleSetDefault}
              className={`shrink-0 rounded border px-2.5 py-1.5 text-xs transition-colors ${
                isDefaultProvider(currentProvider)
                  ? "cursor-default border-primary bg-primary/10 text-primary"
                  : "border-border text-muted hover:text-content"
              }`}
            >
              {isDefaultProvider(currentProvider) ? t("settings.currentDefault") : t("settings.setCurrent")}
            </button>
            {isDirty && (
              <div className="min-w-0 flex-1">
                <Tooltip content={dirtyDetails}>
                  <span
                    className="block truncate text-right text-xs cursor-help"
                    style={{ color: "var(--color-warning)" }}
                  >
                    {t("settings.unsavedChanges")}
                  </span>
                </Tooltip>
              </div>
            )}
            <Tooltip content={t("settings.saveHint")}>
              <button
                type="button"
                onClick={saveConfig}
                disabled={saving || nameExists}
                className="shrink-0 rounded px-4 py-1.5 text-xs font-medium text-white disabled:cursor-not-allowed disabled:opacity-50"
                style={{ background: "var(--color-primary)" }}
              >
                {saving ? t("settings.saving") : t("settings.saveConfig")}
              </button>
            </Tooltip>
          </div>
        </div>
      )}
      <ConfirmDialog state={confirmState} onResult={handleResult} />
    </div>
  );
}
