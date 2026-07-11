<script setup lang="ts">
import { renderMarkdown, getToolIcon, formatTime } from "../utils";
import { ref, nextTick, onMounted, onBeforeUnmount, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import ContextPicker from "./ContextPicker.vue";

type Mode = "build" | "plan";
defineProps<{ mode?: Mode }>();

interface Message {
  role: "user" | "assistant" | "tool";
  content: string;
  id: string;
}

interface ToolEvent {
  event_type: "text" | "tool_call" | "tool_result" | "done" | "error";
  data: string;
}

interface ToolCard {
  id: string;
  name: string;
  icon: string;
  status: "running" | "done" | "error";
  result?: string;
  expanded: boolean;
}

interface SelectedContext {
  path: string;
  name: string;
}

const messages = ref<Message[]>([]);
const toolCards = ref<ToolCard[]>([]);
const input = ref("");
const streaming = ref(false);
const elapsed = ref(0);
const chatRef = ref<HTMLElement | null>(null);
let msgId = 0;
let timer: number | null = null;
let doneChecker: number | null = null;

// # 上下文引用
const contextPickerVisible = ref(false);
const selectedContexts = ref<SelectedContext[]>([]);
const projectPath = ref<string>("");

const onInputChange = () => {
  const text = input.value;
  const lastHash = text.lastIndexOf("#");
  if (lastHash !== -1) {
    const afterHash = text.substring(lastHash + 1);
    const beforeHash = lastHash > 0 ? text[lastHash - 1] : " ";
    if (beforeHash === " " || beforeHash === "\n" || lastHash === 0) {
      if (!afterHash.includes(" ") && !afterHash.includes("\n")) {
        contextPickerVisible.value = true;
        return;
      }
    }
  }
  contextPickerVisible.value = false;
};

const onContextSelect = (item: SelectedContext) => {
  selectedContexts.value.push(item);
  const lastHash = input.value.lastIndexOf("#");
  if (lastHash !== -1) {
    input.value = input.value.substring(0, lastHash).replace(/\s+$/, "");
  }
  contextPickerVisible.value = false;
};

const removeContext = (idx: number) => {
  selectedContexts.value.splice(idx, 1);
};

const loadProjectPath = async () => {
  try {
    projectPath.value = await invoke<string>("get_project_path");
  } catch {
    projectPath.value = "";
  }
};

watch(input, onInputChange);

const scrollToBottom = () => {
  nextTick(() => {
    if (chatRef.value) {
      chatRef.value.scrollTop = chatRef.value.scrollHeight;
    }
  });
};

const startTimer = () => {
  elapsed.value = 0;
  if (timer) clearInterval(timer);
  timer = window.setInterval(() => { elapsed.value++; }, 1000);
};

const stopTimer = () => {
  if (timer) { clearInterval(timer); timer = null; }
};

const send = async () => {
  let text = input.value.trim();
  if (!text || streaming.value) return;

  if (selectedContexts.value.length > 0) {
    const contextFiles = await Promise.all(
      selectedContexts.value.map(async (ctx) => {
        try {
          const content = await invoke<string>("read_file", { path: ctx.path });
          const truncated = content.length > 2000 ? content.slice(0, 2000) + "\n... (截断)" : content;
          return `--- ${ctx.name} ---\n\`\`\`\n${truncated}\n\`\`\`\n`;
        } catch {
          return `--- ${ctx.name} (无法读取) ---\n`;
        }
      })
    );
    text = `${contextFiles.join("\n")}\n${text}`;
    selectedContexts.value = [];
  }

  messages.value.push({ role: "user", content: text, id: `u-${++msgId}` });
  input.value = "";
  streaming.value = true;
  startTimer();
  scrollToBottom();

  try {
    const unlisten = await listen<ToolEvent>("chat-event", (event) => {
      const e = event.payload;
      switch (e.event_type) {
        case "text": {
          const last = messages.value[messages.value.length - 1];
          if (last && last.role === "assistant" && last.id.startsWith("a-stream-")) {
            last.content += e.data;
          } else {
            messages.value.push({ role: "assistant", content: e.data, id: `a-stream-${++msgId}` });
          }
          scrollToBottom();
          break;
        }
        case "tool_call": {
          toolCards.value.push({
            id: `tc-${++msgId}`, name: e.data, icon: getToolIcon(e.data),
            status: "running", expanded: false,
          });
          scrollToBottom();
          break;
        }
        case "tool_result": {
          const lastCard = toolCards.value[toolCards.value.length - 1];
          if (lastCard && lastCard.status === "running") {
            lastCard.status = "done";
            lastCard.result = e.data;
          }
          scrollToBottom();
          break;
        }
        case "done":
          streaming.value = false;
          stopTimer();
          break;
        case "error":
          messages.value.push({ role: "assistant", content: `❌ 错误: ${e.data}`, id: `e-${++msgId}` });
          streaming.value = false;
          stopTimer();
          scrollToBottom();
          break;
      }
    });

    const checkDone = setInterval(() => {
      if (!streaming.value) { clearInterval(checkDone); unlisten(); doneChecker = null; }
    }, 500);
    doneChecker = checkDone;

    await invoke("chat_send", { message: text });
  } catch (e) {
    messages.value.push({ role: "assistant", content: `❌ 错误: ${e}`, id: `e-${++msgId}` });
    streaming.value = false;
    stopTimer();
    scrollToBottom();
  }
};

const stop = async () => {
  try { await invoke("chat_cancel"); } catch {}
  streaming.value = false;
  stopTimer();
};

const toggleToolCard = (card: ToolCard) => { card.expanded = !card.expanded; };

// 自动调整 textarea 高度
const adjustHeight = () => {
  nextTick(() => {
    const ta = textareaRef.value;
    if (!ta) return;
    ta.style.height = 'auto';
    ta.style.height = Math.min(ta.scrollHeight, 160) + 'px';
  });
};
const textareaRef = ref<HTMLTextAreaElement | null>(null);
watch(input, adjustHeight);

onMounted(() => {
  loadProjectPath();
  invoke<Message[]>("chat_history").then((h) => {
    if (h && h.length > 0) { messages.value = h; scrollToBottom(); }
  }).catch(() => {});
});

// 组件卸载时清理所有定时器，避免 interval 泄漏 + 操作已卸载的响应式数据。
onBeforeUnmount(() => {
  stopTimer();
  if (doneChecker) { clearInterval(doneChecker); doneChecker = null; }
});
</script>

<template>
  <div class="chat-panel">
    <!-- 面板头 -->
    <div class="chat-header">
      <div class="chat-title">
        <span class="chat-icon">🤖</span>
        <span>AI 助手</span>
      </div>
      <div class="chat-status">
        <span v-if="streaming" class="status-running">
          <span class="mini-spinner"></span>
          <span class="timer">{{ formatTime(elapsed) }}</span>
        </span>
        <span v-else class="status-idle">就绪</span>
      </div>
    </div>

    <!-- 消息流 -->
    <div ref="chatRef" class="messages">
      <div v-if="messages.length === 0 && toolCards.length === 0" class="welcome">
        <div class="welcome-icon">👋</div>
        <p class="welcome-title">你好！我是 DTCloud 编程智能体</p>
        <p class="welcome-desc">有什么可以帮你的？输入 # 可引用文件上下文</p>
      </div>

      <template v-for="msg in messages" :key="msg.id">
        <!-- 工具消息 -->
        <div v-if="msg.role === 'tool'" class="tool-msg">{{ msg.content }}</div>
        <!-- 用户/助手消息 -->
        <div v-else :class="['msg', msg.role]">
          <div class="msg-avatar" :class="msg.role">
            {{ msg.role === 'user' ? '你' : '◆' }}
          </div>
          <div class="msg-body">
            <div class="msg-role">{{ msg.role === 'user' ? '你' : '助手' }}</div>
            <div class="bubble" v-html="renderMarkdown(msg.content)"></div>
          </div>
        </div>
      </template>

      <!-- 工具调用卡片 -->
      <div v-for="card in toolCards" :key="card.id" class="tool-card-wrap">
        <div :class="['tool-card', card.status]" @click="toggleToolCard(card)">
          <span class="tc-icon">{{ card.icon }}</span>
          <span class="tc-name">{{ card.name }}</span>
          <span class="tc-status">
            <span v-if="card.status === 'running'" class="mini-spinner"></span>
            <span v-else-if="card.status === 'done'" class="tc-done">✓</span>
            <span v-else-if="card.status === 'error'" class="tc-err">✗</span>
          </span>
          <span class="tc-expand" v-if="card.result">{{ card.expanded ? '▲' : '▼' }}</span>
        </div>
        <div class="tc-detail" v-if="card.expanded && card.result">
          <pre>{{ card.result }}</pre>
        </div>
      </div>
    </div>

    <!-- 输入区 -->
    <div class="input-area">
      <!-- 已选上下文标签 -->
      <div class="context-tags" v-if="selectedContexts.length > 0">
        <span v-for="(ctx, i) in selectedContexts" :key="ctx.path" class="context-tag">
          📎 {{ ctx.name }}
          <button class="tag-remove" @click="removeContext(i)">✕</button>
        </span>
      </div>
      <!-- ContextPicker 弹出层 -->
      <ContextPicker
        :visible="contextPickerVisible"
        :project-path="projectPath"
        :selected="selectedContexts"
        @select="onContextSelect"
        @close="contextPickerVisible = false"
      />
      <div class="input-row">
        <textarea
          ref="textareaRef"
          v-model="input"
          class="chat-input"
          placeholder="输入消息... (# 引用文件 · Shift+Enter 换行)"
          @keydown.enter.exact.prevent="send"
          @keydown.enter.shift.exact="input += '\n'"
          :disabled="streaming"
          rows="1"
        ></textarea>
        <button v-if="!streaming" class="send-btn" @click="send" :disabled="!input.trim()">
          <span>发送</span>
          <span class="send-arrow">→</span>
        </button>
        <button v-else class="stop-btn" @click="stop">
          <span class="stop-icon">■</span>
          <span>停止</span>
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.chat-panel {
  display: flex;
  flex-direction: column;
  height: 100%;
  background: var(--bg-surface);
  overflow: hidden;
}

/* ── 面板头 ── */
.chat-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 0 var(--space-3);
  height: 36px;
  border-bottom: 1px solid var(--border);
  background: var(--bg-overlay);
  flex-shrink: 0;
}

