// ~keep
// 会话同步纯判定：回放窗口、回放完成与陈旧 attach 代次校验，避免历史事实副作用与并发切换竞态。

export function isPastReplayTarget(targetSeq: number, threadSeq: number): boolean {
  return targetSeq > 0 && threadSeq > targetSeq;
}

export function isReplayingFact(targetSeq: number, threadSeq: number): boolean {
  return targetSeq > 0 && threadSeq <= targetSeq;
}

export function isReplayComplete(targetSeq: number, threadSeq: number): boolean {
  return targetSeq > 0 && threadSeq >= targetSeq;
}

export function isStaleAttach(disposed: boolean, seq: number, currentSeq: number): boolean {
  return disposed || seq !== currentSeq;
}
