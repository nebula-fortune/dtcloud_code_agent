import { readdir, stat } from "node:fs/promises";
import { basename, join, relative } from "node:path";

const KB = 1024;
const budgets = [
  {
    name: "webui",
    directory: "webui/dist/assets",
    // entry 目前是最大 chunk（见下方 entry 预算注释），maxChunk 需 ≥ entry 预算。
    maxChunk: 288 * KB,
    // Marked + DOMPurify live in the lazy chat surface; keep the entry chunk
    // capped separately while accounting for the audited parser payload.
    // 2026-08 UI 架构重组（见 entry 注释）同时推高总量 380 → 381.1 KiB，
    // 当时只重定了 entry 基线、漏了总量。总量基线 390 KiB，余量刻意收紧。
    // 2026-09 面板区回流（Git/Diff/Review 共享面板 + 行级搜索 + 底部面板）：
    // 三个真实面板 chunk（GitPanel/DiffPanel/ReviewPanel）+ SearchPanel 升级
    // 共 +33.7 KiB（均为 lazy chunk），总量基线 390 → 430 KiB。
    // 2026-09-13 UI 壳层重构：shared-ui 新增 shell 层（navRegistry/shellState/
    // shortcuts/storage）与 overlay 原语（Modal/Sheet/portal Tooltip），两端
    // 模态与面板已懒加载拆出 entry（entry 274.5/275 达标）；新增代码全部落
    // lazy chunk，总量 430 → 443.3 KiB。新基线 450 KiB。
    // 2026-09-13 rules/memories 真实面板接入 webui（共享 RulesPanel/
    // MemoriesPanel + HTTP transport 薄壳）+ 桌面 more-sheet 迁 shared Popover：
    // 全部走 lazy chunk（RulesPanel/MemoriesPanel/DesktopMoreSheet/useConfirm/
    // panelApi），总量 443.3 → 455.6 KiB。新基线 460 KiB。
    // 2026-09-14 follow-up：SessionList 懒加载出 entry，总量 466.5 → 466.8
    // （lazy chunk 增多）。新基线 468 KiB。
    // 2026-09-19 审计批次7：SessionList 键盘可达操作/轮询过期提示、ToolsPanel
    // 空态、命令面板快捷键改可拦截组合（canonical i18n 新增 6 条随入口静态
    // 加载），总量 466.8 → 468.4。新基线 470 KiB。
    // 2026-10-05 dompurify 3.4.13 → 3.4.16（GHSA-p98j-92pf-mc4p 安全补丁）：
    // 总量 470.0 → 470.1。无新增功能代码可拆，新基线 472 KiB 留安全补丁余量。
    // 2026-10-24 Batch 7.2 M2 automations：新增 AutomationsPanel（shared-ui
    // 面板 + HTTP transport + canonical i18n），全部走 lazy chunk（entry
    // 280.9/281 达标），总量 472 → 480.1 KiB。新基线 482 KiB 留余量。
    // 2026-11-04 设置中心「模型」分区（2700093 直接提交 master，provider 管理 +
    // 切换热生效）：entry 281 → 285.2 KiB、总量 482 → 503.3 KiB（该提交未跑
    // bundle 检查）。新基线 entry 288 / 总量 504 KiB。注意归因：组件本体
    // （SettingsModelSection）随 SettingsModalHost 已是 lazy chunk，entry 增量
    // 实为 canonical i18n 静态串（settings.model 62 键 ×2 语言）+
    // panelApi httpModelTransport。
    // 2026-11-07 懒注册回收（!166）：该命名空间已拆出静态 i18n、随
    // SettingsModelSection 懒 chunk 加载（registerModelSectionI18n，幂等 +
    // initialized 事件延迟），entry 285.2→281.0（回收 ~4.2，实测吻合
    // 4.3 KiB 测量）。基线维持 288/504 不动，余量 ~7 KiB 作缓冲；后续新增
    // 设置分区沿用该模式即可保持 entry 不涨。
    // 2026-11-05:!134-!142 合并后 Windows 本机构建总量 504.6(C4 分支对
    // webui 零改动、与 master 内容一致,Linux CI 同源通过——构建产物亚
    // KiB 级平台微差)。无新增代码可拆,新基线 506 KiB。
    // 2026-11-19 聊天交互增强：InputArea 多附件 + 剪贴板粘贴图片、流式滚动
    // 改 auto 并遵循 reduced-motion、会话列表搜索过滤（含中英文案）。三项
    // 都挂在常驻输入区/会话列表上（SessionList 已是 lazy chunk），无可再拆
    // 的独立模块；实测 504.6 → 507.7 KiB。新基线 509 KiB。
    // 同日 follow-up：流式 Markdown 节流渲染、会话搜索 Esc 清空/聚焦快捷键
    // （App 入口的快捷键接线无法懒加载）后 508.6 → 509.4 KiB。新基线 510 KiB。
    // 2026-11-19 P2 重新生成：只回滚最后一轮并重跑的按钮/气泡动作 + 共享
    // useChatCore 的派发复用（entry 侧 api/transport 增量已合并去重，实测
    // 508.6 → 510.5 KiB）。按钮必须与消息同步出现，无可再懒加载的模块；
    // 新基线 512 KiB 留平台微差余量。
    // 2026-11-28 GUI「下一步建议」承接（对标 MiniMax prompt suggestions，
    // TUI 侧 !213 同款规则的 TS 镜像）：shared-ui 新增 nextStepSuggestion
    // 纯模块 + InputArea 占位/Tab 填入 + useNextStepSuggestion hook。建议
    // 与输入框同帧渲染，无可懒加载的模块。实测总量 510.8 → 512.4 KiB。
    // 新基线 514 KiB。
    // 2026-12-04 dompurify 3.4.17 → 3.5.1（GHSA-hrxw-jjj6-2g2j /
    // GHSA-qm7q-q8h9-jg8q，SAFE_FOR_TEMPLATES 绕过安全补丁）：增量全在
    // dompurify 自身（markdown 懒 chunk 72.2 → 73.7 KiB），无项目代码可拆。
    // Linux 本机按 lock 干净安装实测总量 512.9 → 514.4 KiB。新基线 516 KiB
    // 留安全补丁余量。
    maxTotal: 516 * KB,
    chunks: [
      // 2026-08 UI 架构重组（聊天栈与 i18n 上收 @dtcloud/shared-ui）后 entry
      // 静态依赖增加 ~18 KiB：245.4 → 262.9 KiB。新基线 270 KiB 留少量余量。
      // 2026-09 git/diff/review 面板文案迁入 canonical i18n（随入口静态加载）：
      // 269 → 272.9 KiB（BottomPanel 已懒加载出 entry）。新基线 275 KiB。
      // 2026-09-13 rules/memories 面板文案入 canonical i18n（同上随入口静态
      // 加载，面板本体已 lazy）：274.5 → 275.2 KiB。新基线 276 KiB。
      // 2026-09-13 rules/memories 真实面板接入 webui（共享 RulesPanel/
      // MemoriesPanel + HTTP transport 薄壳；桌面 more-sheet 迁 shared Popover；
      // 全部走 lazy chunk（RulesPanel/MemoriesPanel/DesktopMoreSheet/useConfirm/
      // panelApi），总量 443.3 → 455.6 KiB。新基线 460 KiB。
      // 2026-09-14 !96/!97 审计轮：cmd.help 命令帮助文案与会话删除文案进入
      // canonical i18n（entry 静态依赖，不可懒加载）；ConfirmDialog 已懒加载
      // 出 entry。entry 275.2 → 280.1 KiB。新基线 281 KiB。
      // 同日 follow-up：SessionList（删除/重命名交互链）懒加载出 entry，
      // 280.1 → 277.2；总量 466.5 → 466.8（lazy chunk 增多）。总量基线 468 KiB。
      // 2026-11-04 设置中心「模型」分区静态加载（2700093）：entry 281 →
      // 285.2 KiB。新基线 288 KiB；后续懒加载可回收（见 maxTotal 注释）。
      { label: "entry", match: /^index-.*\.js$/, max: 288 * KB },
      // 2026-11-17 批量 2/3 聊天性能改动（MessageBubble 渲染结果 useMemo、
      // useChatCore 只追加增量 chunk）后，Windows 本机 ChatPanel 46086 B，
      // 较 45 KiB 基线多 6 B（改动前 46064 B，余量本就只有 16 B）。
      // 无产品代码可拆（slashCommands/工具摘要均被入口静态引用），按亚 KiB
      // 平台微差先例把基线放到 46 KiB，恢复约 1 KiB 余量。
      // 2026-11-19 队列预览剥离图片 data URL、发送后回底、减动效滚动：本机
      // 47109 B，超 46 KiB 基线 5 B。以上逻辑均属于 ChatPanel 自身渲染路径，
      // 继续按亚 KiB 平台微差先例放到 47 KiB。
      // 2026-11-19 P2 重新生成：气泡动作按钮 + ChatPanel 入口判定 +
      // useChatCore 的 regenerateLastTurn/dispatchStream（钩子随本 chunk
      // 静态加载，无法再拆），本机 48701 B ≈ 47.6 KiB。新基线 48 KiB。
      // 2026-11-28 GUI「下一步建议」承接：nextStepSuggestion 规则模块随
      // ChatPanel 懒 chunk 打包（建议与输入框同帧渲染，无法再拆），本机
      // 49.1 KiB。新基线 50 KiB。
      // 2026-12-12 会话状态缓存（切走再切回不丢已结算状态）：逻辑在
      // useChatCore 里，随 ChatPanel chunk 静态加载（与上一处同理，无法再拆），
      // 本机 50.2 KiB。新基线 51 KiB。
      { label: "chat", match: /^ChatPanel-.*\.js$/, max: 51 * KB },
      { label: "markdown", match: /^markdown-runtime-.*\.js$/, max: 80 * KB },
    ],
  },
  {
    name: "desktop",
    directory: "desktop/dist/assets",
    maxChunk: 700 * KB,
    // 2026-11-27 平台矩阵缺口 G2 资源面板：新增 ResourcePanel 懒 chunk（面板 +
    // 纯逻辑 resourceStats + 懒注册 i18n，共 4.9 KiB），以及 entry 里的侧栏
    // 标签（sidebar.resources ×2 语言，+0.4 KiB）。已无可再拆的模块：面板本体
    // 与面板文案都随懒 chunk 加载，entry 只含 ActivityBar 要用的那一个标签。
    // 实测总量 3794.9 → 3800.1 KiB。同批 G1（!209，daemon 登录自启开关）另占
    // 2.5 KiB（设置分区 + 静态文案），两者都合并后实测 3802.7 KiB（entry
    // 193.8 / 195）。新基线 3810 KiB，留约 7 KiB 余量。
    // 2026-12-12 会话独立工作区（3c UI 入口）：SessionMenu 增加「创建/保留/
    // 删除工作区」三处操作 + 分支徽标 + 两语言文案，实测 3811.4 KiB（超出旧基线
    // 1.4 KiB）。这些控件必须与会话列表同帧渲染（打开菜单即可点），没有可拆出
    // 的模块；懒加载也不减总量。新基线 3816 KiB，留约 4.6 KiB 余量。
    maxTotal: 3_816 * KB,
    chunks: [
      // 同上：架构重组后 desktop entry 195.0 → 215.7 KiB，新基线 225 KiB。
      // 2026-09 底部面板区改造（keep-alive 容器 + 共享 PanelTabBar 接入 App）：
      // 220.2 → 227.5 KiB。新基线 230 KiB。
      // 同上：架构重组后 desktop entry 195.0 → 215.7 KiB，新基线 225 KiB。
      // 2026-09 底部面板区域改壳（keep-alive 容器 + 共享 PanelTabBar 接入 App）：
      // 220.2 → 227.5 KiB。新基线 230 KiB。
      // 2026-09-14 修复：!90 设置中心静态导入 + ChatPanel 静态导入拱破预算
      // （268.3 KiB，quick 门禁不含 check:bundle 未拦截）。改回 lazy +
      // 首开后常驻后 entry 184.8 KiB。新基线 195 KiB留余量。
      { label: "entry", match: /^index-.*\.js$/, max: 195 * KB },
      { label: "vendor", match: /^vendor-.*\.js$/, max: 150 * KB },
      { label: "markdown", match: /^markdown-runtime-.*\.js$/, max: 80 * KB },
      { label: "terminal", match: /^xterm-.*\.js$/, max: 300 * KB },
      { label: "monaco runtime", match: /^monaco-(?:base|common|browser|platform)-.*\.js$/, max: 700 * KB },
      { label: "monaco worker", match: /^(?:editor|json)\.worker-.*\.js$/, max: 360 * KB },
    ],
  },
];

