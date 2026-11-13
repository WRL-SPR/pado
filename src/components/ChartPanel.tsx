import { useEffect, useId, useMemo, useRef, useState } from "react";
import {
  tools,
  type ChartView,
  type ChartNode,
  type ChartQuery,
} from "../lib/ipc";
import { getEditor } from "./Editor";
import { graphLayout } from "./chartLayout";

export function ChartPanel({
  root,
  activePath,
  onOpen,
  onClose,
}: {
  root: string;
  activePath?: string;
  onOpen: (path: string) => Promise<void> | void;
  onClose: () => void;
}) {
  const [goal, setGoal] = useState("");
  const [query, setQuery] = useState<ChartQuery>({
    goal: "",
    path: activePath ?? "",
    mode: "calls",
    direction: "both",
    depth: 1,
  });
  const [version, setVersion] = useState(0),
    [expanded, setExpanded] = useState(false),
    [isometric, setIsometric] = useState(true);
  const [view, setView] = useState<ChartView | null>(null),
    [selected, setSelected] = useState<ChartNode | null>(null);
  const [error, setError] = useState(""),
    [loading, setLoading] = useState(false);
  const [camera, setCamera] = useState({ x: 0, y: 0, zoom: 1 }),
    [history, setHistory] = useState<ChartQuery[]>([]);
  const svg = useRef<SVGSVGElement>(null),
    marker = useId();
  const drag = useRef<{ x: number; y: number; cx: number; cy: number } | null>(
    null,
  );
  const change = (patch: Partial<ChartQuery>) => {
    setHistory((h) => [...h.slice(-19), query]);
    setQuery((q) => ({ ...q, ...patch }));
    setSelected(null);
    setCamera({ x: 0, y: 0, zoom: 1 });
  };
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        onClose();
      }
    };
    document.addEventListener("keydown", key);
    return () => document.removeEventListener("keydown", key);
  }, [onClose]);
  useEffect(() => {
    let current = true;
    setLoading(true);
    setError("");
    setView(null);
    tools
      .chartView(root, query)
      .then(
        (v) => {
          if (current) setView(v);
        },
        (e) => {
          if (current) setError(String(e));
        },
      )
      .finally(() => {
        if (current) setLoading(false);
      });
    return () => {
      current = false;
    };
  }, [root, query, version]);
  useEffect(() => {
    const el = svg.current;
    if (!el) return;
    const wheel = (e: WheelEvent) => {
      e.preventDefault();
      setCamera((c) => ({
        ...c,
        zoom: Math.min(
          4,
          Math.max(0.35, c.zoom * Math.exp(-e.deltaY * 0.0015)),
        ),
      }));
    };
    el.addEventListener("wheel", wheel, { passive: false });
    return () => el.removeEventListener("wheel", wheel);
  }, [view]);
  const layout = useMemo(
    () =>
      graphLayout(
        (view?.nodes ?? []).map((n) => n.id),
        view?.edges ?? [],
      ),
    [view],
  );
  const positions = new Map(layout.map((n) => [n.id, n]));
  const groups = useMemo(() => {
    const map = new Map<string, NonNullable<ChartView["files"]>>();
    for (const f of view?.files ?? []) {
      const dir = f.path.split("/").slice(0, -1).join("/") || "프로젝트";
      const list = map.get(dir) ?? [];
      list.push(f);
      map.set(dir, list);
    }
    return [...map].sort((a, b) => b[1].length - a[1].length).slice(0, 12);
  }, [view]);
  const fileNode = (path: string, signature?: string): ChartNode => ({
    id: path,
    path,
    label: path.split("/").pop() ?? path,
    line: 1,
    kind: "file",
    degree: 0,
    signature,
  });
  const open = async (node: ChartNode) => {
    try {
      await onOpen(`${root.replace(/[\\/]$/, "")}/${node.path}`);
      requestAnimationFrame(() => {
        getEditor()?.setPosition({ lineNumber: node.line, column: 1 });
        getEditor()?.revealLineInCenter(node.line);
      });
    } catch (e) {
      setError(String(e));
    }
  };
  const focus = (node: ChartNode) => {
    const name = node.kind === "file" ? "" : node.id;
    setGoal(name);
    change({
      mode: "calls",
      goal: name,
      path: node.kind === "file" ? node.path : "",
      depth: 1,
    });
  };
  const project = (x: number, y: number, z = 0) =>
    isometric
      ? `${380 + (x - y) * 0.5},${30 + (x + y) * 0.3 - z}`
      : `${35 + x},${25 + y * 0.8 - z}`;
  const tile = (x: number, y: number, w: number, h: number, z = 0) =>
    [
      project(x, y, z),
      project(x + w, y, z),
      project(x + w, y + h, z),
      project(x, y + h, z),
    ].join(" ");
  const modes = { calls: "호출 관계", structure: "전체 구조", route: "항로" };
  const count =
    query.mode === "calls"
      ? (view?.nodes?.length ?? 0)
      : query.mode === "route"
        ? (view?.route?.length ?? 0)
        : (view?.files?.length ?? 0);
  return (
    <section
      className={`chart-panel chart-explorer${expanded ? " expanded" : ""}`}
      role="dialog"
      aria-modal="false"
      aria-label="해도"
    >
      <header>
        <strong>해도</strong>
        <span className="muted">코드 탐색</span>
        <span className="spacer" />
        <button onClick={() => setExpanded((v) => !v)}>
          {expanded ? "작게" : "크게"}
        </button>
        <button onClick={onClose} aria-label="해도 닫기">
          닫기
        </button>
      </header>
      <nav aria-label="해도 보기">
        {(["calls", "structure", "route"] as const).map((mode) => (
          <button
            key={mode}
            aria-pressed={query.mode === mode}
            onClick={() => {
              setGoal("");
              change({ mode, goal: "", path: activePath ?? "" });
            }}
          >
            {modes[mode]}
          </button>
        ))}
      </nav>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          change({ goal: goal.trim(), path: "" });
        }}
      >
        <input
          value={goal}
          maxLength={4000}
          onChange={(e) => setGoal(e.target.value)}
          placeholder={
            query.mode === "calls"
              ? "함수 이름 또는 path::name"
              : "파일·함수 이름으로 항로 찾기"
          }
          aria-label="해도 목표"
        />
        <button type="submit" disabled={loading}>
          찾기
        </button>
        <button
          type="button"
          disabled={loading}
          onClick={() => setVersion((v) => v + 1)}
        >
          새로고침
        </button>
      </form>
      <div className="chart-toolbar">
        <button
          disabled={!history.length}
          onClick={() => {
            const q = history[history.length - 1];
            setQuery(q);
            setGoal(q.goal);
            setHistory((h) => h.slice(0, -1));
            setSelected(null);
          }}
        >
          ←
        </button>
        {query.mode === "calls" && (
          <>
            <select
              aria-label="호출 방향"
              value={query.direction}
              onChange={(e) =>
                change({ direction: e.target.value as ChartQuery["direction"] })
              }
            >
              <option value="both">양방향</option>
              <option value="incoming">들어오는 호출</option>
              <option value="outgoing">나가는 호출</option>
            </select>
            <span>{query.depth}단계</span>
            <button
              disabled={query.depth >= 3}
              onClick={() => change({ depth: query.depth + 1 })}
            >
              한 단계 확장
            </button>
          </>
        )}
        <button
          onClick={() => {
            setGoal("");
            change({ goal: "", path: activePath ?? "", depth: 1 });
          }}
        >
          현재 파일
        </button>
        <span className="spacer" />
        <button
          aria-label="해도 축소"
          onClick={() =>
            setCamera((c) => ({ ...c, zoom: Math.max(0.35, c.zoom * 0.8) }))
          }
        >
          −
        </button>
        <button
          aria-label="해도 확대"
          onClick={() =>
            setCamera((c) => ({ ...c, zoom: Math.min(4, c.zoom * 1.25) }))
          }
        >
          +
        </button>
        <button onClick={() => setCamera({ x: 0, y: 0, zoom: 1 })}>맞춤</button>
        {query.mode === "structure" && (
          <button
            aria-pressed={isometric}
            onClick={() => setIsometric((v) => !v)}
          >
            {isometric ? "입체" : "평면"}
          </button>
        )}
      </div>
      {loading && (
        <p role="status" className="chart-message">
          공유 해도를 읽고 있어요…
        </p>
      )}
      {error && (
        <p className="notice error" role="alert">
          {error}
        </p>
      )}
      <div className="chart-canvas" aria-busy={loading}>
        <svg
          ref={svg}
          viewBox="0 0 760 420"
          aria-label={modes[query.mode]}
          onPointerDown={(e) => {
            if ((e.target as Element).closest(".chart-node")) return;
            drag.current = {
              x: e.clientX,
              y: e.clientY,
              cx: camera.x,
              cy: camera.y,
            };
            e.currentTarget.setPointerCapture(e.pointerId);
          }}
          onPointerMove={(e) => {
            if (drag.current) {
              const scale = 760 / e.currentTarget.getBoundingClientRect().width;
              setCamera((c) => ({
                ...c,
                x: drag.current!.cx + (e.clientX - drag.current!.x) * scale,
                y: drag.current!.cy + (e.clientY - drag.current!.y) * scale,
              }));
            }
          }}
          onPointerUp={() => {
            drag.current = null;
          }}
          onPointerCancel={() => {
            drag.current = null;
          }}
        >
          <defs>
            <marker
              id={marker}
              viewBox="0 0 10 10"
              refX="16"
              refY="5"
              markerWidth="5"
              markerHeight="5"
              orient="auto"
            >
              <path d="M0 0L10 5L0 10z" fill="currentColor" />
            </marker>
          </defs>
          <g
            transform={`translate(${380 + camera.x} ${210 + camera.y}) scale(${camera.zoom}) translate(-380 -210)`}
          >
            {query.mode === "calls" && (
              <>
                {(view?.edges ?? []).map((edge, i) => {
                  const a = positions.get(edge.from),
                    b = positions.get(edge.to);
                  return a && b ? (
                    <path
                      key={i}
                      d={
                        a === b
                          ? `M${a.x} ${a.y - 8}C${a.x + 45} ${a.y - 65},${a.x - 45} ${a.y - 65},${a.x} ${a.y - 8}`
                          : `M${a.x} ${a.y}L${b.x} ${b.y}`
                      }
                      className={`chart-edge${selected && (edge.from === selected.id || edge.to === selected.id) ? " selected" : ""}`}
                      markerEnd={`url(#${marker})`}
                    >
                      <title>
                        {edge.from} → {edge.to} · {edge.strategy} · 줄{" "}
                        {edge.line}
                      </title>
                    </path>
                  ) : null;
                })}
                {(view?.nodes ?? []).map((node) => {
                  const p = positions.get(node.id);
                  if (!p) return null;
                  return (
                    <g
                      key={node.id}
                      className={`chart-node symbol${selected?.id === node.id ? " selected" : ""}`}
                      transform={`translate(${p.x} ${p.y})`}
                      role="button"
                      tabIndex={0}
                      aria-label={`${node.label} 선택`}
                      onClick={() => setSelected(node)}
                      onDoubleClick={() => focus(node)}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") setSelected(node);
                      }}
                    >
                      <title>{node.id}</title>
                      <circle
                        className="chart-halo"
                        r={17 + Math.min(12, node.degree)}
                      />
                      <circle r={6 + Math.min(7, node.degree / 2)} />
                      <text textAnchor="middle" y="30">
                        {node.label.length > 25
                          ? `${node.label.slice(0, 24)}…`
                          : node.label}
                      </text>
                    </g>
                  );
                })}
              </>
            )}
            {query.mode === "structure" &&
              groups.map(([dir, files], g) => {
                const gx = (g % 3) * 225,
                  gy = Math.floor(g / 3) * 120;
                const [tx, ty] = project(gx + 5, gy + 12).split(",");
                return (
                  <g key={dir}>
                    <polygon
                      className="chart-district"
                      points={tile(gx, gy, 215, 110)}
                    />
                    <text className="chart-district-label" x={tx} y={ty}>
                      {dir.length > 24 ? `…${dir.slice(-23)}` : dir}
                    </text>
                    {files.slice(0, 20).map((f, i) => {
                      const x = gx + 12 + (i % 5) * 38,
                        y = gy + 30 + Math.floor(i / 5) * 18,
                        h = isometric
                          ? Math.min(18, Math.log2(f.lines + 1) * 2)
                          : 0;
                      const node = fileNode(f.path, f.names.join(", "));
                      return (
                        <g
                          key={f.path}
                          className={`chart-node building${selected?.path === f.path ? " selected" : ""}`}
                          role="button"
                          tabIndex={0}
                          aria-label={`${f.path} 선택`}
                          onClick={() => setSelected(node)}
                          onDoubleClick={() => open(node)}
                          onKeyDown={(e) => {
                            if (e.key === "Enter") setSelected(node);
                          }}
                        >
                          <title>
                            {f.path} · {f.lines}줄 · 의존하는 파일 {f.users}개
                          </title>
                          {isometric && (
                            <polygon
                              className="chart-building-side"
                              points={[
                                project(x, y + 13),
                                project(x + 28, y + 13),
                                project(x + 28, y + 13, h),
                                project(x, y + 13, h),
                              ].join(" ")}
                            />
                          )}
                          <polygon
                            className="chart-building-top"
                            points={tile(x, y, 28, 13, h)}
                            style={{
                              fill: `hsl(${((f.path.charCodeAt(f.path.lastIndexOf(".") + 1) || 100) * 7) % 360} 30% 37%)`,
                            }}
                          />
                        </g>
                      );
                    })}
                  </g>
                );
              })}
            {query.mode === "route" &&
              (view?.route ?? []).map((node, i) => {
                const x = 35 + (i % 3) * 240,
                  y = 50 + Math.floor(i / 3) * 120;
                return (
                  <g
                    key={node.path}
                    transform={`translate(${x} ${y})`}
                    className="chart-node route"
                    role="button"
                    tabIndex={0}
                    aria-label={`${node.path} 선택`}
                    onClick={() => setSelected(fileNode(node.path))}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") setSelected(fileNode(node.path));
                    }}
                  >
                    <rect width="210" height="65" rx="7" />
                    <text x="10" y="23">
                      {i + 1}. {node.path.split("/").pop()}
                    </text>
                    <text x="10" y="45" className="chart-node-path">
                      {node.why.join(", ").slice(0, 24) || "다른 파일의 바탕"}
                    </text>
                  </g>
                );
              })}
          </g>
        </svg>
        {!loading && view && !count && (
          <p className="chart-empty">
            {query.mode === "calls"
              ? "기록된 호출 후보가 없어요. 함수 이름으로 찾거나 전체 구조를 보세요."
              : "파일·함수 이름을 확인해 주세요."}
          </p>
        )}
      </div>
      <div className="chart-selection">
        {selected ? (
          <>
            <strong>{selected.label}</strong>
            <span className="muted">
              {selected.path}:{selected.line}
            </span>
            {selected.signature && <code>{selected.signature}</code>}
            <div>
              <button onClick={() => open(selected)}>코드 열기</button>
              <button onClick={() => focus(selected)}>여기서 관계 보기</button>
            </div>
          </>
        ) : (
          <span className="muted">
            노드를 선택해 내용을 보고, 두 번 누르면 그곳에서 탐색해요. 배경
            드래그·휠로 이동·확대.
          </span>
        )}
      </div>
      <footer className="chart-caption">
        {query.mode === "calls"
          ? `${count}개 노드 · ${view?.edges?.length ?? 0}개 연결${view?.limited ? " · 일부만 표시" : ""} · 미해석 호출 ${view?.unresolved ?? 0}곳`
          : `파일 ${view?.total ?? 0}개 · ${query.mode === "structure" ? "상위 120개 중 최대 12폴더·폴더별 20개 표시 · 높이: 코드 줄 수" : "읽을 순서"}`}
        <br />
        구문 기반 {query.mode === "calls" ? "호출 후보" : "의존 관계"}이며
        타입·실행으로 검증한 결과는 아니에요.
      </footer>
    </section>
  );
}
