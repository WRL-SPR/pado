import { useEffect, useState } from "react";
import { ChevronDown, ChevronRight } from "lucide-react";
import { fs, type DirEntry } from "../lib/ipc";
import { FileIcon } from "./FileIcon";

export const HIDDEN_DIRS = new Set([".git", "node_modules", "target", "dist", ".venv", "__pycache__"]);

function Node({ entry, depth, onOpen, activePath, refreshKey }: {
  entry: DirEntry;
  depth: number;
  onOpen: (path: string) => void;
  activePath: string | null;
  refreshKey: number;
}) {
  const [open, setOpen] = useState(false);
  const [children, setChildren] = useState<DirEntry[] | null>(null);

  // A refresh re-reads folders that are open and keeps them open.
  useEffect(() => {
    if (open && entry.is_dir) fs.readDir(entry.path).then(setChildren, () => setChildren([]));
  }, [refreshKey]);

  const toggle = async () => {
    if (!entry.is_dir) return onOpen(entry.path);
    // Read again on every open: refreshes only reach folders that are open, and files appear meanwhile.
    if (!open) setChildren(await fs.readDir(entry.path).catch(() => []));
    setOpen(!open);
  };

  return (
    <>
      <button
        type="button"
        className={"tree-row" + (activePath === entry.path ? " active" : "")}
        style={{ paddingLeft: 8 + depth * 14 }}
        onClick={toggle}
        title={entry.path}
        aria-expanded={entry.is_dir ? open : undefined}
      >
        {entry.is_dir ? (
          <span className="tree-chevron">{open ? <ChevronDown size={13} /> : <ChevronRight size={13} />}</span>
        ) : (
          <FileIcon name={entry.name} />
        )}
        <span className="tree-name">{entry.name}</span>
      </button>
      {open &&
        children
          ?.filter((c) => !(c.is_dir && HIDDEN_DIRS.has(c.name)))
          .map((c) => <Node key={c.path} entry={c} depth={depth + 1} onOpen={onOpen} activePath={activePath} refreshKey={refreshKey} />)}
    </>
  );
}

export function FileTree({ root, onOpen, activePath, refreshKey }: {
  root: string;
  onOpen: (path: string) => void;
  activePath: string | null;
  refreshKey: number;
}) {
  const [entries, setEntries] = useState<DirEntry[] | null>(null);

  useEffect(() => {
    fs.readDir(root).then(setEntries).catch(() => setEntries([]));
  }, [root, refreshKey]);

  if (entries?.length === 0) return <div className="tree-empty">빈 폴더예요.</div>;

  return (
    <div className="tree">
      {(entries ?? [])
        .filter((e) => !(e.is_dir && HIDDEN_DIRS.has(e.name)))
        .map((e) => (
          <Node key={e.path} entry={e} depth={0} onOpen={onOpen} activePath={activePath} refreshKey={refreshKey} />
        ))}
    </div>
  );
}
