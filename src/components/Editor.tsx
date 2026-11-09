import { useEffect, useRef } from "react";
import { monaco } from "../editor/monaco";
import { InlineReview } from "../editor/inlineReview";
import { LineBlame } from "../editor/lineBlame";
import type { AgentSession } from "../agents/session";
import { PadoMark } from "./PadoMark";

let current: monaco.editor.IStandaloneCodeEditor | null = null;

/** The one editor instance, for code outside React (e.g. opening a definition in another file). */
export function getEditor() {
  return current;
}

export interface CursorPosition {
  line: number;
  column: number;
}

/** One Monaco instance; each open file is its own model, swapped in when its tab is active. */
export function Editor({ model, onSave, onCursor, hasFolder, sessions }: {
  model: monaco.editor.ITextModel | null;
  onSave: () => Promise<void> | void;
  onCursor: (pos: CursorPosition | null) => void;
  hasFolder: boolean;
  /** Agent sessions whose pending changes show inline in the open file. */
  sessions: AgentSession[];
}) {
  const review = useRef<InlineReview | null>(null);
  const host = useRef<HTMLDivElement>(null);
  const editor = useRef<monaco.editor.IStandaloneCodeEditor | null>(null);
  const saveRef = useRef(onSave);
  saveRef.current = onSave;
  const cursorRef = useRef(onCursor);
  cursorRef.current = onCursor;

  useEffect(() => {
    // Font, theme and the rest come from the VSCode user configuration in ../editor/monaco.
    const ed = monaco.editor.create(host.current!, { automaticLayout: true, model: null });
    ed.addCommand(monaco.KeyMod.CtrlCmd | monaco.KeyCode.KeyS, () => saveRef.current());
    const sub = ed.onDidChangeCursorPosition((e) =>
      cursorRef.current({ line: e.position.lineNumber, column: e.position.column }),
    );
    editor.current = ed;
    current = ed;
    review.current = new InlineReview(ed, () => saveRef.current());
    const blame = new LineBlame(ed);
    return () => {
      blame.dispose();
      review.current?.dispose();
      review.current = null;
      sub.dispose();
      current = null;
      ed.dispose();
    };
  }, []);

  useEffect(() => review.current?.setSessions(sessions), [sessions]);

  useEffect(() => {
    if (editor.current?.getModel() !== model) editor.current?.setModel(model);
    if (model) {
      editor.current?.focus();
      const p = editor.current?.getPosition();
      cursorRef.current(p ? { line: p.lineNumber, column: p.column } : null);
    } else cursorRef.current(null);
  }, [model]);

  return (
    <div className="editor-wrap">
      <div ref={host} className="editor-host" />
      {!model && (
        <div className="editor-empty">
          <div className="editor-empty-mark"><PadoMark size={72} /></div>
          <p className="editor-empty-title">{hasFolder ? "파일을 열거나, 에이전트에게 맡겨 보세요" : "폴더를 열어 시작하세요"}</p>
          <dl className="shortcuts">
            <dt>파일 찾기</dt><dd><kbd>Ctrl</kbd><kbd>P</kbd></dd>
            <dt>저장</dt><dd><kbd>Ctrl</kbd><kbd>S</kbd></dd>
            <dt>정의로 이동</dt><dd><kbd>F12</kbd></dd>
            <dt>이름 바꾸기</dt><dd><kbd>F2</kbd></dd>
            <dt>터미널</dt><dd><kbd>Ctrl</kbd><kbd>`</kbd></dd>
          </dl>
        </div>
      )}
    </div>
  );
}
