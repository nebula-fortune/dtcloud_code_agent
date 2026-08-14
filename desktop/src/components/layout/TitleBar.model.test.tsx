import { render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { TitleBar } from "./TitleBar";
import { onModelChanged, tauriGetModelConfig, tauriGetProjectPath } from "../../lib/tauri";
import type { ModelConfig } from "../../types";

vi.mock("../../lib/tauri", () => ({
  windowMinimize: vi.fn(),
  windowToggleMaximize: vi.fn(),
  windowClose: vi.fn(),
  tauriGetProjectPath: vi.fn(),
  tauriGetModelConfig: vi.fn(),
  onModelChanged: vi.fn(),
}));

vi.mock("@dtcloud/shared-ui/hooks/useTheme", () => ({
  useTheme: () => ({ resolvedTheme: "dark", toggleTheme: vi.fn() }),
}));

const qwenConfig: ModelConfig = {
  defaultModel: "qwen",
  activeModel: "qwen/qwen-max",
  providers: [{
    name: "qwen",
    kind: "openai",
    baseUrl: "https://dashscope.aliyuncs.com/compatible-mode/v1",
    apiKey: "",
    model: "qwen-max",
    models: ["qwen-max"],
  }],
};

describe("TitleBar model display", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(tauriGetProjectPath).mockResolvedValue("/home/user/project");
    vi.mocked(onModelChanged).mockResolvedValue(vi.fn());
  });

  it("shows the model from persisted config instead of a hardcoded placeholder", async () => {
    vi.mocked(tauriGetModelConfig).mockResolvedValue(qwenConfig);

    render(<TitleBar mode="build" onModeChange={() => {}} />);

    expect(await screen.findByText("qwen/qwen-max")).toBeInTheDocument();
    expect(screen.queryByText("DeepSeek")).not.toBeInTheDocument();
  });

  it("renders no model badge before the config loads", () => {
    vi.mocked(tauriGetModelConfig).mockReturnValue(new Promise(() => {}));

    render(<TitleBar mode="build" onModeChange={() => {}} />);

    expect(screen.queryByText("DeepSeek")).not.toBeInTheDocument();
  });

  it("refetches the model when the backend emits model-changed", async () => {
    vi.mocked(tauriGetModelConfig).mockResolvedValue(qwenConfig);
    let listener: (() => void) | undefined;
    vi.mocked(onModelChanged).mockImplementation((cb) => {
      listener = cb;
      return Promise.resolve(vi.fn());
    });

    render(<TitleBar mode="build" onModeChange={() => {}} />);
    await screen.findByText("qwen/qwen-max");

    vi.mocked(tauriGetModelConfig).mockResolvedValue({
      ...qwenConfig,
      defaultModel: "deepseek",
      providers: [{
        name: "deepseek",
        kind: "openai",
        baseUrl: "https://api.deepseek.com",
        apiKey: "",
        model: "deepseek-chat",
        models: ["deepseek-chat"],
      }],
    });
    listener?.();

    expect(await screen.findByText("deepseek/deepseek-chat")).toBeInTheDocument();
  });
});
