import { useEffect, useMemo, useState } from "react";
import * as vscode from "vscode";
import { FileJson, RotateCcw, Search } from "lucide-react";
import { configurationRegistry } from "@codingame/monaco-vscode-configuration-service-override";
import { onSettingChange, setSetting, settingsFile } from "../editor/settings";

/** What Pado shows without a search: its own options first, then the editor options people change most. */
const SECTIONS: { title: string; keys: string[] }[] = [
  { title: "에이전트·작업", keys: ["pado.task.defaultMode", "pado.task.separateCopy", "pado.codemap.enabled"] },
  { title: "변경 검토", keys: ["pado.review.showImpact", "pado.review.inlineInEditor"] },
  { title: "모양", keys: ["workbench.colorTheme", "pado.appearance.colorLogos", "editor.fontFamily", "editor.fontSize", "editor.lineHeight", "editor.minimap.enabled"] },
  {
    title: "편집기",
    keys: [
      "editor.tabSize", "editor.insertSpaces", "editor.wordWrap", "editor.lineNumbers", "editor.renderWhitespace",
      "editor.formatOnSave", "editor.formatOnPaste", "editor.bracketPairColorization.enabled", "editor.inlayHints.enabled",
      "editor.cursorBlinking", "editor.smoothScrolling", "editor.stickyScroll.enabled", "pado.editor.lineBlame",
    ],
  },
];

type Schema = {
  type?: string | string[];
  enum?: unknown[];
  enumDescriptions?: string[];
  markdownEnumDescriptions?: string[];
  enumItemLabels?: string[];
  description?: string;
  markdownDescription?: string;
  minimum?: number;
  maximum?: number;
  items?: { type?: string };
  deprecationMessage?: string;
  markdownDeprecationMessage?: string;
};

/** "editor.minimap.enabled" → "Minimap: Enabled", as VS Code titles its settings. */
function title(key: string) {
  const parts = key.split(".");
  const words = (s: string) => s.replace(/([a-z])([A-Z])/g, "$1 $2").replace(/^./, (c) => c.toUpperCase());
  const last = words(parts[parts.length - 1]);
  return parts.length > 2 ? `${words(parts[parts.length - 2])}: ${last}` : last;
}

const plain = (md?: string) => (md ?? "").replace(/`#?([^`]+)#?`/g, "$1").replace(/\[([^\]]+)\]\([^)]*\)/g, "$1");

function Control({ id, schema, value }: { id: string; schema: Schema; value: unknown }) {
  const type = Array.isArray(schema.type) ? schema.type[0] : schema.type;
  const [draft, setDraft] = useState(String(value ?? ""));
  useEffect(() => setDraft(Array.isArray(value) ? value.join("\n") : String(value ?? "")), [value]);
  // Leaving a field without changing it must not write the default into settings.json.
  const save = (v: unknown) => {
    if (JSON.stringify(v) !== JSON.stringify(value)) void setSetting(id, v);
  };

  if (schema.enum) {
    const labels = schema.enumItemLabels ?? schema.enum.map(String);
    const descs = schema.enumDescriptions ?? schema.markdownEnumDescriptions?.map(plain);
    return (
      <select id={id} value={String(value)} onChange={(e) => save(schema.enum!.find((x) => String(x) === e.target.value))}>
        {schema.enum.map((x, i) => (
          <option key={String(x)} value={String(x)} title={descs?.[i]}>{descs?.[i] && id.startsWith("pado.") ? descs[i] : labels[i]}</option>
        ))}
      </select>
    );
  }
  if (type === "boolean")
    return <input id={id} type="checkbox" checked={!!value} onChange={(e) => save(e.target.checked)} />;
  if (type === "number" || type === "integer")
    return (
      <input
        id={id}
        type="number"
        value={draft}
        min={schema.minimum}
        max={schema.maximum}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={() => draft !== "" && save(type === "integer" ? Math.round(Number(draft)) : Number(draft))}
      />
    );
  if (type === "string")
    return <input id={id} type="text" value={draft} spellCheck={false} onChange={(e) => setDraft(e.target.value)} onBlur={() => save(draft)} onKeyDown={(e) => e.key === "Enter" && save(draft)} />;
  if (type === "array" && schema.items?.type === "string")
    return (
      <textarea
        id={id}
        rows={3}
        value={draft}
        spellCheck={false}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={() => save(draft.split(/\r?\n/).map((l) => l.trim()).filter(Boolean))}
      />
    );
  return <span className="muted small">settings.json에서 바꿀 수 있어요</span>;
}

