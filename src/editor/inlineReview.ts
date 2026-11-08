// Agent changes shown right in the code editor, as Cursor does: added lines tinted, removed lines
// shown above where they were, and Accept / Revert on every block. The file is compared with the
// baseline its task recorded (the text before the agent touched it, minus blocks already accepted).
import { monaco } from "./monaco";
import { diffLines, splice, splitLines, type Hunk } from "../agents/hunks";
import type { AgentSession, Change } from "../agents/session";
import { onSettingChange, setting } from "./settings";

type Editor = monaco.editor.IStandaloneCodeEditor;

const samePath = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();

export class InlineReview {
  private sessions: AgentSession[] = [];
  private offSessions: (() => void)[] = [];
  private decorations: monaco.editor.IEditorDecorationsCollection;
  private zones: string[] = [];
  private widgets: monaco.editor.IContentWidget[] = [];
  private bar: monaco.editor.IOverlayWidget | null = null;
  private timer: number | undefined;
  private subs: monaco.IDisposable[];
  private offSetting: () => void;

  /** `save` writes the editor's file to disk, so the agent and the review see the edit. */
  constructor(private readonly editor: Editor, private readonly save: () => Promise<void> | void) {
    this.decorations = editor.createDecorationsCollection();
    this.subs = [
      editor.onDidChangeModel(() => this.refresh()),
      editor.onDidChangeModelContent(() => this.schedule()),
      editor.onDidChangeConfiguration(() => this.schedule()),
    ];
    this.offSetting = onSettingChange(() => this.schedule(), "pado.review.inlineInEditor");
  }

  /** The tasks whose changes to look for. */
  setSessions(sessions: AgentSession[]) {
    this.offSessions.forEach((off) => off());
    this.sessions = sessions;
    this.offSessions = sessions.map((s) => s.subscribe(() => this.schedule()));
    this.refresh();
  }

  dispose() {
    window.clearTimeout(this.timer);
    this.offSessions.forEach((off) => off());
    this.subs.forEach((s) => s.dispose());
    this.offSetting();
    this.clear();
  }

  private schedule() {
    window.clearTimeout(this.timer);
    this.timer = window.setTimeout(() => this.refresh(), 150);
  }

  /** The pending change for the open file, from whichever task made it. */
  private find(): { session: AgentSession; change: Change } | null {
    const model = this.editor.getModel();
    if (!model || model.uri.scheme !== "file") return null;
    const path = model.uri.fsPath;
    for (const session of this.sessions) {
      const change = session.state.changes.find((c) => c.status === "pending" && c.baseline !== undefined && samePath(c.path, path));
      if (change) return { session, change };
    }
    return null;
  }

  private clear() {
    this.decorations.clear();
    if (this.zones.length) this.editor.changeViewZones((z) => this.zones.forEach((id) => z.removeZone(id)));
    this.zones = [];
    this.widgets.forEach((w) => this.editor.removeContentWidget(w));
    this.widgets = [];
    if (this.bar) this.editor.removeOverlayWidget(this.bar);
    this.bar = null;
  }

  private refresh() {
    this.clear();
    if (!setting("pado.review.inlineInEditor", true)) return;
    const found = this.find();
    const model = this.editor.getModel();
    if (!found || !model) return;
    const { session, change } = found;
    const before = splitLines(change.baseline ?? "");
    // A file the agent created has no lines before it, not one empty line.
    if (change.baseline === null || change.baseline === "") before.length = 0;
    const after = model.getLinesContent();
    const hunks = diffLines(before, after);
    if (!hunks.length) return;

    const font = this.editor.getOption(monaco.editor.EditorOption.fontInfo);
    const lineHeight = this.editor.getOption(monaco.editor.EditorOption.lineHeight);
    const decorations: monaco.editor.IModelDeltaDecoration[] = [];

    this.editor.changeViewZones((z) => {
      hunks.forEach((h, i) => {
        if (h.modifiedEndLineNumber)
          decorations.push({
            range: new monaco.Range(h.modifiedStartLineNumber, 1, h.modifiedEndLineNumber, 1),
            options: { isWholeLine: true, className: "inline-add-line", linesDecorationsClassName: "inline-add-gutter" },
          });
        // Removed lines sit, read-only, just above where they used to be.
        if (h.originalEndLineNumber) {
          const removed = before.slice(h.originalStartLineNumber - 1, h.originalEndLineNumber);
          const dom = document.createElement("div");
          dom.className = "inline-del-zone";
          Object.assign(dom.style, { fontFamily: font.fontFamily, fontSize: `${font.fontSize}px`, lineHeight: `${lineHeight}px` });
          for (const text of removed) {
            const line = document.createElement("div");
            line.textContent = text || " ";
            dom.appendChild(line);
          }
          const afterLine = h.modifiedEndLineNumber ? h.modifiedStartLineNumber - 1 : h.modifiedStartLineNumber;
          this.zones.push(z.addZone({ afterLineNumber: afterLine, heightInLines: removed.length, domNode: dom }));
        }
        this.widgets.push(this.blockButtons(h, i, before, session, change));
      });
    });
    this.decorations.set(decorations);
    this.widgets.forEach((w) => this.editor.addContentWidget(w));
    this.bar = this.fileBar(hunks.length, before, session, change);
    this.editor.addOverlayWidget(this.bar);
  }

