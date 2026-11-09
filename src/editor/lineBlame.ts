// Who last changed the line under the cursor, faint at the end of that line, as Zed and GitLens
// do. Hovering it shows the whole commit. Commits an agent helped write say so
// (src-tauri/src/blame.rs reads their Co-Authored-By trailers).
import { monaco } from "./monaco";
import { blame, type BlameCommit } from "../lib/ipc";
import { onSettingChange, setting } from "./settings";

type Editor = monaco.editor.IStandaloneCodeEditor;
type Result = Awaited<ReturnType<typeof blame.get>>;

/** "방금", "5분 전", "3일 전", "2년 전". */
export function ago(seconds: number, now = Date.now() / 1000) {
  const s = Math.max(0, now - seconds);
  const steps: [number, string][] = [[60 * 60 * 24 * 365, "년"], [60 * 60 * 24 * 30, "개월"], [60 * 60 * 24 * 7, "주"], [60 * 60 * 24, "일"], [60 * 60, "시간"], [60, "분"]];
  for (const [size, unit] of steps) if (s >= size) return `${Math.floor(s / size)}${unit} 전`;
  return "방금";
}

function note(c: BlameCommit | null) {
  if (!c) return "아직 커밋 안 함";
  return `${c.agent ? `${c.agent}와 함께 · ` : ""}${c.author}, ${ago(c.time)} · ${c.summary}`;
}

function hover(c: BlameCommit | null): monaco.IMarkdownString {
  if (!c) return { value: "이 줄은 아직 커밋하지 않았어요." };
  const when = new Date(c.time * 1000).toLocaleString("ko-KR");
  const text = (s: string) => s.replace(/[\\`*_{}[\]()#+\-.!<>|]/g, "\\$&");
  const agent = c.agent ? `\n\n${text(c.agent)}가 함께 쓴 커밋이에요.` : "";
  return { value: `**${text(c.author)}** · ${when}\n\n${text(c.summary)}\n\n\`${c.sha.slice(0, 8)}\`${agent}` };
}

export class LineBlame {
  private decorations: monaco.editor.IEditorDecorationsCollection;
  private result: Result | null = null;
  private timer: number | undefined;
  /** Each fetch's number; an older answer arriving late is dropped. */
  private seq = 0;
  private subs: monaco.IDisposable[];
  private offSetting: () => void;

  constructor(private readonly editor: Editor) {
    this.decorations = editor.createDecorationsCollection();
    this.subs = [
      editor.onDidChangeModel(() => this.fetch(0)),
      editor.onDidChangeModelContent(() => this.fetch(500)),
      editor.onDidChangeCursorPosition(() => this.show()),
    ];
    this.offSetting = onSettingChange(() => this.fetch(0), "pado.editor.lineBlame");
  }

  dispose() {
    window.clearTimeout(this.timer);
    this.subs.forEach((s) => s.dispose());
    this.offSetting();
    this.decorations.clear();
  }

  private fetch(delay: number) {
    window.clearTimeout(this.timer);
    this.result = null;
    this.show();
    const model = this.editor.getModel();
    if (!model || model.uri.scheme !== "file" || !setting("pado.editor.lineBlame", true)) return;
    const seq = ++this.seq;
    this.timer = window.setTimeout(() => {
      blame.get(model.uri.fsPath, model.getValue()).then(
        (r) => {
          if (seq !== this.seq || this.editor.getModel() !== model) return;
          this.result = r;
          this.show();
        },
        () => {},
      );
    }, delay);
  }

  private show() {
    const model = this.editor.getModel();
    const pos = this.editor.getPosition();
    const at = pos && this.result?.lines[pos.lineNumber - 1];
    if (!model || !pos || at === undefined || at === null || !this.result) return this.decorations.clear();
    const commit = this.result.commits[at] ?? null;
    const end = model.getLineMaxColumn(pos.lineNumber);
    this.decorations.set([{
      range: new monaco.Range(pos.lineNumber, end, pos.lineNumber, end),
      options: {
        // An empty range at the line's end; Monaco draws it only with showIfCollapsed.
        showIfCollapsed: true,
        after: { content: `    ${note(commit)}`, inlineClassName: commit?.agent ? "line-blame agent" : "line-blame" },
        hoverMessage: hover(commit),
      },
    }]);
  }
}
