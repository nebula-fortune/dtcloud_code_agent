import { createApp } from "vue";
import App from "./App.vue";
import "./styles.css";

// 加载主题设置
const savedTheme = localStorage.getItem("dtcloud-theme") || "dark";
document.documentElement.setAttribute("data-theme", savedTheme);

createApp(App).mount("#app");

// 暴露切换主题函数供全局使用
(window as any).toggleTheme = () => {
  const current = document.documentElement.getAttribute("data-theme");
  const next = current === "light" ? "dark" : "light";
  document.documentElement.setAttribute("data-theme", next);
  localStorage.setItem("dtcloud-theme", next);
};
