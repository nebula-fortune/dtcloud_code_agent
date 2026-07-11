<script setup lang="ts">
import { ref, computed } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

interface TaskStep {
  id: number;
  description: string;
  status: "pending" | "running" | "done" | "error";
  detail?: string;
}

interface SoloState {
  phase: "idle" | "planning" | "awaiting_confirm" | "executing" | "done" | "error";
  plan: string;
  steps: TaskStep[];
  currentStep: number;
  result: string;
  error: string;
}

const props = defineProps<{ visible: boolean }>();
defineEmits<{ close: [] }>();

const state = ref<SoloState>({
  phase: "idle",
  plan: "",
  steps: [],
  currentStep: 0,
  result: "",
  error: "",
});

const input = ref("");
const loading = ref(false);
const elapsed = ref(0);
let timer: number | null = null;
let unlisten: (() => void) | null = null;

const phaseLabel = computed(() => {
  switch (state.value.phase) {
    case "idle": return "待机";
    case "planning": return "🤔 正在分析需求...";
    case "awaiting_confirm": return "📋 计划已生成，请确认";
    case "executing": return "🚀 正在执行...";
    case "done": return "✅ 完成";
    case "error": return "❌ 出错";
    default: return "";
  }
});

const phaseColor = computed(() => {
  switch (state.value.phase) {
    case "planning":
    case "executing": return "var(--accent)";
    case "awaiting_confirm": return "#f59e0b";
    case "done": return "var(--success)";
    case "error": return "#ef4444";
    default: return "var(--text-muted)";
  }
});

const startTimer = () => {
  elapsed.value = 0;
  if (timer) clearInterval(timer);
  timer = window.setInterval(() => elapsed.value++, 1000);
};

const stopTimer = () => {
  if (timer) { clearInterval(timer); timer = null; }
};

const formatTime = (s: number): string => {
  const m = Math.floor(s / 60);
  return `${String(m).padStart(2, "0")}:${String(s % 60).padStart(2, "0")}`;
};

// 启动 SOLO 任务
const startSolo = async () => {
  const prompt = input.value.trim();
  if (!prompt) return;

  state.value = {
    phase: "planning",
    plan: "",
    steps: [],
    currentStep: 0,
    result: "",
    error: "",
  };
  loading.value = true;
  startTimer();

  // 监听 SOLO 事件
  unlisten = await listen<SoloEvent>("solo-event", (event) => {
    const e = event.payload;
    handleSoloEvent(e);
  });

  try {
    await invoke("solo_start", { prompt });
  } catch (e) {
    state.value.phase = "error";
    state.value.error = String(e);
    loading.value = false;
    stopTimer();
  }
};

interface SoloEvent {
  event_type: "plan" | "step_start" | "step_done" | "step_error" | "text" | "done" | "error";
  data: string;
  step_id?: number;
}

const handleSoloEvent = (e: SoloEvent) => {
  switch (e.event_type) {
    case "plan":
      state.value.plan = e.data;
      state.value.phase = "awaiting_confirm";
      loading.value = false;
      stopTimer();
      // 解析步骤（AI 输出的 markdown 列表）
      const prefixes = ["- [ ]", "- [x]", "1.", "2.", "3.", "4.", "5.", "6.", "7.", "8.", "9."];
      const lines = e.data.split("\n").filter((l) => {
        const trimmed = l.trim();
        return prefixes.some((p) => trimmed.startsWith(p));
      });
      state.value.steps = lines.map((line, i) => ({
        id: i + 1,
        description: line.replace(/^[-\d.\[\]x\s]+/, "").trim(),
        status: "pending" as const,
      }));
      break;
    case "step_start":
      if (e.step_id !== undefined) {
        state.value.currentStep = e.step_id;
        const step = state.value.steps.find((s) => s.id === e.step_id);
        if (step) step.status = "running";
      }
      break;
    case "step_done":
      if (e.step_id !== undefined) {
        const step = state.value.steps.find((s) => s.id === e.step_id);
        if (step) { step.status = "done"; step.detail = e.data; }
      }
      break;
    case "step_error":
      if (e.step_id !== undefined) {
        const step = state.value.steps.find((s) => s.id === e.step_id);
        if (step) { step.status = "error"; step.detail = e.data; }
      }
      break;
    case "text":
      state.value.result += e.data;
      break;
    case "done":
      state.value.phase = "done";
      loading.value = false;
      stopTimer();
      unlisten?.();
      break;
    case "error":
      state.value.phase = "error";
      state.value.error = e.data;
      loading.value = false;
      stopTimer();
      unlisten?.();
      break;
  }
};

