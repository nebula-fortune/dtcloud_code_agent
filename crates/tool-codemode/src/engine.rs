//! JS 引擎线程:QuickJS(rquickjs)沙箱执行模型脚本。
//!
//! 架构(切片 1 的串行桥):
//! - 引擎跑在 `spawn_blocking` 线程上,内存/栈/deadline 三重防护;
//! - 脚本里的 `tools.<name>(args)` 经 `__dt_call` host 函数把
//!   (name, args_json) 发回 async 侧执行(权限过闸 + 真实工具),
//!   阻塞等待响应——串行语义,`Promise.all` 语义保持但顺序执行;
//! - QuickJS 无宿主函数即无 I/O:没有 fs/network/timer/import,
//!   唯一出口是白名单工具桥。
//!
//! 顶层 `await`/`return` 通过 `(async function(){ ... })()` 包裹实现
//! (pi codemode 同款契约);job 队列用 `Ctx::execute_pending_job` 驱动。

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 单个嵌套工具调用的结果(Ok = 工具输出,Err = 错误消息)。
pub(crate) type ToolResponse = Result<String, String>;

/// JS 侧发起的请求:工具调用(name + 参数 JSON 文本,解析在 async 侧)、
/// 工具检索(searchTools)或工具详情(describeTool——完整 schema)。
pub(crate) enum ToolRequest {
    Call { name: String, args_json: String },
    Search { query: String },
    Describe { name: String },
}

/// 单个工具结果上限(1 MiB,头截断 + 标记)。嵌套输出只进沙箱不进模型
/// 上下文,但无上限的化大输出会撑爆 JS 堆与 Rust String。
const TOOL_RESULT_MAX_CHARS: usize = 1024 * 1024;

