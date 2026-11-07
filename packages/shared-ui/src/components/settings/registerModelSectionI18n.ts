//! settings.model 命名空间的懒注册（bundle 预算回收，见
//! scripts/check-bundle-budget.mjs 的归因注释）：62 键 ×2 语言从共享静态
//! i18n JSON 拆出，随 SettingsModelSection 所在的懒 chunk 加载。
//!
//! 注册时序健壮性：`ensureModelSectionI18n` 幂等；i18n 未初始化时挂
//! `initialized` 事件延迟注册（desktop 若 eager 引入设置模态，模块加载
//! 可能早于 createAppI18n）。消费方（组件 body / 宿主模块作用域）在
//! 任何 t() 调用前调用本函数。

import i18next from "i18next";
import zhCN from "./model-section-i18n-zh-CN.json";
import enUS from "./model-section-i18n-en-US.json";

let registered = false;

export function ensureModelSectionI18n(): void {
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
