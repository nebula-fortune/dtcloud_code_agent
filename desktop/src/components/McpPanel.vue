<script setup lang="ts">
import { ref, onMounted, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";

const props = defineProps<{ visible: boolean }>();
const emit = defineEmits<{ close: [] }>();

interface McpServer {
  name: string;
  command: string;
  args: string[];
  source: string;
}

const servers = ref<McpServer[]>([]);
const loading = ref(false);
const showInstall = ref(false);
const gitUrl = ref("");
const installName = ref("");
const installing = ref(false);

const load = async () => {
  loading.value = true;
  try { servers.value = await invoke<McpServer[]>("list_mcp_servers"); } catch { servers.value = []; }
  loading.value = false;
};

watch(() => props.visible, (v) => { if (v) load(); });

const install = async () => {
  if (!gitUrl.value.trim()) return;
  installing.value = true;
  try {
    await invoke("install_mcp_server", { gitUrl: gitUrl.value, name: installName.value || null });
    gitUrl.value = ""; installName.value = ""; showInstall.value = false;
    await load();
  } catch (e) { alert(`安装失败: ${e}`); }
  installing.value = false;
};

const uninstall = async (name: string) => {
  if (!confirm(`确定卸载插件 "${name}"？`)) return;
  try { await invoke("uninstall_mcp_server", { name }); await load(); } catch (e) { alert(`卸载失败: ${e}`); }
};

onMounted(() => { if (props.visible) load(); });
</script>

<template>
  <div class="mcp-panel" v-show="visible">
    <div class="mcp-header">
      <span>🔌 MCP 插件</span>
      <button class="add-btn" @click="showInstall = !showInstall">➕</button>
      <button class="close-btn" @click="emit('close')">✕</button>
    </div>
    <div class="install-form" v-if="showInstall">
      <input v-model="gitUrl" placeholder="Git 仓库地址 (https://...)" class="form-input" />
      <input v-model="installName" placeholder="名称（可选）" class="form-input" />
      <button class="confirm-btn" @click="install" :disabled="installing">
        {{ installing ? '安装中...' : '📥 安装' }}
      </button>
    </div>
    <div class="mcp-list">
      <div v-if="loading" class="loading">加载中...</div>
      <div v-else-if="servers.length === 0" class="empty">
        <p>没有已安装的 MCP 插件</p>
        <p class="hint">点击 ➕ 从 Git 仓库安装</p>
      </div>
      <div v-for="s in servers" :key="s.name" class="server-card">
        <div class="sc-info">
          <span class="sc-name">🔌 {{ s.name }}</span>
          <span class="sc-command" v-if="s.command">{{ s.command }} {{ s.args.join(' ') }}</span>
        </div>
        <span class="sc-source" :class="s.source">{{ s.source === 'global' ? '全局' : '项目' }}</span>
        <button class="sc-uninstall" @click="uninstall(s.name)">🗑️</button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.mcp-panel { display: flex; flex-direction: column; height: 100%; background: var(--bg-primary); }
.mcp-header { display: flex; align-items: center; gap: 6px; padding: 4px 12px; background: var(--bg-tertiary); border-bottom: 1px solid var(--border); font-size: 12px; font-weight: 600; }
.add-btn, .close-btn { background: none; border: none; color: var(--text-muted); cursor: pointer; font-size: 14px; padding: 2px 6px; }
.add-btn { margin-left: auto; }
.close-btn:hover { color: var(--accent); }
.install-form { display: flex; gap: 4px; padding: 8px 12px; border-bottom: 1px solid var(--border); flex-wrap: wrap; }
.form-input { flex: 1; min-width: 120px; padding: 5px 10px; background: var(--bg-secondary); border: 1px solid var(--border); border-radius: 4px; color: var(--text-primary); font-size: 12px; outline: none; }
.form-input:focus { border-color: var(--accent); }
.confirm-btn { padding: 5px 14px; background: var(--accent); color: #fff; border: none; border-radius: 4px; cursor: pointer; font-size: 12px; }
.confirm-btn:disabled { opacity: 0.5; }
.mcp-list { flex: 1; overflow-y: auto; padding: 8px 12px; }
.loading, .empty { padding: 20px; text-align: center; color: var(--text-muted); font-size: 12px; }
.empty .hint { font-size: 11px; margin-top: 4px; }
.server-card { display: flex; align-items: center; gap: 8px; padding: 8px 10px; margin-bottom: 4px; background: var(--bg-secondary); border: 1px solid var(--border); border-radius: 6px; }
.sc-info { flex: 1; display: flex; flex-direction: column; gap: 2px; min-width: 0; }
.sc-name { font-size: 13px; font-weight: 600; color: var(--text-primary); }
.sc-command { font-size: 10px; color: var(--text-muted); font-family: var(--font-mono); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.sc-source { font-size: 9px; padding: 1px 5px; border-radius: 3px; }
.sc-source.global { background: rgba(96,165,250,0.2); color: #60a5fa; }
.sc-source.project { background: rgba(74,222,128,0.2); color: #4ade80; }
.sc-uninstall { background: none; border: none; cursor: pointer; font-size: 12px; opacity: 0.5; }
.sc-uninstall:hover { opacity: 1; }
</style>
