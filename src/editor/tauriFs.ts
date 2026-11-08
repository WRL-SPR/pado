// Serves file:// URIs from the real disk (through Rust), so editor models, saves and
// cross-file navigation from language servers all see the same files the agents edit.
import {
  FileChangeType,
  FileSystemProviderCapabilities,
  FileSystemProviderError,
  FileSystemProviderErrorCode,
  FileType,
  type IFileChange,
  type IFileSystemProviderWithFileReadWriteCapability,
  type IStat,
} from "@codingame/monaco-vscode-files-service-override";
import { Emitter, Event } from "@codingame/monaco-vscode-api/vscode/vs/base/common/event";
import type { URI } from "@codingame/monaco-vscode-api/vscode/vs/base/common/uri";
import { fs } from "../lib/ipc";

function toError(e: unknown): Error {
  const msg = String(e);
  const code = msg.startsWith("ENOENT")
    ? FileSystemProviderErrorCode.FileNotFound
    : FileSystemProviderErrorCode.Unknown;
  return FileSystemProviderError.create(msg, code);
}

export class TauriFileSystemProvider implements IFileSystemProviderWithFileReadWriteCapability {
  readonly capabilities = FileSystemProviderCapabilities.FileReadWrite;
  readonly onDidChangeCapabilities = Event.None;
  private readonly changes = new Emitter<readonly IFileChange[]>();
  readonly onDidChangeFile = this.changes.event;

  /** Tells open models that these files changed on disk (they reload unless dirty). */
  notifyChanged(resources: URI[]) {
    this.changes.fire(resources.map((resource) => ({ type: FileChangeType.UPDATED, resource })));
  }

  watch() {
    return { dispose() {} };
  }

  async stat(uri: URI): Promise<IStat> {
    try {
      const s = await fs.stat(uri.fsPath);
      return {
        type: s.is_dir ? FileType.Directory : FileType.File,
        size: s.size,
        mtime: s.mtime,
        ctime: s.ctime,
      };
    } catch (e) {
      throw toError(e);
    }
  }

  async readdir(uri: URI): Promise<[string, FileType][]> {
    try {
      const entries = await fs.readDir(uri.fsPath);
      return entries.map((e) => [e.name, e.is_dir ? FileType.Directory : FileType.File]);
    } catch (e) {
      throw toError(e);
    }
  }

  async readFile(uri: URI): Promise<Uint8Array> {
    try {
      return await fs.readFile(uri.fsPath);
    } catch (e) {
      throw toError(e);
    }
  }

  async writeFile(uri: URI, content: Uint8Array): Promise<void> {
    try {
      await fs.writeFile(uri.fsPath, content);
    } catch (e) {
      throw toError(e);
    }
    this.notifyChanged([uri]);
  }

  async mkdir(): Promise<void> {
    throw FileSystemProviderError.create("지원하지 않는 작업입니다.", FileSystemProviderErrorCode.NoPermissions);
  }

  async delete(): Promise<void> {
    throw FileSystemProviderError.create("지원하지 않는 작업입니다.", FileSystemProviderErrorCode.NoPermissions);
  }

  async rename(): Promise<void> {
    throw FileSystemProviderError.create("지원하지 않는 작업입니다.", FileSystemProviderErrorCode.NoPermissions);
  }
}

export const tauriFs = new TauriFileSystemProvider();
