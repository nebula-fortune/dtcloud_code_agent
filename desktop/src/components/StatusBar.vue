<script setup lang="ts">
const props = defineProps<{
  data: { model: string; branch: string; tokens: number; mode: string; cwd: string };
}>();
</script>

<template>
  <div class="status-bar">
    <!-- 左侧：模式 · 分支 · 项目目录 -->
    <div class="sb-left">
      <span class="sb-item sb-mode">
        <span class="sb-dot" :class="data.mode"></span>
        {{ data.mode === 'plan' ? '规划模式' : '执行模式' }}
      </span>
      <span class="sb-sep"></span>
      <span class="sb-item sb-branch" v-if="data.branch">
        <span class="sb-glyph">⎇</span>
        {{ data.branch }}
      </span>
      <span class="sb-sep" v-if="data.branch && data.cwd"></span>
      <span class="sb-item sb-cwd" v-if="data.cwd">
        <span class="sb-glyph">📁</span>
        {{ data.cwd.split('/').pop() }}
      </span>
    </div>

    <!-- 右侧：tokens · 就绪状态 -->
    <div class="sb-right">
      <span class="sb-item sb-tokens" v-if="data.tokens">
        <span class="sb-glyph">◆</span>
        {{ data.tokens > 1000 ? (data.tokens / 1000).toFixed(1) + 'k' : data.tokens }} tokens
      </span>
      <span class="sb-sep" v-if="data.tokens"></span>
      <span class="sb-item sb-ready">
        <span class="sb-dot ready"></span>
        就绪
      </span>
    </div>
  </div>
</template>

<style scoped>
.status-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  height: var(--statusbar-h);
  padding: 0 var(--space-3);
  background: var(--bg-overlay);
  border-top: 1px solid var(--border);
  font-size: 11px;
  color: var(--text-secondary);
  flex-shrink: 0;
  gap: var(--space-3);
}

.sb-left,
.sb-right {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  min-width: 0;
}

.sb-item {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  white-space: nowrap;
}

.sb-mode {
  color: var(--text-primary);
  font-weight: 600;
}

.sb-dot {
  width: 7px;
  height: 7px;
  border-radius: var(--radius-full);
  flex-shrink: 0;
}

.sb-dot.build {
  background: var(--mode-build);
  box-shadow: 0 0 4px var(--mode-build);
}

.sb-dot.plan {
  background: var(--mode-plan);
  box-shadow: 0 0 4px var(--mode-plan);
}

.sb-dot.ready {
  background: var(--success);
}

.sb-glyph {
  font-size: 11px;
  opacity: 0.8;
}

.sb-branch {
  color: var(--info);
  font-family: var(--font-mono);
}

.sb-cwd {
  color: var(--text-muted);
}

.sb-tokens {
  color: var(--accent-text);
  font-family: var(--font-mono);
}

.sb-ready {
  color: var(--success);
}

.sb-sep {
  width: 1px;
  height: 12px;
  background: var(--border);
  flex-shrink: 0;
}
</style>
