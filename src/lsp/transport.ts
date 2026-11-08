// JSON-RPC reader/writer over Tauri IPC: Rust owns the server's stdio and LSP framing,
// so only whole JSON messages cross the bridge.
import {
  AbstractMessageReader,
  AbstractMessageWriter,
  type DataCallback,
  type Message,
  type MessageTransports,
} from "vscode-languageclient/browser";
import { lsp } from "../lib/ipc";

type Handler = (message: string) => void;
const handlers = new Map<string, Handler>();
const exitHandlers = new Map<string, (stderr: string) => void>();

lsp.onMessage((id, message) => handlers.get(id)?.(message));
lsp.onExit((id, stderr) => exitHandlers.get(id)?.(stderr));

class TauriReader extends AbstractMessageReader {
  private callback: DataCallback | null = null;
  private queue: Message[] = [];

  constructor(id: string) {
    super();
    handlers.set(id, (raw) => {
      let msg: Message;
      try {
        msg = JSON.parse(raw);
      } catch (e) {
        return this.fireError(e);
      }
      if (this.callback) this.callback(msg);
      else this.queue.push(msg);
    });
    exitHandlers.set(id, () => this.fireClose());
  }

  listen(callback: DataCallback) {
    this.callback = callback;
    this.queue.splice(0).forEach(callback);
    return { dispose: () => (this.callback = null) };
  }
}

class TauriWriter extends AbstractMessageWriter {
  constructor(private readonly id: string) {
    super();
  }

  async write(msg: Message) {
    try {
      await lsp.send(this.id, JSON.stringify(msg));
    } catch (e) {
      this.fireError(e, msg, 1);
    }
  }

  end() {}
}

export function createTransports(id: string): MessageTransports {
  return { reader: new TauriReader(id), writer: new TauriWriter(id) };
}

export function onServerExit(id: string, cb: (stderr: string) => void) {
  const prev = exitHandlers.get(id);
  exitHandlers.set(id, (stderr) => {
    prev?.(stderr);
    cb(stderr);
  });
}

export function releaseTransports(id: string) {
  handlers.delete(id);
  exitHandlers.delete(id);
}
