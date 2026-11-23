//! dt_frame 底座集成：工作区检测、system prompt 上下文、业务模块索引与脚手架。
//!
//! 与 [`crate::dtcloud`] 的差别在“认谁”：
//! - DTCloud 是全局托管克隆（`~/.dtcloud-code/dtcloud`），装了就对本机所有会话注入；
//! - dt_frame 是编译期经 Cargo 引入的 Rust 框架，没有插件/扩展机制，业务代码直接写在
//!   工作区检出的 `crates/dtadmin` 内，离开工作区无从开发。
//!
//! 所以这里的运行时行为一律按**当前工作区**判定。`~/.dtcloud-code/dtframe/` 下的托管
//! 克隆只是 `dtcode init/new/update dtframe` 用的上游参考源码，不参与工作区判定。

pub mod scaffold;

mod agents_md;
mod context;
mod detect;
mod init;
mod modules;
mod verify;

pub use agents_md::generate_dtframe_agents_md;
pub use context::build_dtframe_context;
pub use detect::{
    current_workspace, detect_dtframe, detect_workspace, is_dtframe_intent, DtFrameWorkspace,
};
pub use init::{clone_dtframe, clone_dtframe_at, toolchain_status, ToolchainStatus};
pub use modules::{list_business_modules, list_crates, BusinessModule, CrateInfo, Route};
pub use scaffold::{generate, snippet_dir, ScaffoldError, ScaffoldOutput, ScaffoldSpec, Snippet};
pub use verify::verify_hint;

use std::path::PathBuf;
use std::sync::LazyLock;

use crate::util::dtcloud_data_dir_or_temp;

/// dt_frame 仓库地址（取自 dt_frame 根 `Cargo.toml` 的 `repository`）。
pub const DTFRAME_REPO: &str = "https://gitee.com/xingyun666666/dt_frame.git";

/// dt_frame 托管参考源码的目录名（位于 `~/.dtcloud-code/` 下）。
const DTFRAME_DIR: &str = "dtframe";

/// dt_frame 参考源码路径：`~/.dtcloud-code/dtframe/`。
///
/// HOME 无法解析时落到按用户隔离的临时目录（见 [`dtcloud_data_dir_or_temp`]），
/// 绝不回退到进程 cwd。
#[must_use]
pub fn dtframe_base_path() -> PathBuf {
    dtcloud_data_dir_or_temp().join(DTFRAME_DIR)
}

/// 源码里写死的正则一律经此编译。模式是编译期常量，出错只可能是笔误。
///
/// 返回 `Option` 而不是 `expect` panic（生产路径禁用）；静态量的类型是
/// `LazyLock<Option<Regex>>`，取值统一走 [`captures`]，没编译出来就当作没有匹配。
pub(crate) fn rx(pattern: &str) -> Option<regex::Regex> {
    regex::Regex::new(pattern).ok()
}

/// 遍历正则在 `hay` 里的全部匹配。
pub(crate) fn captures<'a>(
    re: &'a LazyLock<Option<regex::Regex>>,
    hay: &'a str,
) -> impl Iterator<Item = regex::Captures<'a>> + 'a {
    re.as_ref()
        .map(|re| re.captures_iter(hay))
        .into_iter()
        .flatten()
}
