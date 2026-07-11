<script setup lang="ts">
import { ref, nextTick, onMounted, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import ContextPicker from "./ContextPicker.vue";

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

// # 上下文引用
const contextPickerVisible = ref(false);
const selectedContexts = ref<SelectedContext[]>([]);
const projectPath = ref<string>("");

// 检测输入中的 #
const onInputChange = () => {
  const text = input.value;
  const lastHash = text.lastIndexOf("#");
  if (lastHash !== -1) {
    // 检查 # 后面是否都是合法搜索字符
    const afterHash = text.substring(lastHash + 1);
    // 只在 # 前面是空格、换行或开头时触发
    const beforeHash = lastHash > 0 ? text[lastHash - 1] : " ";
    if (beforeHash === " " || beforeHash === "\n" || lastHash === 0) {
      // 没有空白字符才弹选择器
      if (!afterHash.includes(" ") && !afterHash.includes("\n")) {
        contextPickerVisible.value = true;
        return;
      }
    }
  }
  contextPickerVisible.value = false;
};

// 选择上下文文件
const onContextSelect = (item: SelectedContext) => {
  selectedContexts.value.push(item);
  // 从输入中移除 #xxx
  const lastHash = input.value.lastIndexOf("#");
  if (lastHash !== -1) {
    input.value = input.value.substring(0, lastHash).replace(/\s+$/, "");
  }
  contextPickerVisible.value = false;
};

// 移除已选上下文
const removeContext = (idx: number) => {
  selectedContexts.value.splice(idx, 1);
};

// 加载项目路径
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

const formatTime = (s: number): string => {
  const m = Math.floor(s / 60);
  const sec = s % 60;
  return `${m.toString().padStart(2, "0")}:${sec.toString().padStart(2, "0")}`;
};

const startTimer = () => {
  elapsed.value = 0;
  if (timer) clearInterval(timer);
  timer = window.setInterval(() => {
    elapsed.value++;
  }, 1000);
};

const stopTimer = () => {
  if (timer) {
    clearInterval(timer);
    timer = null;
  }
};

const send = async () => {
  let text = input.value.trim();
  if (!text || streaming.value) return;

  // 拼接 # 上下文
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

  messages.value.push({
    role: "user",
    content: text,
    id: `u-${++msgId}`,
  });
  input.value = "";
  streaming.value = true;
  startTimer();
  scrollToBottom();

  // 调用 Rust 后端
  try {
    // 先注册事件监听（避免错过早期事件）
    const unlisten = await listen<ToolEvent>("chat-event", (event) => {
      const e = event.payload;
      switch (e.event_type) {
        case "text": {
          const last = messages.value[messages.value.length - 1];
          if (last && last.role === "assistant" && last.id.startsWith("a-stream-")) {
            last.content += e.data;
          } else {
            messages.value.push({
              role: "assistant",
              content: e.data,
              id: `a-stream-${++msgId}`,
            });
          }
          scrollToBottom();
          break;
        }
        case "tool_call": {
          toolCards.value.push({
            id: `tc-${++msgId}`,
            name: e.data,
            icon: getToolIcon(e.data),
            status: "running",
            expanded: false,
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
          messages.value.push({
            role: "assistant",
            content: `❌ 错误: ${e.data}`,
            id: `e-${++msgId}`,
          });
          streaming.value = false;
          stopTimer();
          scrollToBottom();
          break;
      }
    });

    // 等待 done 后取消监听
    const checkDone = setInterval(() => {
      if (!streaming.value) {
        clearInterval(checkDone);
        unlisten();
      }
    }, 500);

    // 现在调用后端（事件监听已就绪）
    await invoke("chat_send", { message: text });
  } catch (e) {
    messages.value.push({
      role: "assistant",
      content: `❌ 错误: ${e}`,
      id: `e-${++msgId}`,
    });
    streaming.value = false;
    stopTimer();
    scrollToBottom();
  }
};

const stop = async () => {
  try {
    await invoke("chat_cancel");
  } catch {}
  streaming.value = false;
  stopTimer();
};

const renderMarkdown = (text: string): string => {
  let html = text;
  html = html.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  html = html.replace(/```(\w*)\n?([\s\S]*?)```/g, (_, l, c) => `<pre><code>${c.trimEnd()}</code></pre>`);
  html = html.replace(/`([^`]+)`/g, "<code>$1</code>");
  html = html.replace(/^### (.+)$/gm, "<h3>$1</h3>");
  html = html.replace(/^## (.+)$/gm, "<h2>$1</h2>");
  html = html.replace(/^# (.+)$/gm, "<h1>$1</h1>");
  html = html.replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>");
  html = html.replace(/\*([^*\n]+)\*(?!\*)/g, "<em>$1</em>");
  html = html.replace(/^[-*] (.+)$/gm, "<li>$1</li>");
  html = html.replace(/(<li>.*?<\/li>\n?)+/g, "<ul>$&</ul>");
  html = html.replace(/^\d+\. (.+)$/gm, "<li>$1</li>");
  html = html.replace(/\n\n/g, "</p><p>");
  return `<p>${html}</p>`;
};

// 工具图标映射
const getToolIcon = (name: string): string => {
  const icons: Record<string, string> = {
    bash: "💻", read_file: "📖", write_file: "📝", edit_file: "✏️",
    grep: "🔍", glob: "📂", list_directory: "📁", search_replace: "🔄",
    web_search: "🌐", web_fetch: "🌐", ask_user: "❓", todowrite: "📋",
    code_review: "🔍", open_file: "📂", move_file: "📦", read_image: "🖼️",
    list_symbols: "🔣", read_symbol: "🔣", find_references: "🔗",
    trace_callers: "📞", trace_callees: "📞", trace_chain: "🔗",
    blast_radius: "💥", file_dependencies: "📊", use_skill: "⚡",
    plan_exit: "📋", auto_fix: "🔧", change_dir: "📁",
    remember: "🧠", recall: "🧠", forget: "🧠",
  };
  return icons[name] || "⚙️";
};

// 展开/折叠工具卡片
const toggleToolCard = (card: ToolCard) => {
  card.expanded = !card.expanded;
};

// 清空工具卡片（新对话时）
const clearToolCards = () => {
  toolCards.value = [];
};

onMounted(() => {
  loadProjectPath();
  // 加载历史
  invoke<Message[]>("chat_history").then((h) => {
    if (h && h.length > 0) {
      messages.value = h;
      scrollToBottom();
    }
  }).catch(() => {});
});
</script>

<template>
  <div class="chat-panel">
    <div class="header">
      <span>🤖 AI 助手</span>
      <span class="timer" v-if="streaming">⏱ {{ formatTime(elapsed) }}</span>
    </div>

    <div ref="chatRef" class="messages">
      <div v-if="messages.length === 0" class="welcome">
        <div class="welcome-icon">👋</div>
        <p class="welcome-title">你好！很高兴为你服务</p>
        <p class="welcome-desc">我是 DTCloud 编程智能体，有什么可以帮你的？</p>
      </div>

      <div
        v-for="msg in messages"
        :key="msg.id"
        :class="['msg', msg.role]"
      >
        <template v-if="msg.role === 'tool'">
          <div class="tool-msg">{{ msg.content }}</div>
        </template>
        <template v-else>
          <div
            class="bubble"
            v-html="renderMarkdown(msg.content)"
          ></div>
        </template>
      </div>

      <!-- 工具调用卡片 -->
      <div v-for="card in toolCards" :key="card.id" class="tool-card-wrap">
        <div :class="['tool-card', card.status]" @click="toggleToolCard(card)">
          <span class="tc-icon">{{ card.icon }}</span>
          <span class="tc-name">{{ card.name }}</span>
          <span class="tc-status">
            <span v-if="card.status === 'running'" class="mini-spinner"></span>
            <span v-else-if="card.status === 'done'">✓</span>
            <span v-else-if="card.status === 'error'">✗</span>
          </span>
          <span class="tc-expand" v-if="card.result">{{ card.expanded ? '▲' : '▼' }}</span>
        </div>
        <div class="tc-detail" v-if="card.expanded && card.result">
          <pre>{{ card.result }}</pre>
        </div>
      </div>
    </div>

    <div class="input-area">
      <!-- 已选上下文标签 -->
      <div class="context-tags" v-if="selectedContexts.length > 0">
        <span
          v-for="(ctx, i) in selectedContexts"
          :key="ctx.path"
          class="context-tag"
        >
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
      <textarea
        v-model="input"
        placeholder="输入消息... (# 添加文件上下文，Shift+Enter 换行)"
        @keydown.enter.exact.prevent="send"
        @keydown.enter.shift.exact="input += '\n'"
        :disabled="streaming"
        rows="1"
      ></textarea>
      <button v-if="!streaming" class="send-btn" @click="send" :disabled="!input.trim()">
        发送
      </button>
      <button v-else class="stop-btn" @click="stop">
        ■ 停止
      </button>
    </div>
  </div>
</template>

<style scoped>
.chat-panel {
  display: flex;
  flex-direction: column;
  height: 100%;
  background: var(--bg-secondary);
}

.header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 8px 14px;
  border-bottom: 1px solid var(--border);
  font-size: 13px;
  font-weight: 600;
}

.timer {
  font-size: 12px;
  color: var(--success);
  font-family: var(--font-mono);
}

.messages {
  flex: 1;
  overflow-y: auto;
  padding: 14px;
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.welcome {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  flex: 1;
  text-align: center;
  gap: 8px;
}

.welcome-icon { font-size: 36px; }
.welcome-title { font-size: 15px; font-weight: 600; color: var(--text-primary); }
.welcome-desc { font-size: 13px; color: var(--text-muted); }

.msg { animation: fadeIn 0.2s ease; }

@keyframes fadeIn {
  from { opacity: 0; transform: translateY(4px); }
  to { opacity: 1; transform: translateY(0); }
}

.msg.user .bubble {
  background: linear-gradient(135deg, #2a1a4e, #1a1a4e);
  color: #fff;
  margin-left: 40px;
  border-radius: 12px 12px 4px 12px;
}

.msg.assistant .bubble {
  background: var(--bg-tertiary);
  color: var(--text-primary);
  margin-right: 40px;
  border-radius: 12px 12px 12px 4px;
  border: 1px solid var(--border);
}

.bubble {
  padding: 10px 14px;
  font-size: 13px;
  line-height: 1.6;
}

.bubble :deep(h1) { font-size: 16px; font-weight: 700; margin: 8px 0 4px; color: #fff; }
.bubble :deep(h2) { font-size: 14px; font-weight: 700; margin: 8px 0 4px; color: #fff; }
.bubble :deep(h3) { font-size: 13px; font-weight: 600; margin: 6px 0 2px; color: #fff; }
.bubble :deep(p) { margin: 0 0 6px; }
.bubble :deep(p:last-child) { margin-bottom: 0; }
.bubble :deep(strong) { color: #fff; }
.bubble :deep(code) { background: #2a2a5a; padding: 1px 5px; border-radius: 3px; font-family: var(--font-mono); font-size: 12px; }
.bubble :deep(pre) { background: #0a0a1a; padding: 10px; border-radius: 6px; overflow-x: auto; margin: 6px 0; }
.bubble :deep(pre code) { background: none; padding: 0; }
.bubble :deep(ul) { margin: 4px 0 6px; padding-left: 18px; }
.bubble :deep(li) { margin: 2px 0; }

.tool-msg {
  font-family: var(--font-mono);
  font-size: 12px;
  color: var(--success);
  background: rgba(74, 222, 128, 0.08);
  padding: 4px 10px;
  border-radius: 4px;
  margin: 0 40px;
}

/* 工具卡片 */
.tool-card-wrap { margin: 0 40px; }

.tool-card {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 4px 10px;
  background: rgba(42, 42, 90, 0.3);
  border: 1px solid var(--border);
  border-radius: 6px;
  font-size: 12px;
  cursor: pointer;
  transition: all 0.15s;
}

.tool-card:hover { border-color: var(--accent); }
.tool-card.running { border-left: 3px solid var(--accent); }
.tool-card.done { border-left: 3px solid var(--success); }
.tool-card.error { border-left: 3px solid #ef4444; }

.tc-icon { font-size: 13px; }
.tc-name { font-family: var(--font-mono); color: var(--text-primary); flex: 1; }
.tc-status { font-size: 12px; }
.tc-expand { font-size: 10px; color: var(--text-muted); }

.mini-spinner {
  width: 10px; height: 10px; border: 2px solid rgba(255,255,255,0.2);
  border-top-color: var(--accent); border-radius: 50%; display: inline-block;
  animation: spin 0.6s linear infinite;
}

.tc-detail {
  margin-top: 2px;
  background: #0a0a1a;
  border: 1px solid var(--border);
  border-radius: 4px;
  padding: 8px;
  max-height: 200px;
  overflow-y: auto;
}

.tc-detail pre {
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--text-muted);
  white-space: pre-wrap;
  word-break: break-all;
}

.input-area {
  display: flex;
  gap: 8px;
  padding: 10px 14px;
  border-top: 1px solid var(--border);
  background: var(--bg-tertiary);
  position: relative;
  flex-wrap: wrap;
}

.context-tags {
  display: flex;
  gap: 4px;
  flex-wrap: wrap;
  width: 100%;
}

.context-tag {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 2px 8px;
  background: rgba(233, 69, 96, 0.12);
  border: 1px solid rgba(233, 69, 96, 0.3);
  border-radius: 12px;
  font-size: 11px;
  color: var(--accent);
}

.tag-remove {
  background: none;
  border: none;
  color: var(--accent);
  cursor: pointer;
  font-size: 10px;
  padding: 0;
  line-height: 1;
}

.tag-remove:hover { color: #fff; }

textarea {
  flex: 1;
  padding: 10px 14px;
  background: var(--bg-primary);
  border: 1px solid var(--border);
  border-radius: 8px;
  color: var(--text-primary);
  font-size: 13px;
  font-family: var(--font-sans);
  resize: none;
  outline: none;
  max-height: 120px;
  line-height: 1.5;
}

textarea:focus { border-color: var(--accent); }
textarea::placeholder { color: #555; }

.send-btn, .stop-btn {
  padding: 8px 18px;
  border: none;
  border-radius: 8px;
  cursor: pointer;
  font-size: 13px;
  font-weight: 600;
  transition: all 0.15s;
}

.send-btn {
  background: linear-gradient(135deg, var(--accent), var(--accent-hover));
  color: #fff;
}

.send-btn:hover:not(:disabled) {
  transform: translateY(-1px);
  box-shadow: 0 4px 12px rgba(233, 69, 96, 0.3);
}

.send-btn:disabled { opacity: 0.4; cursor: not-allowed; }

.stop-btn {
  background: #dc2626;
  color: #fff;
}

.stop-btn:hover { background: #b91c1c; }
</style>
