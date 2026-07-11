<script setup lang="ts">
import { ref, onErrorCaptured } from "vue";

const hasError = ref(false);
const errorMsg = ref("");

onErrorCaptured((err) => {
  hasError.value = true;
  errorMsg.value = String(err);
  return false;
});

const reload = () => {
  hasError.value = false;
  errorMsg.value = "";
  window.location.reload();
};
</script>

<template>
  <div v-if="hasError" class="error-boundary">
    <div class="eb-card">
      <div class="eb-icon">💥</div>
      <h2>应用出错了</h2>
      <pre class="eb-detail">{{ errorMsg }}</pre>
      <button class="eb-btn" @click="reload">🔄 重新加载</button>
    </div>
  </div>
  <slot v-else />
</template>

<style scoped>
.error-boundary {
  height: 100vh;
  display: flex;
  align-items: center;
  justify-content: center;
  background: var(--bg-primary, #0f0f1a);
}
.eb-card {
  text-align: center;
  max-width: 500px;
  padding: 40px;
}
.eb-icon { font-size: 48px; margin-bottom: 16px; }
.eb-card h2 { font-size: 20px; color: var(--text-primary, #e0e0e0); margin-bottom: 12px; }
.eb-detail {
  background: var(--bg-secondary, #1a1a2e);
  padding: 12px;
  border-radius: 8px;
  font-size: 12px;
  color: #f87171;
  white-space: pre-wrap;
  text-align: left;
  margin-bottom: 16px;
  max-height: 200px;
  overflow-y: auto;
}
.eb-btn {
  padding: 10px 24px;
  background: var(--accent, #e94560);
  color: #fff;
  border: none;
  border-radius: 8px;
  cursor: pointer;
  font-size: 14px;
  font-weight: 600;
}
.eb-btn:hover { filter: brightness(1.1); }
</style>