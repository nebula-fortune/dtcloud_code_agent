<script setup lang="ts">
import { ref, onMounted, watch } from "vue";

const props = defineProps<{ visible: boolean }>();
defineEmits<{ close: [] }>();

const url = ref<string>("https://www.baidu.com");
const inputUrl = ref<string>("");
const iframeRef = ref<HTMLIFrameElement | null>(null);
const loading = ref(false);
const canGoBack = ref(false);
const canGoForward = ref(false);
const history = ref<string[]>([]);
const historyIndex = ref(-1);

const navigate = (target?: string) => {
  let u = (target ?? inputUrl.value).trim();
  if (!u) return;
  // 自动补全协议
  if (!u.startsWith("http://") && !u.startsWith("https://")) {
    // 检查是否是域名
    if (u.includes(".") && !u.includes(" ")) {
      u = "https://" + u;
    } else {
      // 当作搜索关键词
      u = "https://www.baidu.com/s?wd=" + encodeURIComponent(u);
    }
  }
  url.value = u;
  inputUrl.value = u;
  loading.value = true;

  // 更新历史
  if (historyIndex.value < history.value.length - 1) {
    history.value = history.value.slice(0, historyIndex.value + 1);
  }
  history.value.push(u);
  historyIndex.value = history.value.length - 1;
  canGoBack.value = historyIndex.value > 0;
  canGoForward.value = false;
};

const goBack = () => {
  if (historyIndex.value > 0) {
    historyIndex.value--;
    url.value = history.value[historyIndex.value];
    inputUrl.value = url.value;
    loading.value = true;
    canGoBack.value = historyIndex.value > 0;
    canGoForward.value = true;
  }
};

const goForward = () => {
  if (historyIndex.value < history.value.length - 1) {
    historyIndex.value++;
    url.value = history.value[historyIndex.value];
    inputUrl.value = url.value;
    loading.value = true;
    canGoBack.value = true;
    canGoForward.value = historyIndex.value < history.value.length - 1;
  }
};

const reload = () => {
  loading.value = true;
  if (iframeRef.value) {
    const src = iframeRef.value.src;
    iframeRef.value.src = "";
    setTimeout(() => {
      if (iframeRef.value) iframeRef.value.src = src;
    }, 50);
  }
};

const goHome = () => {
  navigate("https://www.baidu.com");
};

const onLoad = () => {
  loading.value = false;
};

const onKeyDown = (e: KeyboardEvent) => {
  if (e.key === "Enter") {
    e.preventDefault();
    navigate();
  }
};

const quickLinks = [
  { name: "百度", url: "https://www.baidu.com", icon: "🔍" },
  { name: "Gitee", url: "https://gitee.com", icon: "📦" },
  { name: "DTCloud", url: "https://gitee.com/dtcloud360/dtcloud.git", icon: "☁️" },
  { name: "DTCloud 规范", url: "https://gitee.com/open_product/company-ai-rules.git", icon: "📋" },
  { name: "GitHub", url: "https://github.com", icon: "🐙" },
  { name: "MDN", url: "https://developer.mozilla.org", icon: "📖" },
];

watch(
  () => props.visible,
  (v) => {
    if (v && !inputUrl.value) {
      inputUrl.value = url.value;
    }
  }
);

onMounted(() => {
  inputUrl.value = url.value;
});
</script>

<template>
  <div class="browser-panel" v-show="visible">
    <!-- 工具栏 -->
    <div class="browser-toolbar">
      <button class="nav-btn" @click="goBack" :disabled="!canGoBack" title="后退">←</button>
      <button class="nav-btn" @click="goForward" :disabled="!canGoForward" title="前进">→</button>
      <button class="nav-btn" @click="reload" title="刷新">🔄</button>
      <button class="nav-btn" @click="goHome" title="主页">🏠</button>
      <div class="url-bar">
        <span class="url-icon">🔒</span>
        <input
          v-model="inputUrl"
          @keydown="onKeyDown"
          placeholder="搜索或输入网址..."
          class="url-input"
        />
        <button class="go-btn" @click="navigate()" title="访问">→</button>
      </div>
      <button class="close-btn" @click="$emit('close')" title="关闭">✕</button>
    </div>

    <!-- 快捷链接 -->
    <div class="quick-links">
      <button
        v-for="link in quickLinks"
        :key="link.url"
        class="quick-link"
        @click="navigate(link.url)"
        :title="link.url"
      >
        <span class="ql-icon">{{ link.icon }}</span>
        <span class="ql-name">{{ link.name }}</span>
      </button>
    </div>

    <!-- 加载指示器 -->
    <div class="loading-bar" v-if="loading">
      <div class="loading-progress"></div>
    </div>

    <!-- WebView（iframe） -->
    <div class="browser-content">
      <iframe
        ref="iframeRef"
        :src="url"
        @load="onLoad"
        class="web-view"
        sandbox="allow-same-origin allow-scripts allow-popups allow-forms allow-pointer-lock"
        referrerpolicy="no-referrer"
      ></iframe>
      <div class="blocked-notice" v-if="false">
        <div class="blocked-content">
          <p>🔒 部分网站可能限制嵌入显示</p>
          <a :href="url" target="_blank" class="open-external">在新窗口打开 ↗</a>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.browser-panel {
  display: flex;
  flex-direction: column;
  height: 100%;
  background: var(--bg-primary);
}

