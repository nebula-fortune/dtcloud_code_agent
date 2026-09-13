import type { IconName } from "../components/Icons";

export type NavPlacement = "primary" | "overflow";

export interface NavItem {
  /** 面板 id，如 "explorer" | "search" | "git"。全表唯一。 */
  id: string;
  /** 中央 IconName 注册表里的图标名。 */
  icon: IconName;
  /** i18n key，如 "panel.explorer"。 */
  labelKey: string;
  /** desktop ActivityBar 主列 or overflow 分组。 */
  placement: NavPlacement;
  /** 是否进移动端底部栏（否则进 more-sheet）。 */
  mobilePrimary?: boolean;
  /** 排序权重，缺省按注册顺序。 */
  order?: number;
}

export interface NavRegistry {
  items: readonly NavItem[];
  byId(id: string): NavItem | undefined;
  /** placement === "primary"，按 order 排序。 */
  desktopPrimary(): NavItem[];
  /** placement === "overflow"，按 order 排序。 */
  desktopOverflow(): NavItem[];
  /** mobilePrimary === true，按 order 排序。 */
  mobilePrimary(): NavItem[];
  /** 其余移动端项，按 order 排序。 */
  mobileOverflow(): NavItem[];
}

/**
 * 声明式导航注册表（纯逻辑无渲染），供两端 ActivityBar/移动端底栏共用。
 * 重复 id 属于配置错误，直接在创建时抛出让开发期暴露。
 */
export function createNavRegistry(items: NavItem[]): NavRegistry {
  const byIdMap = new Map<string, NavItem>();
  const indexed = items.map((item, index) => ({ item, index }));
  for (const { item } of indexed) {
    if (byIdMap.has(item.id)) {
      throw new Error(`createNavRegistry: duplicate nav item id "${item.id}"`);
    }
    byIdMap.set(item.id, item);
  }

  const sorted = (list: Array<{ item: NavItem; index: number }>): NavItem[] =>
    [...list]
      .sort((a, b) => (a.item.order ?? a.index) - (b.item.order ?? b.index))
      .map(({ item }) => item);

  const primary = sorted(indexed.filter(({ item }) => item.placement === "primary"));
  const overflow = sorted(indexed.filter(({ item }) => item.placement === "overflow"));
  const mobilePrimaryItems = sorted(indexed.filter(({ item }) => item.mobilePrimary === true));
  const mobileOverflowItems = sorted(indexed.filter(({ item }) => item.mobilePrimary !== true));

  return {
    items,
    byId: (id) => byIdMap.get(id),
    desktopPrimary: () => [...primary],
    desktopOverflow: () => [...overflow],
    mobilePrimary: () => [...mobilePrimaryItems],
    mobileOverflow: () => [...mobileOverflowItems],
  };
}
