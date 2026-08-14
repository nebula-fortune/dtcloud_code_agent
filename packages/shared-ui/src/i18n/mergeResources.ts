type ResourceTree = Record<string, unknown>;

function isPlainObject(value: unknown): value is ResourceTree {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

/**
 * 深合并 i18n 资源：base（shared 层）为底，override（端内层）覆盖同名叶子。
 * 两端初始化时使用，保证共享组件只引用一套 canonical 键，同时保留端内独有键。
 */
export function mergeResources(base: unknown, override: unknown): ResourceTree {
  if (!isPlainObject(base) || !isPlainObject(override)) {
    return (isPlainObject(override) ? override : {}) as ResourceTree;
  }
  const result: ResourceTree = { ...base };
  for (const [key, value] of Object.entries(override)) {
    const existing = result[key];
    result[key] = isPlainObject(existing) && isPlainObject(value)
      ? mergeResources(existing, value)
      : value;
  }
  return result;
}
