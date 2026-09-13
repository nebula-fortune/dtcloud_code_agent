import { useCallback, useRef, useState } from "react";

export interface PersistedStateOptions<T> {
  /** localStorage key，如 "dtcloud-code.sidebar.v1"。 */
  key: string;
  /** 旧 key：读到则迁移到新 key 并删除旧 key（保留旧损坏 key 的一次性迁移能力）。 */
  legacyKeys?: readonly string[];
  /** 校验 JSON.parse 结果，不合法返回 null。 */
  parse: (raw: unknown) => T | null;
  defaultValue: () => T;
  serialize?: (value: T) => string;
}

function tryParse<T>(raw: string, parse: (value: unknown) => T | null): T | null {
  try {
    return parse(JSON.parse(raw));
  } catch {
    return null;
  }
}

/**
 * 统一持久化读取：新 key → legacyKeys 迁移 → 默认值。
 * 所有 localStorage 访问 try/catch，隐私模式/配额满不致命。
 * legacy 迁移：按顺序取第一个非 null 的 key，写新 key 成功后删除旧 key；
 * 写失败保留旧 key，下次加载再迁。
 */
export function loadPersisted<T>(options: PersistedStateOptions<T>): T {
  const { key, legacyKeys = [], parse, defaultValue } = options;
  try {
    const raw = localStorage.getItem(key);
    if (raw !== null) {
      const value = tryParse(raw, parse);
      if (value !== null) return value;
    }
  } catch {
    /* localStorage 不可用 → 继续尝试 legacy / 默认值 */
  }
  for (const legacyKey of legacyKeys) {
    let raw: string | null;
    try {
      raw = localStorage.getItem(legacyKey);
    } catch {
      break;
    }
    if (raw === null) continue;
    const value = tryParse(raw, parse);
    if (value === null) return defaultValue();
    try {
      localStorage.setItem(key, (options.serialize ?? JSON.stringify)(value));
      localStorage.removeItem(legacyKey);
    } catch {
      /* 写新 key 失败：保留旧 key，下回再迁；内存态仍生效 */
    }
    return value;
  }
  return defaultValue();
}

export function savePersisted<T>(options: PersistedStateOptions<T>, value: T): void {
  try {
    localStorage.setItem(options.key, (options.serialize ?? JSON.stringify)(value));
  } catch {
    /* 写入失败不致命，内存态仍生效 */
  }
}

/**
 * useState + 同步落盘。初始值用 lazy initializer 只在首渲染读一次；
 * options 用 ref 镜像，调用方每次渲染传新字面量也不会重置状态。
 */
export function usePersistedState<T>(
  options: PersistedStateOptions<T>,
): [T, (updater: T | ((prev: T) => T)) => void] {
  const optionsRef = useRef(options);
  optionsRef.current = options;
  const [value, setValue] = useState<T>(() => loadPersisted(optionsRef.current));

  const set = useCallback((updater: T | ((prev: T) => T)) => {
    setValue((prev) => {
      const next = typeof updater === "function" ? (updater as (prev: T) => T)(prev) : updater;
      savePersisted(optionsRef.current, next);
      return next;
    });
  }, []);

  return [value, set];
}
