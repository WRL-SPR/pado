// Blast radius of an agent's change: which functions the changed lines fall in, and who calls
// them. The language servers Pado already runs know this exactly (call hierarchy, or references
// where a server has no call hierarchy), so no extra index is needed.
import * as vscode from "vscode";
import { ensureLanguage } from "../lsp/manager";
import { diffLines, splitLines } from "./hunks";

export interface Caller {
  name: string;
  path: string;
  /** 1-based. */
  line: number;
}

export interface ChangedSymbol {
  name: string;
  kind: string;
  line: number;
  callers: Caller[];
}

const CALLABLE = new Set([
  vscode.SymbolKind.Function, vscode.SymbolKind.Method, vscode.SymbolKind.Constructor,
  vscode.SymbolKind.Class, vscode.SymbolKind.Interface, vscode.SymbolKind.Enum,
]);

const KIND: Partial<Record<vscode.SymbolKind, string>> = {
  [vscode.SymbolKind.Function]: "함수", [vscode.SymbolKind.Method]: "메서드", [vscode.SymbolKind.Constructor]: "생성자",
  [vscode.SymbolKind.Class]: "클래스", [vscode.SymbolKind.Interface]: "인터페이스", [vscode.SymbolKind.Enum]: "열거형",
};

/** The innermost callable symbols whose body overlaps one of the changed line ranges (0-based, inclusive). */
function touched(symbols: vscode.DocumentSymbol[], ranges: [number, number][]): vscode.DocumentSymbol[] {
  const out: vscode.DocumentSymbol[] = [];
  const overlaps = (s: vscode.DocumentSymbol) => ranges.some(([a, b]) => s.range.start.line <= b && s.range.end.line >= a);
  // True when something inside was taken: a changed method counts, not the class around it.
  const visit = (s: vscode.DocumentSymbol): boolean => {
    if (!overlaps(s)) return false;
    let inner = false;
    for (const c of s.children) inner = visit(c) || inner;
    if (inner || !CALLABLE.has(s.kind)) return inner;
    out.push(s);
    return true;
  };
  symbols.forEach(visit);
  return out;
}

async function callersOf(uri: vscode.Uri, at: vscode.Position): Promise<Caller[]> {
  const items = await vscode.commands
    .executeCommand<vscode.CallHierarchyItem[]>("vscode.prepareCallHierarchy", uri, at)
    .then((r) => r ?? [], () => []);
  if (items.length) {
    const incoming = await vscode.commands
      .executeCommand<vscode.CallHierarchyIncomingCall[]>("vscode.provideIncomingCalls", items[0])
      .then((r) => r ?? [], () => []);
    return incoming.map((c) => ({ name: c.from.name, path: c.from.uri.fsPath, line: c.from.selectionRange.start.line + 1 }));
  }
  // No call hierarchy from this server: every reference other than the declaration itself.
  const refs = await vscode.commands
    .executeCommand<vscode.Location[]>("vscode.executeReferenceProvider", uri, at)
    .then((r) => r ?? [], () => []);
  return refs
    .filter((r) => !(r.uri.toString() === uri.toString() && r.range.contains(at)))
    .map((r) => ({ name: "", path: r.uri.fsPath, line: r.range.start.line + 1 }));
}

/**
 * The changed callables in a file and their callers. `before` is the text before the change
 * (null for a new file, where nothing can call into it yet).
 */
export async function impactOf(path: string, before: string | null, after: string): Promise<ChangedSymbol[]> {
  if (before === null) return [];
  const ranges: [number, number][] = diffLines(splitLines(before), splitLines(after))
    .filter((h) => h.modifiedEndLineNumber)
    .map((h) => [h.modifiedStartLineNumber - 1, h.modifiedEndLineNumber - 1]);
  if (!ranges.length) return [];
  const uri = vscode.Uri.file(path);
  const doc = await vscode.workspace.openTextDocument(uri);
  ensureLanguage(doc.languageId);
  // A server that is still starting answers with nothing; give it a moment.
  let symbols: vscode.DocumentSymbol[] = [];
  for (let i = 0; i < 6 && !symbols.length; i++) {
    symbols = await vscode.commands
      .executeCommand<vscode.DocumentSymbol[]>("vscode.executeDocumentSymbolProvider", uri)
      .then((r) => (r ?? []).filter((s): s is vscode.DocumentSymbol => "children" in s), () => []);
    if (!symbols.length) await new Promise((r) => setTimeout(r, 1500));
  }
  const out: ChangedSymbol[] = [];
  for (const s of touched(symbols, ranges)) {
    const callers = await callersOf(uri, s.selectionRange.start);
    out.push({ name: s.name, kind: KIND[s.kind] ?? "", line: s.selectionRange.start.line + 1, callers });
  }
  return out;
}
