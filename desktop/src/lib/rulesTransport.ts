import type { RulesTransport } from "@dtcloud/shared-ui/components/panels/RulesPanel";
import { tauriCreateRule, tauriDeleteRule, tauriListRules, tauriSaveRule } from "./tauri";

/** shared RulesPanel 的 Tauri 传输层：后端 list_rules 已返回 source 字段，
 *  与 shared RuleFile 形状一致，直接透传。 */
export const rulesTransport: RulesTransport = {
  list: () => tauriListRules(),
  create: (name, content) => tauriCreateRule(name, content),
  save: (path, content) => tauriSaveRule(path, content),
  delete: (path) => tauriDeleteRule(path),
};
