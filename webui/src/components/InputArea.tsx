import { useState } from 'preact/hooks';

interface Props {
  onSend: (text: string) => void;
  onStop: () => void;
  streaming: boolean;
}

export function InputArea({ onSend, onStop, streaming }: Props) {
  const [text, setText] = useState('');

  const handleSubmit = (e: Event) => {
    e.preventDefault();
    if (text.trim() && !streaming) {
      onSend(text.trim());
      setText('');
    }
  };

  const handleKeyDown = (e: KeyboardEvent) => {
    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault();
      handleSubmit(e);
    }
  };

  return (
    <form onSubmit={handleSubmit} class="flex gap-2 p-4 bg-surface border-t border-accent2 shrink-0">
      <textarea
        value={text}
        onInput={(e: any) => setText(e.target.value)}
        onKeyDown={handleKeyDown}
        placeholder="Type a message... (Shift+Enter for newline)"
        disabled={streaming}
        rows={1}
        class="flex-1 px-4 py-2.5 bg-bg border border-accent2 rounded-lg text-text text-sm outline-none focus:border-accent transition-colors disabled:opacity-50 resize-none min-h-[40px] max-h-[200px]"
      />
      {streaming ? (
        <button
          type="button"
          onClick={onStop}
          class="px-5 py-2.5 bg-red-600 text-white rounded-lg text-sm font-medium hover:bg-red-700 transition-colors shrink-0"
        >
          ■ Stop
        </button>
      ) : (
        <button
          type="submit"
          disabled={!text.trim()}
          class="px-5 py-2.5 bg-accent text-white rounded-lg text-sm font-medium hover:bg-accent/90 transition-colors disabled:opacity-50 disabled:cursor-not-allowed shrink-0"
        >
          Send
        </button>
      )}
    </form>
  );
}
