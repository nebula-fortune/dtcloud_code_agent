//! dtframe 工具共用的小件：工作区门禁。
//!
//! 四个工具都只在 dt_frame 工作区内有意义。门禁的判定与 system prompt 上下文注入走
//! 同一个 [`current_workspace`]，所以“工具可用”等价于“上下文已注入”。

use dtcloud_code_core::dtframe::{current_workspace, DtFrameWorkspace};
use dtcloud_code_core::error::{CoreError, Result};

/// 取当前 dt_frame 工作区；不在工作区内时给出指向下一步的报错。
pub(crate) fn require_workspace() -> Result<DtFrameWorkspace> {
    current_workspace().ok_or_else(|| {
        CoreError::ToolError(
            "当前目录不是 dt_frame 工作区（未检测到 crates/dtadmin 或 dtframe-* 依赖）。\
             请在 dt_frame 检出目录内运行；新建项目用 `dtcode new dtframe <name>`"
                .into(),
        )
    })
}

/// 取当前工作区里的 dtadmin 检出；下游项目（只有依赖、没有源码）不能新增业务模块。
pub(crate) fn require_checkout() -> Result<DtFrameWorkspace> {
    let workspace = require_workspace()?;
    if workspace.is_checkout() {
        return Ok(workspace);
    }
    Err(CoreError::ToolError(
        "当前项目通过依赖引入 dt_frame，没有 dtadmin 源码检出。\
         dtadmin 没有扩展机制，业务模块只能写在 dt_frame 工作区检出的 crates/dtadmin 内"
            .into(),
    ))
}

/// 截取尾部字符，防止工具输出撑爆上下文。
pub(crate) fn tail_chars(s: &str, max_chars: usize) -> String {
    let total = s.chars().count();
    if total <= max_chars {
        return s.to_string();
    }
    let mut out = String::from("…（前文已省略）\n");
    out.extend(s.chars().skip(total - max_chars));
    out
}