.chat-title {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  font-size: 12px;
  font-weight: 600;
  color: var(--text-primary);
}

.chat-icon { font-size: 14px; }

.chat-status {
  display: flex;
  align-items: center;
  gap: var(--space-1);
  font-size: 11px;
}

.status-running {
  display: flex;
  align-items: center;
  gap: 5px;
  color: var(--success);
}

.timer {
  font-family: var(--font-mono);
  font-weight: 600;
}

.status-idle {
  color: var(--text-muted);
}

/* ── 消息流 ── */
.messages {
  flex: 1;
  overflow-y: auto;
  padding: var(--space-3);
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
}

.welcome {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  flex: 1;
  text-align: center;
  gap: var(--space-2);
}

.welcome-icon { font-size: 40px; }
.welcome-title { font-size: 14px; font-weight: 600; color: var(--text-primary); }
.welcome-desc { font-size: 12px; color: var(--text-muted); }

/* ── 消息 ── */
.msg {
  display: flex;
  gap: var(--space-2);
  animation: fadeIn 0.2s ease;
}

@keyframes fadeIn {
  from { opacity: 0; transform: translateY(4px); }
  to { opacity: 1; transform: translateY(0); }
}

.msg-avatar {
  flex-shrink: 0;
  width: 26px;
  height: 26px;
  border-radius: var(--radius-md);
  display: flex;
  align-items: center;
  justify-content: center;
  font-size: 11px;
  font-weight: 700;
}

