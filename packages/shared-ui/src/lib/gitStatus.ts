// porcelain 状态字母 → 语义类型与颜色的统一映射，Diff/Git 面板两端共用。
// GitFile.status 是单字母（M/A/D/R/?...），未知字母统一灰色原样透传。

export type GitStatusKind =
  | "modified"
  | "added"
  | "deleted"
  | "renamed"
  | "untracked"
  | "other";

export interface GitStatusMeta {
  /** 展示字母 */
  label: string;
  /** 语义类型，各端自行映射 i18n 文案（见 GIT_STATUS_KIND_LABEL_KEYS） */
  kind: GitStatusKind;
  /** design-tokens 语义色 CSS 变量 */
  color: string;
}

const STATUS_META: Record<string, { kind: GitStatusKind; color: string }> = {
  M: { kind: "modified", color: "var(--color-warning)" },
  A: { kind: "added", color: "var(--color-success)" },
  D: { kind: "deleted", color: "var(--color-danger)" },
  R: { kind: "renamed", color: "var(--color-warning)" },
  "?": { kind: "untracked", color: "var(--content-3)" },
};

export function gitStatusMeta(status: string): GitStatusMeta {
  const meta = STATUS_META[status];
  return meta
    ? { label: status, ...meta }
    : { label: status, kind: "other", color: "var(--content-3)" };
}

/** 语义类型 → i18n key 约定（git.* 命名空间随 Git 面板共享化迁入 canonical） */
export const GIT_STATUS_KIND_LABEL_KEYS: Record<GitStatusKind, string> = {
  modified: "git.statusModified",
  added: "git.statusAdded",
  deleted: "git.statusDeleted",
  renamed: "git.statusRenamed",
  untracked: "git.statusUntracked",
  other: "git.statusOther",
};
