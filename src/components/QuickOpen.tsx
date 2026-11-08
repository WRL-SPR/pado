import { useEffect, useMemo, useRef, useState } from "react";
import { Search } from "lucide-react";
import { baseName, fs } from "../lib/ipc";
import { FileIcon } from "./FileIcon";
import { HIDDEN_DIRS } from "./FileTree";

const MAX_FILES = 20000;
const cache = new Map<string, Promise<string[]>>();

/** Every file under root (minus build and dependency folders), walked one level at a time. */
function collectFiles(root: string, fresh = false): Promise<string[]> {
  if (fresh || !cache.has(root)) {
    cache.set(
      root,
      (async () => {
        const files: string[] = [];
        let dirs = [root];
        while (dirs.length && files.length < MAX_FILES) {
          const listings = await Promise.all(dirs.map((d) => fs.readDir(d).catch(() => [])));
          dirs = [];
          for (const e of listings.flat()) {
            if (e.is_dir) {
              if (!HIDDEN_DIRS.has(e.name)) dirs.push(e.path);
            } else files.push(e.path);
          }
        }
        return files;
      })(),
    );
  }
  return cache.get(root)!;
}

export function forgetFiles(root: string) {
  cache.delete(root);
}

/** Characters of `query` appear in `text` in order. Lower score is a better match. */
function score(rel: string, query: string): number | null {
  const text = rel.toLowerCase();
  let pos = 0;
  for (const ch of query) {
    pos = text.indexOf(ch, pos);
    if (pos < 0) return null;
    pos++;
  }
  const name = baseName(text);
  return (name.startsWith(query) ? 0 : name.includes(query) ? 1000 : 2000) + text.length;
}

export function QuickOpen({ root, onOpen, onClose }: {
  root: string;
  onOpen: (path: string) => void;
  onClose: () => void;
}) {
  const [files, setFiles] = useState<string[] | null>(null);
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState(0);
  const input = useRef<HTMLInputElement>(null);

  useEffect(() => {
    let alive = true;
    // The last list shows at once; a fresh walk follows, since agents and the user add files.
    collectFiles(root).then((f) => alive && setFiles(f));
    collectFiles(root, true).then((f) => alive && setFiles(f));
    input.current?.focus();
    return () => {
      alive = false;
    };
  }, [root]);

  const rel = (p: string) => p.slice(root.length).replace(/^[\\/]/, "");
  const results = useMemo(() => {
    const q = query.trim().toLowerCase().replace(/\\/g, "/");
    const list = (files ?? []).map((p) => ({ p, s: q ? score(rel(p).replace(/\\/g, "/"), q) : rel(p).length }));
    return list.filter((r) => r.s !== null).sort((a, b) => a.s! - b.s!).slice(0, 60).map((r) => r.p);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [files, query]);

  const choose = (p: string | undefined) => {
    if (!p) return;
    onOpen(p);
    onClose();
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "Escape") onClose();
    else if (e.key === "ArrowDown") {
      e.preventDefault();
      setSelected((s) => Math.min(s + 1, results.length - 1));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setSelected((s) => Math.max(s - 1, 0));
    } else if (e.key === "Enter" && !e.nativeEvent.isComposing) choose(results[selected]);
  };

  return (
    <div className="palette-backdrop" onMouseDown={onClose}>
      <div className="palette" role="dialog" aria-label="파일 찾기" onMouseDown={(e) => e.stopPropagation()}>
        <label className="palette-input">
          <Search size={15} aria-hidden="true" />
          <input
            ref={input}
            value={query}
            placeholder="파일 이름으로 찾기"
            aria-label="파일 이름으로 찾기"
            onChange={(e) => {
              setQuery(e.target.value);
              setSelected(0);
            }}
            onKeyDown={onKeyDown}
          />
        </label>
        <div className="palette-list" role="listbox">
          {files === null && <div className="palette-empty">파일 목록을 읽는 중…</div>}
          {files !== null && results.length === 0 && <div className="palette-empty">맞는 파일이 없어요</div>}
          {results.map((p, i) => (
            <button
              type="button"
              key={p}
              role="option"
              aria-selected={i === selected}
              className={"palette-item" + (i === selected ? " selected" : "")}
              onMouseEnter={() => setSelected(i)}
              onClick={() => choose(p)}
            >
              <FileIcon name={baseName(p)} />
              <span className="palette-name">{baseName(p)}</span>
              <span className="palette-path">{rel(p).slice(0, -baseName(p).length).replace(/[\\/]$/, "")}</span>
            </button>
          ))}
        </div>
      </div>
    </div>
  );
}