// 确认计划，开始执行
const confirmPlan = async () => {
  state.value.phase = "executing";
  loading.value = true;
  startTimer();
  try {
    await invoke("solo_confirm");
  } catch (e) {
    state.value.phase = "error";
    state.value.error = String(e);
    loading.value = false;
    stopTimer();
  }
};

// 拒绝计划，重新输入
const rejectPlan = () => {
  state.value.phase = "idle";
  state.value.plan = "";
  state.value.steps = [];
};

// 取消执行
const cancelSolo = async () => {
  try { await invoke("solo_cancel"); } catch {}
  loading.value = false;
  stopTimer();
  state.value.phase = "idle";
};

// 重置
const reset = () => {
  state.value = {
    phase: "idle",
    plan: "",
    steps: [],
    currentStep: 0,
    result: "",
    error: "",
  };
  input.value = "";
  elapsed.value = 0;
};

const renderMarkdown = (text: string): string => {
  if (!text) return "";
  let html = text;
  html = html.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  html = html.replace(/```(\w*)\n?([\s\S]*?)```/g, "<pre><code>$2</code></pre>");
  html = html.replace(/`([^`]+)`/g, "<code>$1</code>");
  html = html.replace(/^### (.+)$/gm, "<h3>$1</h3>");
  html = html.replace(/^## (.+)$/gm, "<h2>$1</h2>");
  html = html.replace(/^# (.+)$/gm, "<h1>$1</h1>");
  html = html.replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>");
  html = html.replace(/^[-*] (.+)$/gm, "<li>$1</li>");
  html = html.replace(/(<li>.*?<\/li>\n?)+/g, "<ul>$&</ul>");
  html = html.replace(/\n\n/g, "</p><p>");
  return `<p>${html}</p>`;
};

const examples = [
  "创建一个客户管理模块，包含客户模型、视图和权限",
  "给现有模块添加一个订单导入功能，支持 Excel",
  "审查当前代码，找出潜在的安全问题并修复",
  "为 res.partner 添加一个自定义字段并更新视图",
];
</script>

<template>
  <div class="solo-panel" v-show="visible">
    <!-- 头部 -->
    <div class="solo-header">
      <span class="solo-title">🚀 SOLO 模式</span>
      <span class="solo-phase" :style="{ color: phaseColor }">
        {{ phaseLabel }}
      </span>
      <span class="solo-timer" v-if="loading">⏱ {{ formatTime(elapsed) }}</span>
      <button class="close-btn" @click="$emit('close')">✕</button>
    </div>

    <!-- 内容区 -->
    <div class="solo-body">
      <!-- 空闲：输入需求 -->
      <div v-if="state.phase === 'idle'" class="idle-state">
        <div class="solo-icon">🚀</div>
        <h2>SOLO 模式</h2>
        <p class="solo-desc">描述你的需求，AI 将自动规划并执行整个开发流程</p>

        <div class="input-box">
          <textarea
            v-model="input"
            placeholder="例如：创建一个客户关系管理模块，包含客户、产品、订单..."
            rows="4"
            @keydown.ctrl.enter="startSolo"
          ></textarea>
          <button class="start-btn" @click="startSolo" :disabled="!input.trim()">
            🚀 开始
          </button>
        </div>

        <div class="examples">
          <p class="ex-title">💡 试试这些：</p>
          <div class="ex-list">
            <button
              v-for="ex in examples"
              :key="ex"
              class="ex-item"
              @click="input = ex"
            >{{ ex }}</button>
          </div>
        </div>
      </div>

      <!-- 规划中 -->
      <div v-else-if="state.phase === 'planning'" class="loading-state">
        <div class="spinner"></div>
        <p>AI 正在分析需求并生成计划...</p>
        <p class="hint">这可能需要 10-30 秒</p>
      </div>

      <!-- 等待确认 -->
      <div v-else-if="state.phase === 'awaiting_confirm'" class="confirm-state">
        <h3>📋 执行计划</h3>
        <div class="plan-content" v-html="renderMarkdown(state.plan)"></div>

        <div class="steps-list" v-if="state.steps.length > 0">
          <h4>任务步骤：</h4>
          <div v-for="step in state.steps" :key="step.id" class="step-item pending">
            <span class="step-num">{{ step.id }}</span>
            <span class="step-desc">{{ step.description }}</span>
          </div>
        </div>

        <div class="confirm-actions">
          <button class="confirm-btn" @click="confirmPlan">✅ 确认执行</button>
          <button class="reject-btn" @click="rejectPlan">🔄 重新规划</button>
        </div>
      </div>

      <!-- 执行中 -->
      <div v-else-if="state.phase === 'executing'" class="executing-state">
        <div class="steps-list">
          <div
            v-for="step in state.steps"
            :key="step.id"
            :class="['step-item', step.status]"
          >
            <span class="step-num">
              <span v-if="step.status === 'done'">✓</span>
              <span v-else-if="step.status === 'running'" class="mini-spinner"></span>
              <span v-else-if="step.status === 'error'">✗</span>
              <span v-else>{{ step.id }}</span>
            </span>
            <div class="step-content">
              <span class="step-desc">{{ step.description }}</span>
              <span class="step-detail" v-if="step.detail">{{ step.detail }}</span>
            </div>
          </div>
        </div>

        <button class="cancel-btn" @click="cancelSolo">⏹ 取消执行</button>
      </div>

      <!-- 完成 -->
      <div v-else-if="state.phase === 'done'" class="done-state">
        <div class="done-icon">✅</div>
        <h3>任务完成！</h3>
        <div class="result-content" v-if="state.result" v-html="renderMarkdown(state.result)"></div>
        <div class="done-stats">
          <span>⏱ 耗时 {{ formatTime(elapsed) }}</span>
          <span>📋 {{ state.steps.length }} 个步骤</span>
        </div>
        <button class="reset-btn" @click="reset">🚀 新任务</button>
      </div>

      <!-- 错误 -->
      <div v-else-if="state.phase === 'error'" class="error-state">
        <div class="error-icon">❌</div>
        <h3>执行出错</h3>
        <pre class="error-detail">{{ state.error }}</pre>
        <button class="reset-btn" @click="reset">🔄 重新开始</button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.solo-panel {
  display: flex;
  flex-direction: column;
  height: 100%;
  background: var(--bg-primary);
}

.solo-header {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 6px 14px;
  background: var(--bg-tertiary);
  border-bottom: 1px solid var(--border);
  font-size: 12px;
}

.solo-title { font-weight: 700; color: var(--text-primary); }
.solo-phase { font-weight: 600; }
.solo-timer { font-family: var(--font-mono); color: var(--success); margin-left: auto; }

.close-btn {
  background: none; border: none; color: var(--text-muted);
  cursor: pointer; font-size: 14px; padding: 2px 6px;
}
.close-btn:hover { color: var(--accent); }

.solo-body { flex: 1; overflow-y: auto; padding: 20px; }

/* 空闲 */
.idle-state { display: flex; flex-direction: column; align-items: center; gap: 12px; max-width: 600px; margin: 0 auto; padding-top: 20px; }
.solo-icon { font-size: 48px; }
.idle-state h2 { font-size: 20px; color: var(--text-primary); }
.solo-desc { color: var(--text-muted); font-size: 13px; text-align: center; }

.input-box { width: 100%; display: flex; flex-direction: column; gap: 8px; margin-top: 12px; }
.input-box textarea {
  padding: 12px 14px; background: var(--bg-secondary); border: 1px solid var(--border);
  border-radius: 8px; color: var(--text-primary); font-size: 13px; font-family: var(--font-sans);
  resize: vertical; outline: none; min-height: 80px;
}
.input-box textarea:focus { border-color: var(--accent); }

.start-btn {
  padding: 10px 24px; background: linear-gradient(135deg, var(--accent), var(--accent-hover));
  color: #fff; border: none; border-radius: 8px; cursor: pointer; font-size: 14px; font-weight: 600;
  transition: all 0.15s;
}
.start-btn:hover:not(:disabled) { transform: translateY(-1px); box-shadow: 0 4px 12px rgba(233,69,96,0.3); }
.start-btn:disabled { opacity: 0.4; cursor: not-allowed; }

.examples { width: 100%; margin-top: 16px; }
.ex-title { font-size: 12px; color: var(--text-muted); margin-bottom: 8px; }
.ex-list { display: flex; flex-direction: column; gap: 6px; }
.ex-item {
  text-align: left; padding: 8px 12px; background: var(--bg-secondary); border: 1px solid var(--border);
  border-radius: 6px; color: var(--text-primary); cursor: pointer; font-size: 12px; transition: all 0.15s;
}
.ex-item:hover { border-color: var(--accent); background: rgba(233,69,96,0.08); }

/* 加载 */
.loading-state { display: flex; flex-direction: column; align-items: center; justify-content: center; height: 100%; gap: 10px; }
.spinner {
  width: 40px; height: 40px; border: 3px solid var(--border);
  border-top-color: var(--accent); border-radius: 50%; animation: spin 0.8s linear infinite;
}
@keyframes spin { to { transform: rotate(360deg); } }
.loading-state p { color: var(--text-primary); font-size: 14px; }
.loading-state .hint { color: var(--text-muted); font-size: 12px; }

/* 确认 */
.confirm-state { max-width: 700px; margin: 0 auto; }
.confirm-state h3 { font-size: 16px; color: var(--text-primary); margin-bottom: 12px; }
.plan-content {
  background: var(--bg-secondary); border: 1px solid var(--border); border-radius: 8px;
  padding: 14px; font-size: 13px; line-height: 1.6; margin-bottom: 16px;
}
.plan-content :deep(h1) { font-size: 15px; color: #fff; margin: 8px 0 4px; }
.plan-content :deep(h2) { font-size: 14px; color: #fff; margin: 8px 0 4px; }
.plan-content :deep(h3) { font-size: 13px; color: #fff; margin: 6px 0 2px; }
.plan-content :deep(p) { margin: 0 0 6px; }
.plan-content :deep(strong) { color: #fff; }
.plan-content :deep(code) { background: #2a2a5a; padding: 1px 5px; border-radius: 3px; font-size: 12px; }
.plan-content :deep(pre) { background: #0a0a1a; padding: 8px; border-radius: 4px; overflow-x: auto; margin: 6px 0; }
.plan-content :deep(ul) { padding-left: 18px; margin: 4px 0; }
.plan-content :deep(li) { margin: 2px 0; }

.steps-list h4 { font-size: 13px; color: var(--text-primary); margin-bottom: 8px; }

.step-item {
  display: flex; align-items: flex-start; gap: 10px; padding: 8px 12px;
  border-radius: 6px; margin-bottom: 4px; font-size: 13px;
}
.step-item.pending { opacity: 0.6; }
.step-item.running { background: rgba(233,69,96,0.08); }
.step-item.done { opacity: 0.8; }
.step-item.error { background: rgba(239,68,68,0.08); }

.step-num {
  width: 22px; height: 22px; border-radius: 50%; display: flex; align-items: center; justify-content: center;
  font-size: 11px; font-weight: 700; flex-shrink: 0; background: var(--bg-tertiary); color: var(--text-muted);
}
.step-item.pending .step-num { background: var(--bg-tertiary); }
.step-item.running .step-num { background: var(--accent); color: #fff; }
.step-item.done .step-num { background: var(--success); color: #fff; }
.step-item.error .step-num { background: #ef4444; color: #fff; }

.mini-spinner {
  width: 12px; height: 12px; border: 2px solid rgba(255,255,255,0.3);
  border-top-color: #fff; border-radius: 50%; display: inline-block; animation: spin 0.6s linear infinite;
}

.step-content { flex: 1; }
.step-detail { display: block; font-size: 11px; color: var(--text-muted); margin-top: 2px; font-family: var(--font-mono); }

.confirm-actions { display: flex; gap: 10px; margin-top: 20px; }
.confirm-btn {
  flex: 1; padding: 10px; background: var(--success); color: #fff; border: none;
  border-radius: 8px; cursor: pointer; font-size: 14px; font-weight: 600;
}
.confirm-btn:hover { filter: brightness(1.1); }
.reject-btn {
  padding: 10px 20px; background: var(--bg-tertiary); color: var(--text-primary);
  border: 1px solid var(--border); border-radius: 8px; cursor: pointer; font-size: 14px;
}
.reject-btn:hover { border-color: var(--accent); }

/* 执行中 */
.executing-state { max-width: 700px; margin: 0 auto; }
.cancel-btn {
  margin-top: 16px; padding: 8px 20px; background: #ef4444; color: #fff;
  border: none; border-radius: 8px; cursor: pointer; font-size: 13px; width: 100%;
}
.cancel-btn:hover { background: #dc2626; }

/* 完成 */
.done-state { display: flex; flex-direction: column; align-items: center; gap: 10px; max-width: 700px; margin: 0 auto; padding-top: 20px; }
.done-icon { font-size: 48px; }
.done-state h3 { font-size: 18px; color: var(--success); }
.result-content {
  width: 100%; background: var(--bg-secondary); border: 1px solid var(--border);
  border-radius: 8px; padding: 14px; font-size: 13px; line-height: 1.6;
}
.done-stats { display: flex; gap: 20px; color: var(--text-muted); font-size: 13px; }
.reset-btn {
  margin-top: 8px; padding: 10px 24px; background: var(--accent); color: #fff;
  border: none; border-radius: 8px; cursor: pointer; font-size: 14px; font-weight: 600;
}
.reset-btn:hover { background: var(--accent-hover); }

/* 错误 */
.error-state { display: flex; flex-direction: column; align-items: center; gap: 10px; max-width: 700px; margin: 0 auto; padding-top: 20px; }
.error-icon { font-size: 48px; }
.error-state h3 { font-size: 18px; color: #ef4444; }
.error-detail {
  width: 100%; background: rgba(239,68,68,0.08); border: 1px solid rgba(239,68,68,0.2);
  border-radius: 8px; padding: 12px; font-size: 12px; color: #f87171; white-space: pre-wrap; overflow-x: auto;
}
</style>
