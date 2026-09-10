import { useCallback, useMemo, useRef } from "react";

/**
 * 面板数据请求的竞态防护：同一逻辑槽位内只有"最后一次发起"的请求允许落地。
 *
 * 用法：
 *   const req = useLatestRequest();
 *   const seq = req.begin();
 *   try {
 *     const data = await fetchXxx();
 *     if (req.isCurrent(seq)) setData(data);
 *   } finally {
 *     if (req.isCurrent(seq)) setLoading(false);
 *   }
 *
 * 同一组件需要多路独立防护（如列表加载与单文件 diff 各自独立竞态）时创建多个实例。
 * invalidate() 让所有在途请求立即过期，用于清空输入等场景。
 */
export function useLatestRequest() {
  const seqRef = useRef(0);
  const begin = useCallback(() => {
    seqRef.current += 1;
    return seqRef.current;
  }, []);
  const isCurrent = useCallback((seq: number) => seq === seqRef.current, []);
  const invalidate = useCallback(() => {
    seqRef.current += 1;
  }, []);
  // 返回对象保持稳定引用：调用方会把它放进 effect 依赖，
  // 不稳定引用会导致每次渲染重跑（无限重取）
  return useMemo(() => ({ begin, isCurrent, invalidate }), [begin, isCurrent, invalidate]);
}
