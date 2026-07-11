<script setup lang="ts">
import { ref, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";

const props = defineProps<{ visible: boolean }>();
defineEmits<{ close: [] }>();

interface DiffFile {
  path: string;
  status: string;
  additions: number;
  deletions: number;
}

const files = ref<DiffFile[]>([]);
const selectedFile = ref<string>("");
const diffContent = ref<string>("");

const loadDiff = async () => {
  try {
    const result = await invoke<{ files: DiffFile[]; current_diff: string }>(
      "git_status"
    );
    files.value = result.files || [];
    if (files.value.length > 0 && !selectedFile.value) {
      selectedFile.value = files.value[0].path;
      diffContent.value = result.current_diff || "";
    }
  } catch {
    files.value = [];
  }
};

watch(
  () => props.visible,
  (v) => {
    if (v) loadDiff();
  }
);

const selectFile = async (file: DiffFile) => {
  selectedFile.value = file.path;
  try {
    diffContent.value = await invoke<string>("git_diff", { path: file.path });
  } catch {
    diffContent.value = "// 无法获取 diff";
  }
};

const renderDiffLine = (line: string): { class: string; content: string } => {
  if (line.startsWith("+++")) return { class: "diff-add-file", content: line };
  if (line.startsWith("---")) return { class: "diff-del-file", content: line };
  if (line.startsWith("+")) return { class: "diff-add", content: line };
  if (line.startsWith("-")) return { class: "diff-del", content: line };
  if (line.startsWith("@@")) return { class: "diff-hunk", content: line };
  return { class: "diff-context", content: line };
};
</script>

<template>
  <div class="diff-panel" v-show="visible">
    <div class="diff-header">
      <span>🔀 代码变更</span>
      <button class="refresh-btn" @click="loadDiff" title="刷新">🔄</button>
      <button class="close-btn" @click="$emit('close')">✕</button>
    </div>
    <div class="diff-body">
      <div class="diff-sidebar">
        <div
          v-for="f in files"
          :key="f.path"
          :class="['diff-file', { active: f.path === selectedFile }]"
          @click="selectFile(f)"
        >
          <span :class="['status', f.status]">{{ f.status }}</span>
          <span class="file-name">{{ f.path.split('/').pop() }}</span>
          <span class="line-count" v-if="f.additions || f.deletions">
            <span class="add">+{{ f.additions }}</span>
            <span class="del">-{{ f.deletions }}</span>
          </span>
        </div>
        <div v-if="files.length === 0" class="empty">没有变更</div>
      </div>
      <div class="diff-content">
        <pre v-if="diffContent"><code><template v-for="(line, i) in diffContent.split('\n')" :key="i"><span :class="renderDiffLine(line).class">{{ line }}\n</span></template></code></pre>
        <div v-else class="empty">选择文件查看 diff</div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.diff-panel {
  display: flex;
  flex-direction: column;
  height: 100%;
  background: var(--bg-primary);
}

.diff-header {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 4px 12px;
  background: var(--bg-tertiary);
  border-bottom: 1px solid var(--border);
  font-size: 12px;
  font-weight: 600;
}

.refresh-btn, .close-btn {
  background: none;
  border: none;
  color: var(--text-muted);
  cursor: pointer;
  font-size: 14px;
  padding: 2px 6px;
}

.refresh-btn { margin-left: auto; }
.close-btn:hover { color: var(--accent); }

.diff-body {
  display: flex;
  flex: 1;
  overflow: hidden;
}

.diff-sidebar {
  width: 260px;
  border-right: 1px solid var(--border);
  overflow-y: auto;
}

.diff-file {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 4px 12px;
  cursor: pointer;
  font-size: 12px;
}

.diff-file:hover { background: rgba(255,255,255,0.04); }
.diff-file.active { background: rgba(233,69,96,0.12); }

.status {
  font-size: 10px;
  font-weight: 700;
  padding: 1px 4px;
  border-radius: 2px;
  min-width: 18px;
  text-align: center;
}

.status.M { background: #4a9; color: #fff; }
.status.A { background: #4a4; color: #fff; }
.status.D { background: #a44; color: #fff; }
.status.R { background: #49a; color: #fff; }

.file-name { flex: 1; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }

.line-count { font-family: var(--font-mono); font-size: 10px; }
.add { color: #4ade80; }
.del { color: #f87171; }

.diff-content {
  flex: 1;
  overflow: auto;
  font-family: var(--font-mono);
  font-size: 12px;
  line-height: 1.5;
}

.diff-content pre { padding: 8px; }

.diff-add { color: #4ade80; background: rgba(74,222,128,0.06); display: block; }
.diff-del { color: #f87171; background: rgba(248,113,113,0.06); display: block; }
.diff-add-file { color: #4ade80; font-weight: 600; display: block; }
.diff-del-file { color: #f87171; font-weight: 600; display: block; }
.diff-hunk { color: #60a5fa; display: block; }
.diff-context { color: #888; display: block; }

.empty {
  display: flex;
  align-items: center;
  justify-content: center;
  height: 100%;
  color: var(--text-muted);
  font-size: 12px;
}
</style>
