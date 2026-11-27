//! `resources` 命名空间的懒注册（bundle 预算，做法同 settings.model 的
//! registerModelSectionI18n）：资源面板的文案随面板所在的懒 chunk 加载，只有
//! ActivityBar 要用的 `sidebar.resources` 留在静态资源里。
//!
//! 注册时序健壮性：`ensureResourcesPanelI18n` 幂等；i18n 未初始化时挂
//! `initialized` 事件延迟注册。消费方在任何 t() 调用前调用本函数。

import i18next from "i18next";
import zhCN from "./resources-i18n-zh-CN.json";
import enUS from "./resources-i18n-en-US.json";

let registered = false;

export function ensureResourcesPanelI18n(): void {
  if (registered) return;
  const register = () => {
    i18next.addResourceBundle("zh-CN", "translation", zhCN, true, true);
    i18next.addResourceBundle("en-US", "translation", enUS, true, true);
    registered = true;
  };
  if (i18next.isInitialized) {
    register();
  } else {
    i18next.on("initialized", register);
  }
}
