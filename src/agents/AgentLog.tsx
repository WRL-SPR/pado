import { useEffect, useRef, useSyncExternalStore } from "react";
import type { Task } from "./tasks";

const noop = () => () => {};

/** The agent's raw event stream, for when the cards hide a detail you need. */
export function AgentLog({ task }: { task: Task | null }) {
  const state = useSyncExternalStore(task?.session.subscribe ?? noop, () => task?.session.state);
  const box = useRef<HTMLPreElement>(null);

  useEffect(() => {
    if (box.current) box.current.scrollTop = box.current.scrollHeight;
  }, [state?.log.length]);

  if (!task) return <div className="agent-log empty muted">작업을 열면 에이전트가 보낸 원본 기록이 여기에 보여요.</div>;
  return (
    <pre ref={box} className="agent-log">
      {state?.log.length ? state.log.join("\n") : "아직 기록이 없어요."}
    </pre>
  );
}