function Row({ id, schema }: { id: string; schema: Schema }) {
  const config = vscode.workspace.getConfiguration();
  const value = config.get(id);
  const changed = config.inspect(id)?.globalValue !== undefined;
  const description = schema.description ?? plain(schema.markdownDescription);
  return (
    <div className={"setting-row" + (changed ? " changed" : "")}>
      <div className="setting-text">
        <label htmlFor={id} className="setting-title">
          {title(id)}
          {changed && <span className="setting-badge">변경됨</span>}
        </label>
        {description && <p className="setting-desc">{description}</p>}
        <code className="setting-key">{id}</code>
      </div>
      <div className="setting-control">
        <Control id={id} schema={schema} value={value} />
        {changed && (
          <button type="button" className="icon-button" title="기본값으로" aria-label={`${id} 기본값으로`} onClick={() => void setSetting(id, undefined)}>
            <RotateCcw size={13} />
          </button>
        )}
      </div>
    </div>
  );
}

/** The settings page: Pado's and the editor's options, searchable across every VS Code setting. */
export function SettingsView({ onOpenFile }: { onOpenFile: (path: string) => void }) {
  const [query, setQuery] = useState("");
  const [, tick] = useState(0);
  useEffect(() => onSettingChange(() => tick((n) => n + 1)), []);
  const all = configurationRegistry.getConfigurationProperties() as Record<string, Schema>;

  const found = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return null;
    return Object.entries(all)
      .filter(([, s]) => !s.deprecationMessage && !s.markdownDeprecationMessage)
      .filter(([id, s]) => id.toLowerCase().includes(q) || title(id).toLowerCase().includes(q) || (s.description ?? s.markdownDescription ?? "").toLowerCase().includes(q))
      .slice(0, 80);
  }, [query, all]);

  return (
    <div className="settings-view">
      <div className="settings-inner">
        <div className="settings-head">
          <h1>설정</h1>
          <span className="spacer" />
          <button type="button" className="secondary settings-file" onClick={async () => onOpenFile(await settingsFile())}>
            <FileJson size={13} aria-hidden="true" /> settings.json 열기
          </button>
        </div>
        <label className="settings-search">
          <Search size={14} aria-hidden="true" />
          <span className="sr-only">설정 검색</span>
          <input value={query} placeholder="설정 검색 (예: 글꼴, tab, 테마, wordWrap)" onChange={(e) => setQuery(e.target.value)} autoFocus />
        </label>

        {found ? (
          <section>
            <div className="task-group-label">검색 결과 {found.length}{found.length === 80 ? "+" : ""}</div>
            {found.length === 0 && <p className="muted">찾은 설정이 없어요.</p>}
            {found.map(([id, s]) => <Row key={id} id={id} schema={s} />)}
          </section>
        ) : (
          SECTIONS.map((sec) => (
            <section key={sec.title}>
              <h2>{sec.title}</h2>
              {sec.keys.filter((k) => all[k]).map((k) => <Row key={k} id={k} schema={all[k]} />)}
            </section>
          ))
        )}
        <p className="muted small settings-foot">
          바꾼 값만 settings.json에 저장돼요. 파일을 직접 고쳐도 바로 반영돼요.
        </p>
      </div>
    </div>
  );
}
