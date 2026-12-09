---
description: 运行快速质量门禁（npm run quality:quick）并汇报结果
---

运行 `npm run quality:quick` 并汇报结果。

要求：
1. 直接执行 `npm run quality:quick`（仓库根目录）。
2. 成功：简要确认通过（门禁含：版本检查、scripts 单测、棘轮债务检查、cargo fmt、
   clippy -D warnings、desktop/src-tauri 独立 fmt+check、npm lint、typecheck、
   i18n 检查、协议 schema 同步、build + bundle 预算、cargo test --lib、npm test）。
3. 失败：定位失败的具体步骤，读相关源码找根因并报告；不要建议跳过、注释掉检查
   或用 `#[ignore]` 掩盖失败。
4. 若是棘轮检查失败（unwrap/expect 债务增加）：列出新增位置，建议改用 typed error
   或 `?` 传播。