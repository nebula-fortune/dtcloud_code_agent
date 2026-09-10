// 面板通用原语已上移 shared-ui（desktop/webui 共用），此处保留路径 re-export。
// 显式具名导出：避免 `export *` 触发 react-refresh/only-export-components 校验盲区。
export {
  PanelHeader,
  PanelCreateForm,
  PanelInput,
  PanelTextarea,
  PanelPrimaryButton,
  PanelEmptyState,
} from "@dtcloud/shared-ui/components/panels/PanelPrimitives";
