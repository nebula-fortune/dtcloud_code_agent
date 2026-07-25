interface Props {
  activeTab: string;
  onTabChange: (tab: string) => void;
}

const TABS = [
  { id: "terminal", label: "Terminal" },
  { id: "output", label: "Output" },
  { id: "problems", label: "Problems" },
  { id: "debug", label: "Debug" },
];

export function BottomPanel({ activeTab, onTabChange }: Props) {
  return (
    <div className="h-48 bg-surface border-t border-border-1 shrink-0 flex flex-col panel-enter">
      <div className="flex items-center bg-surface-2 border-b border-border-1 h-8 shrink-0">
        <div className="flex h-full">
          {TABS.map((tab) => (
            <button
              key={tab.id}
              onClick={() => onTabChange(tab.id)}
              className={`px-3 h-full text-xs font-medium transition-colors border-b-2 ${
                activeTab === tab.id
                  ? "text-content border-brand"
                  : "text-content-4 border-transparent hover:text-content-2"
              }`}
            >
              {tab.label}
            </button>
          ))}
        </div>
      </div>
      <div className="flex-1 overflow-auto p-2 font-mono text-xs text-content-2">
        {activeTab === "terminal" && <TerminalOutput />}
        {activeTab === "output" && <PlaceholderTab text="Build output appears here when the agent runs commands." />}
        {activeTab === "problems" && <PlaceholderTab text="Linter and type errors appear here." />}
        {activeTab === "debug" && <PlaceholderTab text="Debug console for tool calls and agent diagnostics." />}
      </div>
    </div>
  );
}

function TerminalOutput() {
  return (
    <div className="space-y-1">
      <div className="text-content-4">$ dtcloud-code serve</div>
      <div className="text-content-3">Listening on http://0.0.0.0:18787</div>
      <div className="text-content-4">Session ready. Waiting for input…</div>
      <div className="h-2" />
      <div className="text-content-4">Press Ctrl+J to toggle this panel.</div>
    </div>
  );
}

function PlaceholderTab({ text }: { text: string }) {
  return <div className="text-content-4 italic">{text}</div>;
}
