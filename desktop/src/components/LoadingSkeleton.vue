<script setup lang="ts">
defineProps<{ visible: boolean }>();
</script>

<template>
  <div class="skeleton-panel" v-show="visible">
    <div class="spinner"></div>
    <p>加载中...</p>
  </div>
</template>

<style scoped>
.skeleton-panel { display: flex; flex-direction: column; align-items: center; justify-content: center; height: 100%; background: var(--bg-primary); gap: 12px; }
.spinner { width: 32px; height: 32px; border: 3px solid var(--border); border-top-color: var(--accent); border-radius: 50%; animation: spin 0.8s linear infinite; }
@keyframes spin { to { transform: rotate(360deg); } }
.skeleton-panel p { font-size: 12px; color: var(--text-muted); }
</style>