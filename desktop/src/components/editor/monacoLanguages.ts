type LanguageLoader = () => Promise<unknown>;

const loaders: Record<string, LanguageLoader> = {
  python: () => import("monaco-editor/esm/vs/basic-languages/python/python.contribution"),
  rust: () => import("monaco-editor/esm/vs/basic-languages/rust/rust.contribution"),
  typescript: () => import("monaco-editor/esm/vs/basic-languages/typescript/typescript.contribution"),
  javascript: () => import("monaco-editor/esm/vs/basic-languages/javascript/javascript.contribution"),
  json: () => import("monaco-editor/esm/vs/language/json/monaco.contribution"),
  css: () => import("monaco-editor/esm/vs/basic-languages/css/css.contribution"),
  html: () => import("monaco-editor/esm/vs/basic-languages/html/html.contribution"),
  markdown: () => import("monaco-editor/esm/vs/basic-languages/markdown/markdown.contribution"),
  xml: () => import("monaco-editor/esm/vs/basic-languages/xml/xml.contribution"),
  shell: () => import("monaco-editor/esm/vs/basic-languages/shell/shell.contribution"),
  ini: () => import("monaco-editor/esm/vs/basic-languages/ini/ini.contribution"),
  yaml: () => import("monaco-editor/esm/vs/basic-languages/yaml/yaml.contribution"),
  sql: () => import("monaco-editor/esm/vs/basic-languages/sql/sql.contribution"),
};

const pendingLoads = new Map<string, Promise<void>>();

export function loadMonacoLanguage(language: string): Promise<void> {
  const loader = loaders[language];
  if (!loader) return Promise.resolve();
  const existing = pendingLoads.get(language);
  if (existing) return existing;
  const pending = loader().then(() => undefined).catch((error) => {
    pendingLoads.delete(language);
    throw error;
  });
  pendingLoads.set(language, pending);
  return pending;
}
