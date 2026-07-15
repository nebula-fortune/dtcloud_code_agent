import { useState, useEffect } from "react";
import {
  tauriSshTest, tauriSshSave, tauriSshList, tauriSshDelete,
} from "../../lib/tauri";
import { Icon } from "../common/Icons";

export function ToolsPanel() {
  // SSH
  const [sshHost, setSshHost] = useState("");
  const [sshPort, setSshPort] = useState(22);
  const [sshUser, setSshUser] = useState("");
  const [sshPassword, setSshPassword] = useState("");
  const [sshName, setSshName] = useState("");
  const [sshList, setSshList] = useState<Array<{ name: string; host: string; port: number; user: string }>>([]);
  const [sshTesting, setSshTesting] = useState(false);
  const [sshResult, setSshResult] = useState("");

  const loadSsh = async () => {
    try { setSshList(await tauriSshList()); } catch {}
  };

  useEffect(() => {
    loadSsh();
  }, []);

  const handleSshTest = async () => {
    setSshTesting(true); setSshResult("");
    try {
      const result = await tauriSshTest(sshHost, sshPort, sshUser, sshPassword || undefined);
      setSshResult(`✓ ${result}`);
    } catch (e) { setSshResult(`✗ ${e}`); } finally { setSshTesting(false); }
  };

  const handleSshSave = async () => {
    if (!sshName.trim()) return;
    try {
      await tauriSshSave(sshName, sshHost, sshPort, sshUser);
      setSshName(""); loadSsh();
    } catch {}
  };

  const handleSshDelete = async (name: string) => {
    try {
      await tauriSshDelete(name);
      loadSsh();
    } catch {}
  };

  const handleSshSelect = (config: { host: string; port: number; user: string }) => {
    setSshHost(config.host);
    setSshPort(config.port);
    setSshUser(config.user);
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="tools" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">工具</span>
      </div>

      <div className="flex-1 overflow-y-auto p-4 space-y-6">
        {/* SSH */}
        <section>
          <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-3">SSH 远程连接</h3>
          <div className="space-y-2">
            <div className="flex gap-2">
              <input value={sshHost} onChange={(e) => setSshHost(e.target.value)} placeholder="主机" className="flex-1 px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none" />
              <input type="number" value={sshPort} onChange={(e) => setSshPort(parseInt(e.target.value) || 22)} className="w-20 px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none" />
              <input value={sshUser} onChange={(e) => setSshUser(e.target.value)} placeholder="用户名" className="w-28 px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none" />
            </div>
            <div className="flex gap-2">
              <input type="password" value={sshPassword} onChange={(e) => setSshPassword(e.target.value)} placeholder="密码（可选，留空用密钥）" className="flex-1 px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none" />
            </div>
            <div className="flex gap-2 items-center">
              <button onClick={handleSshTest} disabled={sshTesting}
                className="px-3 py-1.5 text-white rounded text-xs disabled:opacity-50"
                style={{ background: "var(--color-primary)" }}>
                {sshTesting ? "测试中..." : "测试连接"}
              </button>
              <input value={sshName} onChange={(e) => setSshName(e.target.value)} placeholder="保存名称" className="flex-1 px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none" />
              <button onClick={handleSshSave} className="px-3 py-1.5 rounded text-xs border border-border text-muted hover:text-content">保存</button>
            </div>
            {sshResult && <p className="text-xs" style={{ color: sshResult.startsWith("✓") ? "var(--color-success)" : "var(--color-danger)" }}>{sshResult}</p>}
            {sshList.length > 0 && (
              <div className="mt-2">
                <p className="text-xs text-muted mb-1">已保存的连接：</p>
                {sshList.map((s) => (
                  <div key={s.name} className="flex items-center justify-between text-xs px-2 py-1.5 bg-surface-2 rounded mb-1">
                    <button onClick={() => handleSshSelect(s)} className="flex-1 text-left hover:text-primary">
                      {s.name}: {s.user}@{s.host}:{s.port}
                    </button>
                    <button onClick={() => handleSshDelete(s.name)} className="ml-2 text-danger hover:text-danger/80">删除</button>
                  </div>
                ))}
              </div>
            )}
          </div>
        </section>

        {/* DTCloud Module Creator - 已移至独立 DTCloud 面板 */}
      </div>
    </div>
  );
}
