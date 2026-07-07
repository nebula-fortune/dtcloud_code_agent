import { Chat } from './components/Chat';

export function App() {
  return (
    <div class="h-full flex flex-col">
      {/* Header */}
      <header class="flex items-center gap-3 px-5 py-3 bg-surface border-b border-accent2 shrink-0">
        <h1 class="text-lg font-bold text-accent">DTCloud Code Agent</h1>
        <span class="text-sm text-muted">DeepSeek-native AI coding agent</span>
      </header>

      {/* Chat area */}
      <Chat />
    </div>
  );
}
