<script setup lang="ts">
const props = defineProps<{
  data: { model: string; branch: string; tokens: number; mode: string; cwd: string };
}>();
</script>

<template>
  <div class="status-bar">
    <span class="sb-item sb-mode">🔧 {{ data.mode || 'build' }}</span>
    <span class="sb-item sb-branch" v-if="data.branch">🌿 {{ data.branch }}</span>
    <span class="sb-item sb-cwd" v-if="data.cwd">📁 {{ data.cwd.split('/').pop() }}</span>
    <span class="sb-spacer"></span>
    <span class="sb-item sb-tokens" v-if="data.tokens">🔤 {{ data.tokens }}</span>
    <span class="sb-item sb-ready">● 就绪</span>
  </div>
</template>

<style scoped>
.status-bar {
  display: flex;
  align-items: center;
  height: 24px;
  padding: 0 12px;
  background: var(--bg-tertiary);
  border-top: 1px solid var(--border);
  font-size: 11px;
  color: var(--text-muted);
  gap: 12px;
  flex-shrink: 0;
}
.sb-item { white-space: nowrap; }
.sb-mode { color: var(--accent); font-weight: 600; }
.sb-branch { color: #60a5fa; font-family: var(--font-mono); }
.sb-cwd { color: var(--text-muted); }
.sb-spacer { flex: 1; }
.sb-ready { color: var(--success); }
</style>
