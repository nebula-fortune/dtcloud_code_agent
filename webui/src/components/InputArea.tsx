import { useState } from 'preact/hooks';

interface Props {
  onSend: (text: string) => void;
  disabled: boolean;
}

export function InputArea({ onSend, disabled }: Props) {
  const [text, setText] = useState('');

  const handleSubmit = (e: Event) => {
    e.preventDefault();
    if (text.trim() && !disabled) {
      onSend(text.trim());
      setText('');
    }
  };

  return (
    <form onSubmit={handleSubmit} class="flex gap-2 p-4 bg-surface border-t border-accent2 shrink-0">
      <input
        type="text"
        value={text}
        onInput={(e: any) => setText(e.target.value)}
        placeholder="Type a message..."
        disabled={disabled}
        class="flex-1 px-4 py-2.5 bg-bg border border-accent2 rounded-lg text-text text-sm outline-none focus:border-accent transition-colors disabled:opacity-50"
      />
      <button
        type="submit"
        disabled={disabled || !text.trim()}
        class="px-5 py-2.5 bg-accent text-white rounded-lg text-sm font-medium hover:bg-accent/90 transition-colors disabled:opacity-50 disabled:cursor-not-allowed"
      >
        {disabled ? '...' : 'Send'}
      </button>
    </form>
  );
}
