import { useState, useEffect } from "react";
import {
  tauriSshTest, tauriSshSave, tauriSshList,
  tauriSpecGenerate,
  tauriDtcloudCreateModule,
  onSpecEvent,
} from "../../lib/tauri";
import { Icon } from "../common/Icons";

export function ToolsPanel() {
  // SSH
  const [sshHost, setSshHost] = useState("");
  const [sshPort, setSshPort] = useState(22);
  const [sshUser, setSshUser] = useState("");
  const [sshName, setSshName] = useState("");
  const [sshList, setSshList] = useState<Array<{ name: string; host: string; port: number; user: string }>>([]);
  const [sshTesting, setSshTesting] = useState(false);
  const [sshResult, setSshResult] = useState("");

  // Spec
  const [specReq, setSpecReq] = useState("");
  const [specResult, setSpecResult] = useState("");
  const [specRunning, setSpecRunning] = useState(false);

  // DTCloud
  const [moduleName, setModuleName] = useState("");
  const [moduleResult, setModuleResult] = useState("");

  const loadSsh = async () => {
    try { setSshList(await tauriSshList()); } catch {}
  };

  useEffect(() => {
    loadSsh();
    const setupListener = async () => {
      const unlisten = await onSpecEvent((data) => {
        setSpecResult((prev) => prev + data);
      });
      return unlisten;
    };
    const promise = setupListener();
    return () => { promise.then((fn) => fn()); };
  }, []);

  const handleSshTest = async () => {
    setSshTesting(true); setSshResult("");
    try {
      const result = await tauriSshTest(sshHost, sshPort, sshUser);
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

  const handleSpec = async () => {
    if (!specReq.trim()) return;
    setSpecRunning(true); setSpecResult("");
    try { await tauriSpecGenerate(specReq); } catch {} finally { setSpecRunning(false); }
  };

  const handleCreateModule = async () => {
    if (!moduleName.trim()) return;
    try {
      const result = await tauriDtcloudCreateModule(moduleName);
      setModuleResult(`✓ ${result}`);
    } catch (e) { setModuleResult(`✗ ${e}`); }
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
            {sshList.map((s) => (
              <div key={s.name} className="text-xs text-muted px-2 py-1 bg-surface-2 rounded">
                {s.name}: {s.user}@{s.host}:{s.port}
              </div>
            ))}
          </div>
        </section>

        {/* Spec Generator */}
        <section>
          <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-3">Spec 规格生成器</h3>
          <textarea value={specReq} onChange={(e) => setSpecReq(e.target.value)} placeholder="描述你的需求..." rows={3}
            className="w-full px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none resize-none" />
          <button onClick={handleSpec} disabled={specRunning}
            className="mt-2 px-3 py-1.5 text-white rounded text-xs disabled:opacity-50"
            style={{ background: "var(--color-primary)" }}>
            {specRunning ? "生成中..." : "生成规格"}
          </button>
          {specResult && (
            <pre className="mt-2 p-2 bg-base rounded text-xs text-content-2 font-mono whitespace-pre-wrap max-h-40 overflow-y-auto">{specResult}</pre>
          )}
        </section>

        {/* DTCloud Module Creator */}
        <section>
          <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-3">DTCloud 模块创建</h3>
          <div className="flex gap-2">
            <input value={moduleName} onChange={(e) => setModuleName(e.target.value)} placeholder="模块技术名 (如 library_book)"
              className="flex-1 px-2 py-1.5 bg-base border border-border rounded text-sm text-content outline-none" />
            <button onClick={handleCreateModule}
              className="px-3 py-1.5 text-white rounded text-xs"
              style={{ background: "var(--color-primary)" }}>
              创建
            </button>
          </div>
          {moduleResult && <p className="mt-2 text-xs" style={{ color: moduleResult.startsWith("✓") ? "var(--color-success)" : "var(--color-danger)" }}>{moduleResult}</p>}
        </section>
      </div>
    </div>
  );
}
