// 面板流式事件统一契约：desktop 由 Tauri 事件推送，webui 由 SSE 端点推送。
// Review/审查类面板：event_type 为 "chunk"（追加文本）/ "done" / "error"。
// 注意 Tasks 等扁平事件（无 data 包装）不使用本契约。
export interface PanelStreamEvent {
  event_type: string;
  data: string;
}
