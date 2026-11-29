// 协议级 mock 模型服务：OpenAI 兼容的 /v1/chat/completions，按对话状态回放
// 脚本化的回复与工具调用。用来让真实 TUI 跑完整的 agent turn——真实写文件、
// 执行命令、自动提交、自动推送——而不花任何模型额度。
//
// 只验证链路和时序，不验证模型行为（对收尾提示的遵从度、输出质量等仍需真模型）。
//
// 用法：node mock-llm.mjs <port> <log.jsonl>
//
// 路由（看最后一条消息）：
//   - 最后一条是 tool 结果          → 收尾文本；
//   - 最后一条是 user，且对话的系统提示含「旁路会话」 → 文本 + ls(.)；
//   - user 含「add a greeting」      → 文本 + write_file(hello.txt)；
//   - user 含「运行测试」或「smoke check」 → 文本 + Bash(echo smoke-test-ok)；
//   - 其它                          → 一句回显文本；
//   - max_tokens == 1（缓存保活）   → "ok"。
// 每个请求的摘要追加到日志：序号、各消息角色、最后一条 assistant 的工具名、
// 最后一条 user 的前 60 个字符、是否旁路会话。

import { createServer } from "node:http";
import { appendFileSync } from "node:fs";

const port = Number(process.argv[2] ?? 18765);
const logPath = process.argv[3] ?? "mock-llm.log.jsonl";
let seq = 0;

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

const sse = (res, obj) => res.write(`data: ${JSON.stringify(obj)}\n\n`);

const text = (delta) => ({
  id: "mock",
  object: "chat.completion.chunk",
  choices: [{ index: 0, delta: { content: delta }, finish_reason: null }],
});
const callStart = (id, name) => ({
  id: "mock",
  object: "chat.completion.chunk",
  choices: [
    {
      index: 0,
      delta: {
        tool_calls: [{ index: 0, id, type: "function", function: { name, arguments: "" } }],
      },
      finish_reason: null,
    },
  ],
});
const callArgs = (args) => ({
  id: "mock",
  object: "chat.completion.chunk",
  choices: [
    {
      index: 0,
      delta: { tool_calls: [{ index: 0, function: { arguments: args } }] },
      finish_reason: null,
    },
  ],
});
const finish = (reason) => ({
  id: "mock",
  object: "chat.completion.chunk",
  choices: [{ index: 0, delta: {}, finish_reason: reason }],
});
const usage = (prompt, completion) => ({
  id: "mock",
  object: "chat.completion.chunk",
  choices: [],
  usage: {
    prompt_tokens: prompt,
    completion_tokens: completion,
    total_tokens: prompt + completion,
    prompt_tokens_details: { cached_tokens: 0 },
  },
});

async function respond(res, { say, call }) {
  res.writeHead(200, {
    "content-type": "text/event-stream",
    "cache-control": "no-cache",
    connection: "keep-alive",
  });
  let completion = 0;
  if (say) {
    // 逐词吐出，让 TUI 有机会渲染流式状态。
    for (const word of say.split(/(?<= )/)) {
      sse(res, text(word));
      completion += 2;
      await sleep(120);
    }
  }
  if (call) {
    await sleep(150);
    sse(res, callStart(call.id, call.name));
    sse(res, callArgs(JSON.stringify(call.args)));
    sse(res, finish("tool_calls"));
    completion += 12;
  } else {
    sse(res, finish("stop"));
  }
  sse(res, usage(1200 + seq * 7, completion));
  res.write("data: [DONE]\n\n");
  res.end();
}

function route(messages) {
  const last = messages.at(-1) ?? {};
  const systemText = messages
    .filter((m) => m.role === "system")
    .map((m) => (typeof m.content === "string" ? m.content : JSON.stringify(m.content)))
    .join("\n");
  const isSide = systemText.includes("旁路会话");
  const lastUser = [...messages].reverse().find((m) => m.role === "user");
  const userText = typeof lastUser?.content === "string" ? lastUser.content : "";
  if (last.role === "tool") {
    return {
      say: isSide ? "上面就是当前目录的文件清单。" : "完成了。文件已写好并确认过内容。",
      isSide,
      userText,
    };
  }
  if (isSide) {
    return { say: "我先列一下目录。", call: { id: "side-1", name: "ls", args: { path: "." } }, isSide, userText };
  }
  if (userText.includes("add a greeting")) {
    return {
      say: "我来创建一个问候文件。",
      call: { id: "call-write-1", name: "write_file", args: { path: "hello.txt", content: "hello world\n" } },
      isSide,
      userText,
    };
  }
  if (userText.includes("运行测试") || userText.includes("smoke check")) {
    return {
      say: "我跑一个快速的检查命令。",
      call: { id: "call-bash-1", name: "Bash", args: { command: "echo smoke-test-ok" } },
      isSide,
      userText,
    };
  }
  return { say: `（mock 回复）收到：${userText.slice(0, 40)}`, isSide, userText };
}

const server = createServer((req, res) => {
  if (req.method !== "POST" || !req.url.endsWith("/chat/completions")) {
    res.writeHead(200, { "content-type": "application/json" });
    res.end(JSON.stringify({ ok: true }));
    return;
  }
  let body = "";
  req.on("data", (chunk) => (body += chunk));
  req.on("end", async () => {
    seq += 1;
    let request = {};
    try {
      request = JSON.parse(body);
    } catch {
      request = {};
    }
    const messages = request.messages ?? [];
    const lastAssistant = [...messages].reverse().find((m) => m.role === "assistant");
    const pick = route(messages);
    appendFileSync(
      logPath,
      JSON.stringify({
        seq,
        roles: messages.map((m) => m.role),
        tools: (lastAssistant?.tool_calls ?? []).map((t) => t.function?.name),
        user: pick.userText.slice(0, 60),
        isSide: pick.isSide,
        max_tokens: request.max_tokens,
      }) + "\n",
    );
    if (request.max_tokens === 1) {
      // 缓存保活之类的请求：同样走 SSE，立刻回一句。
      await respond(res, { say: "ok" });
      return;
    }
    await respond(res, pick);
  });
});

server.listen(port, "127.0.0.1", () => {
  console.log(`mock-llm listening on http://127.0.0.1:${port}/v1 (log: ${logPath})`);
});
