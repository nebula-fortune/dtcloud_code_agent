import EditorWorker from "monaco-editor/esm/vs/editor/editor.worker?worker";
import JsonWorker from "monaco-editor/esm/vs/language/json/json.worker?worker";

const scope = globalThis as typeof globalThis & {
  MonacoEnvironment?: { getWorker(moduleId: string, label: string): Worker };
};

scope.MonacoEnvironment = {
  getWorker(_moduleId: string, label: string) {
    return label === "json" ? new JsonWorker() : new EditorWorker();
  },
};
