import { useCallback, useEffect, useMemo, useState } from "react";

export const DEFAULT_MESSAGE_WINDOW_SIZE = 60;

export function useMessageWindow<T>(messages: T[], pageSize = DEFAULT_MESSAGE_WINDOW_SIZE) {
  const [windowEnd, setWindowEnd] = useState<number | null>(null);

  useEffect(() => {
    if (messages.length === 0) setWindowEnd(null);
  }, [messages.length]);

  const resolvedEnd = windowEnd === null ? messages.length : Math.min(windowEnd, messages.length);
  const windowStart = Math.max(0, resolvedEnd - pageSize);
  const visibleMessages = useMemo(
    () => messages.slice(windowStart, resolvedEnd),
    [messages, resolvedEnd, windowStart]
  );
  const hiddenBefore = windowStart;
  const hiddenAfter = Math.max(0, messages.length - resolvedEnd);

  const showEarlier = useCallback(() => {
    setWindowEnd(Math.max(pageSize, resolvedEnd - pageSize));
  }, [pageSize, resolvedEnd]);
  const showLater = useCallback(() => {
    const nextEnd = Math.min(messages.length, resolvedEnd + pageSize);
    setWindowEnd(nextEnd >= messages.length ? null : nextEnd);
  }, [messages.length, pageSize, resolvedEnd]);
  const showLatest = useCallback(() => {
    setWindowEnd(null);
  }, []);

  return {
    visibleMessages,
    windowStart,
    hiddenBefore,
    hiddenAfter,
    earlierCount: Math.min(pageSize, hiddenBefore),
    newerCount: Math.min(pageSize, hiddenAfter),
    isFollowingLatest: windowEnd === null,
    showEarlier,
    showLater,
    showLatest,
  };
}
