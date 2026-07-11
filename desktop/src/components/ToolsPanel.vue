<script setup lang="ts">
import { ref, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";

const props = defineProps<{ visible: boolean }>();
const emit = defineEmits<{ close: [] }>();

// SSH
const sshHost = ref(""); const sshPort = ref(22); const sshUser = ref("");
const sshName = ref(""); const sshStatus = ref("");
const sshResult = ref("");

// Spec
const specReq = ref(""); const specResult = ref(""); const specPhase = ref<"idle"|"generating"|"done">("idle");

// DTCloud
const moduleName = ref(""); const moduleDir = ref(""); const createResult = ref("");

const testSsh = async () => {
  sshStatus.value = "测试中...";
  try { sshResult.value = await invoke("ssh_test", { host: sshHost.value, port: Number(sshPort.value), user: sshUser.value }); sshStatus.value = "✅"; }
  catch (e) { sshResult.value = String(e); sshStatus.value = "❌"; }
};

const saveSsh = async () => {
  try { await invoke("ssh_save", { name: sshName.value || sshHost.value, host: sshHost.value, port: Number(sshPort.value), user: sshUser.value }); alert("✅ 已保存"); }
  catch (e) { alert(`保存失败: ${e}`); }
};

const genSpec = async () => {
  if (!specReq.value.trim()) return;
  specPhase.value = "generating";
  const { listen } = await import("@tauri-apps/api/event");
  const unlisten = await listen<{event_type:string; data:string}>("spec-event", (e) => {
    const ev = e.payload;
    if (ev.event_type === "result") { specResult.value = ev.data; specPhase.value = "done"; }
    if (ev.event_type === "done") unlisten();
  });
  try { await invoke("spec_generate", { requirement: specReq.value }); } catch (e) { specResult.value = String(e); specPhase.value = "done"; }
};

const createModule = async () => {
  if (!moduleName.value.trim()) return;
  try {
    createResult.value = await invoke("dtcloud_create_module", { moduleName: moduleName.value, targetDir: moduleDir.value || "." });
    alert(`✅ 模块已创建: ${createResult.value}`);
  } catch (e) { alert(`创建失败: ${e}`); }
};
</script>

<template>
  <div class="tools-panel" v-show="visible">
    <div class="tp-header">
      <span>🛠️ 高级工具</span>
      <button class="close-btn" @click="emit('close')">✕</button>
    </div>
    <div class="tp-body">
      <!-- SSH 远程开发 -->
      <div class="section">
        <h3>🔌 SSH 远程开发</h3>
        <div class="form-row">
          <input v-model="sshHost" placeholder="主机地址" class="input" />
          <input v-model.number="sshPort" type="number" placeholder="端口" class="input port" />
        </div>
        <div class="form-row">
          <input v-model="sshUser" placeholder="用户名" class="input" />
          <input v-model="sshName" placeholder="配置名称（可选）" class="input" />
        </div>
        <div class="actions">
          <button class="btn" @click="testSsh">测试连接</button>
          <button class="btn" @click="saveSsh">保存</button>
        </div>
        <div class="result" v-if="sshResult">{{ sshStatus }} {{ sshResult }}</div>
      </div>

      <!-- Spec/Plan 工作流 -->
      <div class="section">
        <h3>📋 Spec 规格生成</h3>
        <textarea v-model="specReq" placeholder="描述你的项目需求..." class="textarea" rows="3"></textarea>
        <div class="actions">
          <button class="btn primary" @click="genSpec" :disabled="specPhase==='generating'">
            {{ specPhase === 'generating' ? '生成中...' : '🚀 生成 Spec' }}
          </button>
        </div>
        <div class="result-md" v-if="specResult" v-html="specResult.replace(/\n/g,'<br>')"></div>
      </div>

      <!-- DTCloud 模块创建 -->
      <div class="section">
        <h3>☁️ DTCloud 模块向导</h3>
        <div class="form-row">
          <input v-model="moduleName" placeholder="模块名（如 my_module）" class="input" />
          <input v-model="moduleDir" placeholder="目标目录（默认当前）" class="input" />
        </div>
        <div class="actions">
          <button class="btn primary" @click="createModule" :disabled="!moduleName.trim()">🏗️ 创建模块</button>
        </div>
        <div class="result" v-if="createResult">✅ {{ createResult }}</div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.tools-panel { display: flex; flex-direction: column; height: 100%; background: var(--bg-primary); }
.tp-header { display: flex; align-items: center; justify-content: space-between; padding: 4px 12px; background: var(--bg-tertiary); border-bottom: 1px solid var(--border); font-size: 12px; font-weight: 600; }
.close-btn { background: none; border: none; color: var(--text-muted); cursor: pointer; font-size: 14px; }
.close-btn:hover { color: var(--accent); }
.tp-body { flex: 1; overflow-y: auto; padding: 12px; }
.section { padding: 12px; margin-bottom: 12px; background: var(--bg-secondary); border: 1px solid var(--border); border-radius: 8px; }
.section h3 { font-size: 13px; color: var(--text-primary); margin-bottom: 8px; }
.form-row { display: flex; gap: 6px; margin-bottom: 6px; }
.input { flex: 1; padding: 5px 10px; background: var(--bg-primary); border: 1px solid var(--border); border-radius: 4px; color: var(--text-primary); font-size: 12px; outline: none; }
.input:focus { border-color: var(--accent); }
.input.port { width: 70px; flex: none; }
.textarea { width: 100%; padding: 6px 10px; background: var(--bg-primary); border: 1px solid var(--border); border-radius: 4px; color: var(--text-primary); font-size: 12px; outline: none; resize: vertical; }
.actions { display: flex; gap: 6px; margin-top: 6px; }
.btn { padding: 5px 14px; background: var(--bg-tertiary); color: var(--text-primary); border: 1px solid var(--border); border-radius: 4px; cursor: pointer; font-size: 12px; }
.btn.primary { background: var(--accent); color: #fff; border-color: var(--accent); }
.btn:disabled { opacity: 0.4; }
.result { margin-top: 6px; font-size: 11px; color: var(--text-muted); font-family: var(--font-mono); }
.result-md { margin-top: 8px; font-size: 12px; color: var(--text-primary); line-height: 1.6; max-height: 300px; overflow-y: auto; }
</style>
