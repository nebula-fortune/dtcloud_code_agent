<script setup lang="ts">
import { ref, nextTick, onMounted } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

interface Message {
  role: "user" | "assistant" | "tool";
  content: string;
  id: string;
}

interface ToolEvent {
  type: "text" | "tool_call" | "tool_result" | "done" | "error";
  data: string;
}

const messages = ref<Message[]>([]);
const input = ref("");
const streaming = ref(false);
const elapsed = ref(0);
const chatRef = ref<HTMLElement | null>(null);
let msgId = 0;
let timer: number | null = null;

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
  const text = input.value.trim();
  if (!text || streaming.value) return;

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
    await invoke("chat_send", { message: text });
    // 监听流式事件
    const unlisten = await listen<ToolEvent>("chat-event", (event) => {
      const e = event.payload;
      switch (e.type) {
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
        case "tool_call":
          messages.value.push({
            role: "tool",
            content: `⚙ ${e.data}`,
            id: `t-${++msgId}`,
          });
          scrollToBottom();
          break;
        case "tool_result":
          messages.value.push({
            role: "tool",
            content: `  ✓ ${e.data.slice(0, 100)}`,
            id: `tr-${++msgId}`,
          });
          scrollToBottom();
          break;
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

onMounted(() => {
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
    </div>

    <div class="input-area">
      <textarea
        v-model="input"
        placeholder="输入消息... (Shift+Enter 换行)"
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

.input-area {
  display: flex;
  gap: 8px;
  padding: 10px 14px;
  border-top: 1px solid var(--border);
  background: var(--bg-tertiary);
}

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