.msg-avatar.user {
  background: var(--success-bg);
  color: var(--success);
}

.msg-avatar.assistant {
  background: var(--accent-muted);
  color: var(--accent-text);
}

.msg-body {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 3px;
}

.msg-role {
  font-size: 11px;
  font-weight: 600;
  color: var(--text-muted);
}

.msg.user .bubble {
  background: var(--success-bg);
  color: var(--text-primary);
  border-radius: var(--radius-md) var(--radius-md) var(--radius-md) 2px;
}

.msg.assistant .bubble {
  background: var(--bg-elevated);
  color: var(--text-primary);
  border-radius: var(--radius-md) var(--radius-md) 2px var(--radius-md);
  border: 1px solid var(--border);
}

.bubble {
  padding: var(--space-2) var(--space-3);
  font-size: 13px;
  line-height: 1.6;
  word-wrap: break-word;
}

.bubble :deep(h1) { font-size: 15px; font-weight: 700; margin: 8px 0 4px; }
.bubble :deep(h2) { font-size: 14px; font-weight: 700; margin: 6px 0 3px; }
.bubble :deep(h3) { font-size: 13px; font-weight: 600; margin: 4px 0 2px; }
.bubble :deep(p) { margin: 0 0 6px; }
.bubble :deep(p:last-child) { margin-bottom: 0; }
.bubble :deep(strong) { color: var(--text-primary); font-weight: 700; }
.bubble :deep(code) {
  background: var(--bg-base);
  padding: 1px 5px;
  border-radius: var(--radius-sm);
  font-family: var(--font-mono);
  font-size: 12px;
}
.bubble :deep(pre) {
  background: var(--bg-base);
  padding: var(--space-2);
  border-radius: var(--radius-md);
  overflow-x: auto;
  margin: 6px 0;
  border: 1px solid var(--border);
}
.bubble :deep(pre code) { background: none; padding: 0; }
.bubble :deep(ul) { margin: 4px 0 6px; padding-left: 18px; }
.bubble :deep(li) { margin: 2px 0; }

