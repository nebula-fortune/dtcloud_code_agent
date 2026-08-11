import { useCallback, useEffect, useMemo, useState } from "react";

export const DEFAULT_MESSAGE_WINDOW_SIZE = 60;

export function useMessageWindow<T>(messages: T[], pageSize = DEFAULT_MESSAGE_WINDOW_SIZE) {
  const [visibleCount, setVisibleCount] = useState(pageSize);

  useEffect(() => {
    if (messages.length === 0) setVisibleCount(pageSize);
  }, [messages.length, pageSize]);

  const hiddenCount = Math.max(0, messages.length - visibleCount);
  const visibleMessages = useMemo(
    () => messages.slice(Math.max(0, messages.length - visibleCount)),
    [messages, visibleCount]
  );
  const showEarlier = useCallback(() => {
    setVisibleCount((count) => Math.min(messages.length, count + pageSize));
  }, [messages.length, pageSize]);

  return { visibleMessages, hiddenCount, nextPageCount: Math.min(pageSize, hiddenCount), showEarlier };
}