/// 引擎线程上的沙箱执行入口。
///
/// `console` 缓冲由 async 侧持有(`Arc<Mutex<String>>`,追加侧 8 KiB 截断)。
pub(crate) fn run_js(
    script: String,
    timeout: Duration,
    req_tx: tokio::sync::mpsc::UnboundedSender<ToolRequest>,
    rsp_rx: std::sync::mpsc::Receiver<ToolResponse>,
    console: Arc<Mutex<String>>,
) -> Result<String, String> {
    use rquickjs::function::Func;
    use rquickjs::promise::Promise;

    let rt = rquickjs::Runtime::new().map_err(|e| e.to_string())?;
    rt.set_memory_limit(256 * 1024 * 1024);
    rt.set_max_stack_size(1024 * 1024);
    let deadline = Instant::now() + timeout;
    rt.set_interrupt_handler(Some(Box::new(move || Instant::now() >= deadline)));

    let ctx = rquickjs::Context::full(&rt).map_err(|e| e.to_string())?;
    ctx.with(|ctx| -> Result<String, String> {
        let globals = ctx.globals();

        // 工具桥(单闭包统一入口):op = "call"(name + args JSON)或
        // "search"(query,响应 result 为 JSON 数组文本)。响应统一信封
        // {ok, result|error}——searchTools 在 prelude 里再 parse 一层。
        let req_tx_bridge = req_tx;
        let call_fn = Func::from(
            move |op: String, name_or_query: String, args_json: String| -> String {
                let request = if op == "search" {
                    ToolRequest::Search {
                        query: name_or_query,
                    }
                } else if op == "describe" {
                    ToolRequest::Describe {
                        name: name_or_query,
                    }
                } else {
                    ToolRequest::Call {
                        name: name_or_query,
                        args_json,
                    }
                };
                if req_tx_bridge.send(request).is_err() {
                    return r#"{"ok":false,"error":"codemode: host channel closed"}"#.to_string();
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                match rsp_rx.recv_timeout(remaining) {
                    Ok(Ok(out)) => {
                        let capped = cap_chars(&out, TOOL_RESULT_MAX_CHARS, 0);
                        serde_json::json!({ "ok": true, "result": capped }).to_string()
                    }
                    Ok(Err(e)) => serde_json::json!({ "ok": false, "error": e }).to_string(),
                    Err(_) => r#"{"ok":false,"error":"codemode: tool call timed out"}"#.to_string(),
                }
            },
        );
        globals
            .set("__dt_call", call_fn)
            .map_err(|e| e.to_string())?;

        // console.log 捕获(追加侧截断,供脚本调试;进入最终输出时再总截断)。
        let console_buf = Arc::clone(&console);
        let log_fn = Func::from(move |s: String| {
            if let Ok(mut buf) = console_buf.lock() {
                if buf.len() < 8 * 1024 {
                    buf.push_str(&s);
                    buf.push('\n');
                }
            }
        });
        globals.set("__dt_log", log_fn).map_err(|e| e.to_string())?;

        // prelude:tools 对象 + console。所有参数/返回经 JSON 编解码,
        // 工具错误抛为 JS Error(附 tool 名)供脚本 try/catch。
        let prelude = r#"
const __invoke = function (op, n, payload) {
  const env = JSON.parse(__dt_call(op, n, payload));
  if (env.ok) { return env.result; }
  const e = new Error(env.error);
  e.tool = n;
  throw e;
};
globalThis.tools = new Proxy({}, {
  get(_target, prop) {
    return function (args) {
      return __invoke("call", String(prop), JSON.stringify(args === undefined ? {} : args));
    };
  }
});
globalThis.searchTools = function (q) {
  return JSON.parse(__invoke("search", q === undefined ? "" : String(q), ""));
};
globalThis.describeTool = function (n) {
  return JSON.parse(__invoke("describe", n === undefined ? "" : String(n), ""));
};
globalThis.console = { log: function () {
  __dt_log(Array.prototype.map.call(arguments, String).join(" "));
} };
"#
        .to_string();
        ctx.eval::<rquickjs::Value, _>(prelude.as_str())
            .map_err(|e| e.to_string())?;

        // 用户脚本:async 函数体包裹(顶层 await/return 契约);返回值统一
        // 字符串化——字符串原样,其余 JSON.stringify。
        let wrapped = format!(
            "(async function(){{\nconst __r = await (async function(){{\n{script}\n}})();\n\
             return (typeof __r === \"string\") ? __r : JSON.stringify(__r);\n}})()"
        );
        let promise = ctx
            .eval::<Promise, _>(wrapped.as_str())
            .map_err(|e| e.to_string())?;
        loop {
            if !ctx.execute_pending_job() {
                break;
            }
        }
        match promise.result::<String>() {
            Some(Ok(s)) => Ok(s),
            Some(Err(_)) => {
                // 拒绝值从上下文异常里取(带真实 message,比 Error::Exception 可读)。
                let caught = ctx.catch();
                let msg = caught
                    .as_string()
                    .and_then(|s| s.to_string().ok())
                    .unwrap_or_else(|| "script rejected".to_string());
                Err(msg)
            }
            None => Err("codemode: script did not settle (no pending jobs left)".into()),
        }
    })
}

/// 字符级截断(避免切多字节字符):保头 `head` + 尾 `tail` 字符,中间以
/// 截断标记替代。`tail == 0` 为纯头截断。
pub(crate) fn cap_chars(s: &str, head: usize, tail: usize) -> String {
    let total = s.chars().count();
    if total <= head + tail {
        return s.to_string();
    }
    let skipped = total - head - tail;
    let head_s: String = s.chars().take(head).collect();
    let marker = format!("\n…[codemode: truncated {skipped} chars]…\n");
    if tail == 0 {
        format!("{head_s}{marker}")
    } else {
        let tail_s: String = s.chars().skip(head + skipped).collect();
        format!("{head_s}{marker}{tail_s}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channels() -> (
        tokio::sync::mpsc::UnboundedSender<ToolRequest>,
        std::sync::mpsc::Receiver<ToolResponse>,
        Arc<Mutex<String>>,
    ) {
        let (req_tx, mut req_rx) = tokio::sync::mpsc::unbounded_channel();
        let (rsp_tx, rsp_rx) = std::sync::mpsc::channel();
        let console = Arc::new(Mutex::new(String::new()));
        // 自动应答 echo 服务:把参数名回显;Search 变体返回固定目录。
        let console2 = Arc::clone(&console);
        std::thread::spawn(move || {
            while let Some(request) = req_rx.blocking_recv() {
                let resp = match request {
                    ToolRequest::Call { name, args_json } => Ok(format!("{name}:{args_json}")),
                    ToolRequest::Search { query } => {
                        Ok(format!(r#"[{{"name":"{query}-hit","description":"d"}}]"#))
                    }
                    ToolRequest::Describe { name } => {
                        Ok(format!(r#"{{"name":"{name}","schema":{{}}}}"#))
                    }
                };
                let _ = rsp_tx.send(resp);
            }
            drop(console2);
        });
        (req_tx, rsp_rx, console)
    }

    #[test]
    fn bridges_tools_and_stringifies_returns() {
        let (req_tx, rsp_rx, console) = channels();
        let out = run_js(
            "const a = tools.read_file({path: \"x\"});\nreturn { got: a };".to_string(),
            Duration::from_secs(5),
            req_tx,
            rsp_rx,
            console,
        )
        .unwrap();
        assert!(
            out.contains("read_file:{\\\"path\\\":\\\"x\\\"}"),
            "bridged result should embed tool output: {out}"
        );
    }

    #[test]
    fn tool_error_throws_catchable_js_error() {
        let (req_tx, mut req_rx) = tokio::sync::mpsc::unbounded_channel();
        let (rsp_tx, rsp_rx) = std::sync::mpsc::channel();
        // 应答错误
        std::thread::spawn(move || {
            while req_rx.blocking_recv().is_some() {
                let _ = rsp_tx.send(Err("permission denied".to_string()));
            }
        });
        let r = run_js(
            "try { tools.read_file({}); } catch (e) { return \"caught:\" + e.message; }"
                .to_string(),
            Duration::from_secs(5),
            req_tx,
            rsp_rx,
            Arc::new(Mutex::new(String::new())),
        )
        .unwrap();
        assert_eq!(r, "caught:permission denied");
    }

    #[test]
    fn deadline_interrupts_infinite_loop() {
        let (req_tx, req_rx) = tokio::sync::mpsc::unbounded_channel();
        drop(req_rx);
        let (_rsp_tx, rsp_rx) = std::sync::mpsc::channel();
        let r = run_js(
            "while (true) {}".to_string(),
            Duration::from_millis(150),
            req_tx,
            rsp_rx,
            Arc::new(Mutex::new(String::new())),
        );
        assert!(r.is_err(), "infinite loop must be interrupted");
    }

    #[test]
    fn console_captured() {
        let (req_tx, rsp_rx, console) = channels();
        let _ = run_js(
            "console.log(\"hello\", \"world\"); return \"done\";".to_string(),
            Duration::from_secs(5),
            req_tx,
            rsp_rx,
            Arc::clone(&console),
        )
        .unwrap();
        assert_eq!(*console.lock().unwrap(), "hello world\n");
    }

    #[test]
    fn cap_chars_head_and_tail() {
        let s: String = (0..100)
            .map(|i| char::from(b'a' + (i % 26) as u8))
            .collect();
        let capped = cap_chars(&s, 10, 5);
        assert!(capped.contains("truncated 85 chars"));
        assert_eq!(
            capped.chars().count(),
            10 + 5 + "\n…[codemode: truncated 85 chars]…\n".chars().count()
        );
    }
}