  private button(label: string, title: string, kind: string, run: () => void) {
    const b = document.createElement("button");
    b.type = "button";
    b.textContent = label;
    b.title = title;
    b.className = kind;
    b.onmousedown = (e) => e.stopPropagation();
    b.onclick = (e) => {
      e.stopPropagation();
      run();
    };
    return b;
  }

  private blockButtons(h: Hunk, i: number, before: string[], session: AgentSession, change: Change): monaco.editor.IContentWidget {
    const node = document.createElement("div");
    node.className = "hunk-actions";
    node.append(
      this.button("되돌리기", "이 부분만 에이전트가 바꾸기 전으로 되돌려요", "revert", () => this.revert(h, before, session, change)),
      this.button("수락", "이 부분만 그대로 둬요", "accept", () => this.accept(h, before, session, change)),
    );
    const line = Math.max(1, h.modifiedEndLineNumber ? h.modifiedStartLineNumber : h.modifiedStartLineNumber || 1);
    const editor = this.editor;
    return {
      getId: () => `pado.inline.${i}`,
      getDomNode: () => node,
      getPosition: () => ({
        position: { lineNumber: line, column: editor.getModel()?.getLineMaxColumn(line) ?? 1 },
        preference: [monaco.editor.ContentWidgetPositionPreference.EXACT],
      }),
    };
  }

  /** The bar at the top right: how many blocks, and the whole file at once. */
  private fileBar(count: number, before: string[], session: AgentSession, change: Change): monaco.editor.IOverlayWidget {
    const node = document.createElement("div");
    node.className = "inline-review-bar";
    const label = document.createElement("span");
    label.textContent = `${session.label}가 바꾼 곳 ${count}개`;
    node.append(
      label,
      this.button("모두 되돌리기", "이 파일을 에이전트가 바꾸기 전으로 되돌려요", "revert", () => this.revertAll(before, session, change)),
      this.button("모두 수락", "이 파일의 변경을 모두 그대로 둬요", "accept", () => session.acceptChange(change.path)),
    );
    return {
      getId: () => "pado.inline.bar",
      getDomNode: () => node,
      getPosition: () => ({ preference: monaco.editor.OverlayWidgetPositionPreference.TOP_RIGHT_CORNER }),
    };
  }

  /** Puts one block back as it was, as an ordinary (undoable) edit, then saves. */
  private revert(h: Hunk, before: string[], session: AgentSession, change: Change) {
    const model = this.editor.getModel();
    if (!model) return;
    const eol = model.getEOL();
    const lines = h.originalEndLineNumber ? before.slice(h.originalStartLineNumber - 1, h.originalEndLineNumber) : [];
    const last = model.getLineCount();
    let range: monaco.Range;
    let text: string;
    if (h.modifiedEndLineNumber) {
      const s = h.modifiedStartLineNumber, e = h.modifiedEndLineNumber;
      if (lines.length) {
        range = new monaco.Range(s, 1, e, model.getLineMaxColumn(e));
        text = lines.join(eol);
      } else if (e < last) {
        // Remove the added lines together with their line breaks.
        range = new monaco.Range(s, 1, e + 1, 1);
        text = "";
      } else if (s > 1) {
        range = new monaco.Range(s - 1, model.getLineMaxColumn(s - 1), e, model.getLineMaxColumn(e));
        text = "";
      } else {
        range = model.getFullModelRange();
        text = "";
      }
    } else {
      const s = h.modifiedStartLineNumber;
      if (s === 0) {
        range = new monaco.Range(1, 1, 1, 1);
        text = lines.join(eol) + eol;
      } else {
        const col = model.getLineMaxColumn(s);
        range = new monaco.Range(s, col, s, col);
        text = eol + lines.join(eol);
      }
    }
    this.editor.executeEdits("pado.review", [{ range, text, forceMoveMarkers: true }]);
    this.afterEdit(session, change);
  }

  private revertAll(before: string[], session: AgentSession, change: Change) {
    // A file the agent created goes away entirely.
    if (change.baseline === null) return void session.revertChange(change.path);
    const model = this.editor.getModel();
    if (!model) return;
    this.editor.executeEdits("pado.review", [{ range: model.getFullModelRange(), text: before.join(model.getEOL()) }]);
    this.afterEdit(session, change);
  }

  private async afterEdit(session: AgentSession, change: Change) {
    await this.save();
    const model = this.editor.getModel();
    if (model) session.noteText(change.path, model.getValue());
  }

  /** Keeps one block: it moves into the baseline, so it stops showing as a change. */
  private accept(h: Hunk, before: string[], session: AgentSession, change: Change) {
    const model = this.editor.getModel();
    if (!model) return;
    const eol = model.getEOL();
    const after = model.getLinesContent();
    const baseline = splice(before, h.originalStartLineNumber, h.originalEndLineNumber, after, h.modifiedStartLineNumber, h.modifiedEndLineNumber);
    session.acceptHunk(change.path, baseline.join(eol), after.join(eol));
  }
}