/* ── 工具消息 ── */
.tool-msg {
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--success);
  background: var(--success-bg);
  padding: var(--space-1) var(--space-2);
  border-radius: var(--radius-sm);
  border-left: 2px solid var(--success);
}

/* ── 工具卡片 ── */
.tool-card-wrap { margin: 0; }

.tool-card {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  padding: var(--space-1) var(--space-2);
  background: var(--bg-elevated);
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  font-size: 12px;
  cursor: pointer;
  transition: all var(--transition-fast);
}

.tool-card:hover { border-color: var(--border-focus); }
.tool-card.running { border-left: 3px solid var(--warning); }
.tool-card.done { border-left: 3px solid var(--success); }
.tool-card.error { border-left: 3px solid var(--error); }

.tc-icon { font-size: 13px; }
.tc-name { font-family: var(--font-mono); color: var(--text-primary); flex: 1; }
.tc-status { font-size: 12px; display: flex; align-items: center; }
.tc-done { color: var(--success); font-weight: 700; }
.tc-err { color: var(--error); font-weight: 700; }
.tc-expand { font-size: 10px; color: var(--text-muted); }

.tc-detail {
  margin-top: 2px;
  background: var(--bg-base);
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  padding: var(--space-2);
  max-height: 200px;
  overflow-y: auto;
}

.tc-detail pre {
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--text-secondary);
  white-space: pre-wrap;
  word-break: break-all;
}

/* ── 输入区 ── */
.input-area {
  border-top: 1px solid var(--border);
  background: var(--bg-overlay);
  padding: var(--space-2) var(--space-3);
  flex-shrink: 0;
}

.context-tags {
  display: flex;
  gap: var(--space-1);
  flex-wrap: wrap;
  margin-bottom: var(--space-2);
}

.context-tag {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 2px 8px;
  background: var(--accent-muted);
  border: 1px solid var(--accent);
  border-radius: var(--radius-full);
  font-size: 11px;
  color: var(--accent-text);
}

.tag-remove {
  background: none;
  border: none;
  color: var(--accent-text);
  cursor: pointer;
  font-size: 10px;
  padding: 0;
  line-height: 1;
}
.tag-remove:hover { color: var(--error); }

.input-row {
  display: flex;
  gap: var(--space-2);
  align-items: flex-end;
}

.chat-input {
  flex: 1;
  padding: var(--space-2) var(--space-3);
  background: var(--bg-base);
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  color: var(--text-primary);
  font-size: 13px;
  font-family: var(--font-sans);
  resize: none;
  outline: none;
  max-height: 160px;
  line-height: 1.5;
  transition: border-color var(--transition-fast);
}

.chat-input:focus { border-color: var(--border-focus); }
.chat-input::placeholder { color: var(--text-muted); }
.chat-input:disabled { opacity: 0.6; }

.send-btn, .stop-btn {
  display: flex;
  align-items: center;
  gap: var(--space-1);
  padding: var(--space-2) var(--space-4);
  border: none;
  border-radius: var(--radius-md);
  cursor: pointer;
  font-size: 12px;
  font-weight: 600;
  transition: all var(--transition-fast);
  white-space: nowrap;
}

.send-btn {
  background: var(--accent);
  color: #fff;
}
.send-btn:hover:not(:disabled) {
  background: var(--accent-hover);
}
.send-btn:disabled { opacity: 0.4; cursor: not-allowed; }

.send-arrow { font-size: 14px; }

.stop-btn {
  background: var(--error);
  color: #fff;
}
.stop-btn:hover { background: #dc2626; }

.stop-icon { font-size: 10px; }

/* ── spinner ── */
.mini-spinner {
  width: 10px;
  height: 10px;
  border: 2px solid var(--border);
  border-top-color: var(--accent);
  border-radius: 50%;
  display: inline-block;
  animation: spin 0.6s linear infinite;
}

@keyframes spin {
  to { transform: rotate(360deg); }
}
</style>
