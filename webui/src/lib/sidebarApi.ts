export interface FileEntry {
  name: string;
  path: string;
  is_dir: boolean;
}

export interface SkillEntry {
  name: string;
  /** 内置技能（编译期嵌入）带描述；磁盘技能为空。 */
  description?: string;
  /** true = 编译期嵌入的内置技能，用户目录同名技能可覆盖。 */
  builtin?: boolean;
}

export interface PluginEntry {
  name: string;
  command: string;
}

async function fetchJson<T>(url: string, signal?: AbortSignal): Promise<T> {
  const response = await fetch(url, { credentials: "include", signal });
  if (!response.ok) throw new Error(`${url}: HTTP ${response.status}`);
  return response.json() as Promise<T>;
}

export async function fetchProjectFiles(path = ""): Promise<FileEntry[]> {
  const suffix = path ? `?path=${encodeURIComponent(path)}` : "";
  const data = await fetchJson<{ files?: FileEntry[] }>(`/api/files${suffix}`);
  return data.files ?? [];
}

export async function fetchSkills(): Promise<SkillEntry[]> {
  const data = await fetchJson<{ skills?: SkillEntry[] }>("/api/skills");
  return data.skills ?? [];
}

export async function fetchPlugins(): Promise<PluginEntry[]> {
  const data = await fetchJson<{ plugins?: PluginEntry[] }>("/api/plugins");
  return data.plugins ?? [];
}

export async function searchProjectFiles(query: string, signal?: AbortSignal): Promise<string[]> {
  const data = await fetchJson<{ results?: string[] }>(
    `/api/search?q=${encodeURIComponent(query)}`,
    signal
  );
  return data.results ?? [];
}

export async function fetchTools(): Promise<string[]> {
  const data = await fetchJson<{ tools?: string[] }>("/api/tools");
  return data.tools ?? [];
}
