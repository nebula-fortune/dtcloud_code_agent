//! 集成测试：真实子进程的 LSP 生命周期（**不依赖 rust-analyzer**）。
//!
//! 现有覆盖的缺口：`crates/lsp/src/*` 的内联测试全是纯函数（detect /
//! protocol / transport / pool），而 `tool-codegraph/tests/lsp_smoke.rs` 那个
//! 真冒烟是 `#[ignore]`、要本机 rust-analyzer + cargo。于是「spawn 真进程 →
//! initialize 握手 → shutdown → 子进程退出」这条**唯一的真实链路**没有任何
//! 自动化覆盖——协议帧解析、`is_alive` 状态位、子进程回收全靠人工冒烟。
//!
//! 本文件用一个最小假服务器补上这段：它只需正确回 `initialize` 与 `shutdown`
//! 两个请求（其余通知忽略），就能验证客户端握手与关闭语义。
//!
//! 假服务器为什么靠 PATH 注入而不是绝对路径：`LanguageServer::command` 是
//! `&'static str`（服务器表在编译期固定），而 `require_on_path` 正是扫 `$PATH`
//! 定位可执行文件——把临时目录前置进 PATH 即可，无需改生产代码。
//!
//! Windows 的 PATH 查找要求可执行文件带扩展名（.exe/.cmd…），无扩展名的
//! shebang 脚本无法被 CreateProcess 启动，因此整个用例只在 Unix 上成立。
#![cfg(unix)]

use dtcloud_code_lsp::client::LspClient;
use dtcloud_code_lsp::detect::LanguageServer;

/// 假服务器的可执行文件名（`$PATH` 上查找，因此是编译期字面量）。
const FAKE_BIN: &str = "dtcode-fake-lsp";

/// 假服务器的项目根标记文件名：在临时目录里创建一个同名文件，`start_with_server`
/// 向上查找标记时就会把根解析到该目录（而不是回落到 cwd）——这样断言验证的是
/// 真实解析路径，而不是兜底分支。
const ROOT_MARKER: &str = ".fake-lsp-root";

const FAKE_SERVER_SPEC: LanguageServer = LanguageServer {
    name: "fake-lsp",
    command: FAKE_BIN,
    args: &[],
    root_markers: &[ROOT_MARKER],
    install_hint: "test-only fake server (see crates/lsp/tests/stdio_handshake.rs)",
};

/// 最小 LSP 服务器：按 `Content-Length` 分帧读请求，回 `initialize` /
/// `shutdown`，收到 `exit` 通知即退出。
///
/// 用 Python 而不是 sh：Content-Length 分帧需要按字节读 body，shell 的
/// `read` 在无换行的 JSON body 上不可靠。测试仅在 python3 缺失时跳过。
const FAKE_SERVER_PY: &str = r#"#!/usr/bin/env python3
import sys, json

def read_message():
    headers = {}
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            return None
        stripped = line.strip()
        if not stripped:
            break
        key, _, value = stripped.decode("ascii", "replace").partition(":")
        headers[key.strip().lower()] = value.strip()
    length = int(headers.get("content-length", "0"))
    if length <= 0:
        return None
    body = sys.stdin.buffer.read(length)
    if not body:
        return None
    return json.loads(body)

def send(payload):
    data = json.dumps(payload).encode("utf-8")
    sys.stdout.buffer.write(b"Content-Length: " + str(len(data)).encode() + b"\r\n\r\n" + data)
    sys.stdout.buffer.flush()

while True:
    message = read_message()
    if message is None:
        break
    method = message.get("method")
    if method == "exit":
        break
    if "id" in message:
        result = None if method == "shutdown" else {"capabilities": {}}
        send({"jsonrpc": "2.0", "id": message["id"], "result": result})
"#;

#[tokio::test]
async fn spawns_handshakes_and_shuts_down() {
    // 缺 python3 时明确跳过并留痕，而不是伪装通过（也让失败可归因）。
    if std::process::Command::new("python3")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("跳过 spawns_handshakes_and_shuts_down：本机没有 python3，无法构造假 LSP 服务器");
        return;
    }

    let temp = tempfile::tempdir().expect("tempdir");
    let script = temp.path().join(FAKE_BIN);
    std::fs::write(&script, FAKE_SERVER_PY).expect("write fake server");
    // 根标记文件：让 start_with_server 把项目根解析到临时目录。
    std::fs::write(temp.path().join(ROOT_MARKER), "").expect("write root marker");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }

    // PATH 前置临时目录。本文件只有一个用例，同进程内不与其它测试竞争 PATH。
    let original_path = std::env::var_os("PATH");
    let mut entries = vec![temp.path().to_path_buf()];
    if let Some(existing) = &original_path {
        entries.extend(std::env::split_paths(existing));
    }
    let patched = std::env::join_paths(&entries).expect("join PATH");
    std::env::set_var("PATH", &patched);

    let anchor = temp.path().to_path_buf();
    let client = LspClient::start_with_server(FAKE_SERVER_SPEC, &anchor)
        .await
        .expect("fake server must boot and complete the handshake");

    // 握手成功的可观察证据：客户端存活 + 服务器标识透出。
    assert!(client.is_alive(), "握手后客户端应存活");
    assert_eq!(client.server_name(), "fake-lsp");
    assert_eq!(client.root(), anchor.as_path());

    client.shutdown().await;

    // 服务器收到 exit 退出 → stdout EOF → reader pump 把 healthy 翻 false。
    // 给几秒余量：进程退出 + EOF 通知是异步的。
    let mut observed_dead = false;
    for _ in 0..60 {
        if !client.is_alive() {
            observed_dead = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(observed_dead, "shutdown 后客户端必须观察到服务器退出");

    // 恢复 PATH，避免影响同进程后续逻辑。
    match original_path {
        Some(path) => std::env::set_var("PATH", path),
        None => std::env::remove_var("PATH"),
    }
}
