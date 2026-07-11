<script setup lang="ts">
import { ref, onMounted } from "vue";
import { invoke } from "@tauri-apps/api/core";

const props = defineProps<{ visible: boolean }>();
const emit = defineEmits<{ close: [] }>();

const settings = ref({
  theme: "dark",
  fontSize: 13,
  fontFamily: "'JetBrains Mono', 'Fira Code', monospace",
  tabSize: 4,
  wordWrap: false,
  minimap: false,
  autoSave: false,
  apiProvider: "",
  apiModel: "",
  apiKey: "",
  apiBaseUrl: "",
  language: "zh-CN",
});

const saved = ref(false);

const loadSettings = () => {
  try {
    const raw = localStorage.getItem("dtcloud-settings");
    if (raw) Object.assign(settings.value, JSON.parse(raw));
  } catch {}
};

const saveSettings = () => {
  localStorage.setItem("dtcloud-settings", JSON.stringify(settings.value));
  saved.value = true;
  setTimeout(() => (saved.value = false), 2000);
};

const testApi = async () => {
  if (!settings.value.apiKey) { alert("请先输入 API Key"); return; }
  try {
    const r = await fetch(`${settings.value.apiBaseUrl}/chat/completions`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        Authorization: `Bearer ${settings.value.apiKey}`,
      },
      body: JSON.stringify({
        model: settings.value.apiModel,
        messages: [{ role: "user", content: "hi" }],
        max_tokens: 5,
      }),
    });
    if (r.ok) alert("✅ API 连接成功！");
    else alert(`❌ API 错误: ${r.status}`);
  } catch (e) {
    alert(`❌ 连接失败: ${e}`);
  }
};

onMounted(() => loadSettings());
</script>

<template>
  <div class="settings-panel" v-show="visible">
    <div class="sp-header">
      <span>⚙️ 设置</span>
      <button class="close-btn" @click="emit('close')">✕</button>
    </div>
    <div class="sp-body">
      <!-- 编辑器设置 -->
      <div class="section">
        <h3>📝 编辑器</h3>
        <div class="row">
          <label>字体大小</label>
          <input v-model.number="settings.fontSize" type="number" min="10" max="24" class="input" />
        </div>
        <div class="row">
          <label>Tab 大小</label>
          <select v-model.number="settings.tabSize" class="select">
            <option :value="2">2</option>
            <option :value="4">4</option>
            <option :value="8">8</option>
          </select>
        </div>
        <div class="row">
          <label>字体</label>
          <input v-model="settings.fontFamily" class="input" />
        </div>
        <div class="row">
          <label>自动换行</label>
          <input type="checkbox" v-model="settings.wordWrap" />
        </div>
        <div class="row">
          <label>小地图</label>
          <input type="checkbox" v-model="settings.minimap" />
        </div>
      </div>

      <!-- AI 设置 -->
      <div class="section">
        <h3>🤖 AI 模型</h3>
        <div class="row">
          <label>Provider 名称</label>
          <input v-model="settings.apiProvider" placeholder="deepseek" class="input" />
        </div>
        <div class="row">
          <label>模型</label>
          <input v-model="settings.apiModel" placeholder="deepseek-chat" class="input" />
        </div>
        <div class="row">
          <label>API Base URL</label>
          <input v-model="settings.apiBaseUrl" placeholder="https://api.deepseek.com" class="input" />
        </div>
        <div class="row">
          <label>API Key</label>
          <input v-model="settings.apiKey" type="password" placeholder="sk-..." class="input" />
        </div>
        <button class="btn" @click="testApi">🔌 测试连接</button>
      </div>

      <!-- 界面设置 -->
      <div class="section">
        <h3>🎨 界面</h3>
        <div class="row">
          <label>语言</label>
          <select v-model="settings.language" class="select">
            <option value="zh-CN">中文</option>
            <option value="en">English</option>
          </select>
        </div>
        <div class="row">
          <label>自动保存</label>
          <input type="checkbox" v-model="settings.autoSave" />
        </div>
      </div>

      <div class="actions">
        <button class="save-btn" @click="saveSettings">
          {{ saved ? '✅ 已保存' : '💾 保存设置' }}
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.settings-panel { display: flex; flex-direction: column; height: 100%; background: var(--bg-primary); }
.sp-header { display: flex; align-items: center; justify-content: space-between; padding: 4px 12px; background: var(--bg-tertiary); border-bottom: 1px solid var(--border); font-size: 12px; font-weight: 600; }
.close-btn { background: none; border: none; color: var(--text-muted); cursor: pointer; font-size: 14px; }
.close-btn:hover { color: var(--accent); }
.sp-body { flex: 1; overflow-y: auto; padding: 12px; }
.section { padding: 12px; margin-bottom: 12px; background: var(--bg-secondary); border: 1px solid var(--border); border-radius: 8px; }
.section h3 { font-size: 13px; color: var(--text-primary); margin-bottom: 10px; }
.row { display: flex; align-items: center; justify-content: space-between; margin-bottom: 8px; gap: 10px; }
.row label { font-size: 12px; color: var(--text-muted); flex-shrink: 0; width: 100px; }
.input { flex: 1; padding: 4px 8px; background: var(--bg-primary); border: 1px solid var(--border); border-radius: 4px; color: var(--text-primary); font-size: 12px; outline: none; }
.input:focus { border-color: var(--accent); }
.select { padding: 4px 8px; background: var(--bg-primary); border: 1px solid var(--border); border-radius: 4px; color: var(--text-primary); font-size: 12px; }
.btn { padding: 5px 14px; background: var(--bg-tertiary); color: var(--text-primary); border: 1px solid var(--border); border-radius: 4px; cursor: pointer; font-size: 12px; margin-top: 4px; }
.btn:hover { border-color: var(--accent); }
.actions { padding: 8px 0; }
.save-btn { width: 100%; padding: 8px; background: var(--accent); color: #fff; border: none; border-radius: 6px; cursor: pointer; font-size: 13px; font-weight: 600; }
.save-btn:hover { background: var(--accent-hover); }
</style>
