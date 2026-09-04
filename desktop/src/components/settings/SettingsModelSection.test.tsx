import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ToastProvider } from "../common/Toast";
import { SettingsModelSection } from "./SettingsModelSection";
import { tauriGetModelConfig, tauriSetModelConfig, tauriSwitchModel } from "../../lib/tauri";
import type { ModelConfig } from "../../types";

vi.mock("../../lib/tauri", () => ({
  tauriGetModelConfig: vi.fn(),
  tauriSetModelConfig: vi.fn(),
  tauriSwitchModel: vi.fn(),
}));

const baseConfig: ModelConfig = {
  defaultModel: "deepseek",
  activeModel: "deepseek/deepseek-chat",
  providers: [
    {
      name: "deepseek",
      kind: "openai",
      baseUrl: "https://api.deepseek.com",
      apiKey: "****",
      apiKeyEnv: "DEEPSEEK_API_KEY",
      apiKeyResolved: true,
      model: "deepseek-chat",
      models: ["deepseek-chat", "deepseek-reasoner"],
      contextWindow: 65536,
      thinking: "",
    },
    {
      name: "glm",
      kind: "openai",
      baseUrl: "https://open.bigmodel.cn/api/paas/v4",
      apiKey: "",
      apiKeyEnv: "",
      model: "glm-4-plus",
      models: ["glm-4-plus", "glm-4-flash"],
      contextWindow: 128000,
      thinking: "",
    },
  ],
};

// 列表行的当前模型文本与 select option 文本相同；selector 限定到 div 只取列表行。
const listModel = (name: string) => screen.getByText(name, { selector: "div.text-xs" });

function renderSection() {
  return render(
    <ToastProvider>
      <SettingsModelSection />
    </ToastProvider>,
  );
}

describe("SettingsModelSection", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(tauriGetModelConfig).mockResolvedValue(baseConfig);
    vi.mocked(tauriSetModelConfig).mockResolvedValue(undefined);
    vi.mocked(tauriSwitchModel).mockResolvedValue("ok");
  });

  it("renders providers with their current model and status badges", async () => {
    renderSection();

    expect(await screen.findByText("deepseek-chat", { selector: "div.text-xs" })).toBeInTheDocument();
    expect(listModel("glm-4-plus")).toBeInTheDocument();
    // 徽标文本带装饰前缀（● / ★），按 i18n key 子串匹配
    expect(screen.getByText(/settings\.activeBadge/)).toBeInTheDocument();
    expect(screen.getByText(/settings\.defaultBadge/)).toBeInTheDocument();
  });

  it("switches the edited provider from the list", async () => {
    renderSection();
    await screen.findByText("deepseek-chat", { selector: "div.text-xs" });

    fireEvent.click(listModel("glm-4-plus").closest('[role="button"]')!);

    expect((screen.getByLabelText("settings.name") as HTMLInputElement).value).toBe("glm");
  });

  it("adds preset providers through the add menu and skips duplicates", async () => {
    renderSection();
    await screen.findByText("deepseek-chat", { selector: "div.text-xs" });

    // 打开菜单，添加未配置的预设后自动选中新项
    fireEvent.click(screen.getByRole("button", { name: "settings.addProviderButton" }));
    fireEvent.click(screen.getByRole("menuitem", { name: /qwen/ }));
    expect(await screen.findByText("qwen-max", { selector: "div.text-xs" })).toBeInTheDocument();
    expect((screen.getByLabelText("settings.name") as HTMLInputElement).value).toBe("qwen");

    // 再次打开菜单点已存在的 deepseek：不新增，只选中已有项
    fireEvent.click(screen.getByRole("button", { name: "settings.addProviderButton" }));
    fireEvent.click(screen.getByRole("menuitem", { name: /deepseek/ }));
    expect((screen.getByLabelText("settings.name") as HTMLInputElement).value).toBe("deepseek");
  });

  it("changes the selected model from the dropdown", async () => {
    renderSection();
    await screen.findByText("deepseek-chat", { selector: "div.text-xs" });

    const modelSelect = screen.getByLabelText("settings.groupModels") as HTMLSelectElement;
    fireEvent.change(modelSelect, { target: { value: "deepseek-reasoner" } });

    expect(modelSelect.value).toBe("deepseek-reasoner");
    expect(listModel("deepseek-reasoner")).toBeInTheDocument();
  });

  it("adds and removes models in the manage list", async () => {
    renderSection();
    await screen.findByText("deepseek-chat", { selector: "div.text-xs" });

    fireEvent.click(screen.getByRole("button", { name: /settings\.manageModels/ }));

    const input = screen.getByPlaceholderText("settings.customModelPlaceholder");
    fireEvent.change(input, { target: { value: "deepseek-v4" } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(await screen.findByRole("option", { name: "deepseek-v4" })).toBeInTheDocument();

    // mock 的 t() 不做插值，各 chip 删除按钮同名；从 chip 文本定位其内部按钮
    const chip = screen.getByText("deepseek-v4", { selector: "span" });
    fireEvent.click(chip.querySelector("button")!);
    expect(screen.queryByRole("option", { name: "deepseek-v4" })).not.toBeInTheDocument();
  });

  it("marks edits as unsaved and saves with masked keys cleared", async () => {
    renderSection();
    await screen.findByText("deepseek-chat", { selector: "div.text-xs" });

    fireEvent.change(screen.getByLabelText("settings.baseUrl"), { target: { value: "https://v2.api.deepseek.com" } });
    expect(screen.getByText("settings.unsavedChanges")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "settings.saveConfig" }));
    await waitFor(() => expect(tauriSetModelConfig).toHaveBeenCalledTimes(1));

    const payload = vi.mocked(tauriSetModelConfig).mock.calls[0]?.[0];
    expect(payload?.providers[0]?.baseUrl).toBe("https://v2.api.deepseek.com");
    // 后端掩码 **** 不回写，保存时清空让 env/已存 key 生效
    expect(payload?.providers[0]?.apiKey).toBe("");
  });

  it("switches the active model via the header action", async () => {
    renderSection();
    await screen.findByText("deepseek-chat", { selector: "div.text-xs" });

    fireEvent.click(screen.getByRole("button", { name: "settings.switchModel" }));

    await waitFor(() => expect(tauriSwitchModel).toHaveBeenCalledWith("deepseek/deepseek-chat"));
  });
});