.browser-toolbar {
  display: flex;
  align-items: center;
  gap: 4px;
  padding: 4px 8px;
  background: var(--bg-tertiary);
  border-bottom: 1px solid var(--border);
}

.nav-btn {
  width: 28px;
  height: 28px;
  border: none;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
  border-radius: 4px;
  font-size: 14px;
  transition: all 0.15s;
}

.nav-btn:hover:not(:disabled) {
  background: rgba(255,255,255,0.08);
  color: var(--text-primary);
}

.nav-btn:disabled {
  opacity: 0.3;
  cursor: not-allowed;
}

.url-bar {
  flex: 1;
  display: flex;
  align-items: center;
  background: var(--bg-primary);
  border: 1px solid var(--border);
  border-radius: 14px;
  padding: 0 4px 0 10px;
  margin: 0 4px;
}

.url-bar:focus-within {
  border-color: var(--accent);
}

.url-icon {
  font-size: 10px;
  color: var(--success);
}

.url-input {
  flex: 1;
  border: none;
  background: transparent;
  color: var(--text-primary);
  font-size: 12px;
  padding: 5px 8px;
  outline: none;
}

.url-input::placeholder {
  color: #555;
}

.go-btn {
  width: 24px;
  height: 24px;
  border: none;
  background: var(--accent);
  color: #fff;
  cursor: pointer;
  border-radius: 50%;
  font-size: 11px;
}

.go-btn:hover {
  background: var(--accent-hover);
}

.close-btn {
  width: 28px;
  height: 28px;
  border: none;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
  border-radius: 4px;
  font-size: 14px;
}

.close-btn:hover {
  color: var(--accent);
}

.quick-links {
  display: flex;
  gap: 4px;
  padding: 4px 8px;
  background: var(--bg-secondary);
  border-bottom: 1px solid var(--border);
  overflow-x: auto;
}

.quick-link {
  display: flex;
  align-items: center;
  gap: 4px;
  padding: 3px 10px;
  border: 1px solid var(--border);
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
  border-radius: 12px;
  font-size: 11px;
  white-space: nowrap;
  transition: all 0.15s;
}

.quick-link:hover {
  border-color: var(--accent);
  color: var(--text-primary);
  background: rgba(233,69,96,0.08);
}

.ql-icon {
  font-size: 12px;
}

.loading-bar {
  height: 2px;
  background: var(--bg-tertiary);
  overflow: hidden;
}

.loading-progress {
  height: 100%;
  width: 40%;
  background: var(--accent);
  animation: slide 1.2s ease-in-out infinite;
}

@keyframes slide {
  0% { transform: translateX(-100%); }
  100% { transform: translateX(350%); }
}

.browser-content {
  flex: 1;
  position: relative;
  overflow: hidden;
  background: #fff;
}

.web-view {
  width: 100%;
  height: 100%;
  border: none;
  background: #fff;
}

.blocked-notice {
  position: absolute;
  inset: 0;
  display: flex;
  align-items: center;
  justify-content: center;
  background: var(--bg-primary);
}

.blocked-content {
  text-align: center;
  color: var(--text-muted);
  font-size: 13px;
}

.open-external {
  display: inline-block;
  margin-top: 8px;
  color: var(--accent);
  text-decoration: none;
  font-size: 12px;
}

.open-external:hover {
  text-decoration: underline;
}
</style>
