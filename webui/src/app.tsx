import { Chat } from './components/Chat';

export function App() {
  // Model info from environment (set by the server via meta tag or fetch).
  // For the MVP, show a static label — the server could inject it.
  return (
    <div class="h-full flex flex-col">
      {/* Header */}
      <header class="flex items-center gap-3 px-5 py-3 bg-surface border-b border-accent2 shrink-0">
        <h1 class="text-lg font-bold text-accent shrink-0">DTCloud Code Agent</h1>
        <span class="text-xs text-muted hidden sm:inline truncate">DeepSeek-native AI coding agent</span>
        <div class="ml-auto flex items-center gap-2 text-xs text-muted">
          <span class="bg-accent2/50 px-2 py-0.5 rounded">v{__APP_VERSION__}</span>
        </div>
      </header>

      {/* Chat area */}
      <Chat />
    </div>
  );
}