async function javascriptFiles(directory) {
  const entries = await readdir(directory, { withFileTypes: true });
  const files = [];
  for (const entry of entries) {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) files.push(...await javascriptFiles(path));
    else if (entry.name.endsWith(".js")) files.push(path);
  }
  return files;
}

let failed = false;
for (const budget of budgets) {
  const files = await javascriptFiles(budget.directory);
  const sizes = await Promise.all(files.map(async (path) => ({
    path,
    size: (await stat(path)).size,
  })));
  const largest = sizes.reduce((current, item) => item.size > current.size ? item : current, sizes[0]);
  const total = sizes.reduce((sum, item) => sum + item.size, 0);
  const chunkOk = largest.size <= budget.maxChunk;
  const totalOk = total <= budget.maxTotal;
  console.log(
    `${budget.name}: largest ${relative(budget.directory, largest.path)} ${(largest.size / KB).toFixed(1)} KiB / ${budget.maxChunk / KB} KiB; ` +
    `total ${(total / KB).toFixed(1)} KiB / ${budget.maxTotal / KB} KiB`
  );
  if (!chunkOk || !totalOk) failed = true;
  for (const chunkBudget of budget.chunks) {
    const matching = sizes.filter((item) => chunkBudget.match.test(basename(item.path)));
    const largestMatching = matching.reduce(
      (current, item) => !current || item.size > current.size ? item : current,
      undefined,
    );
    if (!largestMatching) {
      console.error(`${budget.name}: required ${chunkBudget.label} chunk is missing`);
      failed = true;
      continue;
    }
    const targetedOk = largestMatching.size <= chunkBudget.max;
    console.log(
      `  ${chunkBudget.label}: ${basename(largestMatching.path)} ${(largestMatching.size / KB).toFixed(1)} KiB / ${chunkBudget.max / KB} KiB`,
    );
    if (!targetedOk) failed = true;
  }
}

if (failed) {
  console.error("Bundle budget exceeded. Split or defer the added code before increasing a budget.");
  process.exitCode = 1;
}
