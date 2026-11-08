// The verification gate's look at what comes into Pado from outside (engine 2, step 4): MCP servers,
// VS Code extensions and agent CLIs, reported in the same form as everything else the gate checks.
// Text only; installing still goes through each thing's own path (and Pado's native dialogs).
import type { GateFinding } from "../lib/ipc";
import { packageOf } from "./market";

const f = (level: GateFinding["level"], rule: string, text: string): GateFinding => ({ level, rule, text });

export interface McpSpec {
  command?: string;
  args?: string[];
  url?: string;
  /** Names only; values never come here. */
  env?: string[];
  headers?: string[];
  secrets?: string[];
}

const SHELLS = /^(cmd|cmd\.exe|powershell|powershell\.exe|pwsh|pwsh\.exe|bash|sh)$/i;
const CHAINING = /&&|\|\||[|;&<>`]|\$\(/;

/** What running (or connecting to) an MCP server means. */
export function mcpFindings(s: McpSpec): GateFinding[] {
  const out: GateFinding[] = [];
  if (s.url) {
    let host = "";
    try {
      host = new URL(s.url).host;
    } catch {
      out.push(f("danger", "address", `주소가 올바르지 않아요: ${s.url}`));
    }
    if (host) out.push(f("info", "remote", `원격 서버예요: ${host}. 에이전트가 이 서버에 보내는 내용이 그 회사로 가요.`));
    if (s.url.startsWith("http://")) out.push(f("warn", "plain-http", "암호화되지 않은 http 주소예요 (이 컴퓨터 안에서만 허용해요)."));
  } else {
    const command = s.command ?? "";
    const args = s.args ?? [];
    const pkg = packageOf({ command, args });
    if (pkg) {
      const where = pkg.runtime === "npx" ? "npm" : "PyPI";
      out.push(
        pkg.version
          ? f("ok", "pinned", `${where} 패키지 ${pkg.name}의 버전 ${pkg.version}에 고정돼 있어요.`)
          : f("warn", "unpinned", `${where} 패키지 ${pkg.name}의 버전이 고정되지 않았어요. 실행할 때마다 그때의 최신 버전을 받아요.`),
      );
    } else if (SHELLS.test(command)) {
      out.push(f("warn", "shell", `셸(${command})로 명령을 실행해요: ${args.join(" ")}`));
    } else {
      out.push(f("info", "program", `이 컴퓨터의 프로그램을 실행해요: ${command}`));
    }
    if (args.some((a) => CHAINING.test(a))) out.push(f("warn", "chained", "인자에 명령을 잇거나 넘기는 기호(&&, |, ; 등)가 있어요."));
  }
  if (s.secrets?.length) out.push(f("ok", "secrets", `비밀값 ${s.secrets.join(", ")}은 Windows 자격 증명 관리자에 저장해요.`));
  return out;
}

/** Where to read what changed between two releases of a package. */
export function changelogUrl(runtime: "npx" | "uvx", name: string) {
  return runtime === "npx" ? `https://www.npmjs.com/package/${name}?activeTab=versions` : `https://pypi.org/project/${name}/#history`;
}

// ---------------------------------------------------------------------------- Extensions

/** What Open VSX says about an extension (the fields the checks use). */
export interface ExtensionInfo {
  id: string;
  verified?: boolean;
  license?: string;
  downloads: number;
  deprecated?: boolean;
  repository?: string;
  sha256?: string;
}

type Manifest = Record<string, any>;

/** The parts of a VS Code extension's package.json that decide what it can do. */
function powers(m: Manifest) {
  return {
    code: Boolean(m.main || m.browser),
    events: new Set<string>((m.activationEvents ?? []).map(String)),
    contributes: new Set(Object.keys(m.contributes ?? {})),
    dependencies: new Set<string>([...(m.extensionDependencies ?? []), ...(m.extensionPack ?? [])].map(String)),
  };
}

/**
 * An extension about to be installed (or updated, when `previous` is the installed one's
 * package.json): who publishes it, how widely it is used, and what it can do.
 */
export function extensionFindings(e: ExtensionInfo, manifest: Manifest, previous?: Manifest): GateFinding[] {
  const out: GateFinding[] = [];
  if (e.deprecated) out.push(f("warn", "deprecated", "더 이상 관리하지 않는다고 표시된 확장이에요."));
  out.push(
    e.verified
      ? f("ok", "publisher", `확인된 게시자(${e.id.split(".")[0]})예요.`)
      : f("warn", "publisher", `Open VSX가 확인하지 않은 게시자(${e.id.split(".")[0]})예요.`),
  );
  if (e.downloads < 1000) out.push(f("warn", "downloads", `내려받은 횟수가 적어요 (${e.downloads}회).`));
  out.push(e.license ? f("info", "license", `라이선스: ${e.license}`) : f("warn", "license", "라이선스가 적혀 있지 않아요."));
  out.push(e.sha256 ? f("ok", "checksum", "내려받은 파일을 게시된 SHA-256과 대조했어요.") : f("warn", "checksum", "게시된 체크섬이 없어 파일을 대조하지 못했어요."));

  const now = powers(manifest);
  if (now.code) out.push(f("info", "code", "코드를 실행하는 확장이에요 (Pado의 확장 실행 공간 안에서)."));
  else out.push(f("ok", "declarative", "코드 없이 테마·문법·스니펫만 더하는 확장이에요."));
  if (now.events.has("*")) out.push(f("warn", "always-on", "Pado가 켜질 때마다 늘 실행돼요 (activationEvents: *)."));
  if (now.dependencies.size) out.push(f("info", "bundled", `함께 설치되는 확장: ${[...now.dependencies].join(", ")}`));

  if (previous) {
    const was = powers(previous);
    if (now.code && !was.code) out.push(f("warn", "new-code", "이번 버전부터 코드를 실행해요."));
    const events = [...now.events].filter((x) => !was.events.has(x));
    if (events.length) out.push(f("warn", "new-events", `새로 켜지는 때가 생겼어요: ${events.join(", ")}`));
    const parts = [...now.contributes].filter((x) => !was.contributes.has(x));
    if (parts.length) out.push(f("info", "new-contributes", `새로 더하는 기능 종류: ${parts.join(", ")}`));
    const deps = [...now.dependencies].filter((x) => !was.dependencies.has(x));
    if (deps.length) out.push(f("warn", "new-dependencies", `새로 함께 설치되는 확장: ${deps.join(", ")}`));
  }
  return out;
}

// ---------------------------------------------------------------------------- Agent CLIs

/** An agent CLI with a newer release than the one installed. */
export function cliFindings(name: string, pkg: string, installed: string | null, latest: string): GateFinding[] {
  if (!installed) return [f("info", "cli-unknown", `설치된 ${name} 버전을 알 수 없어요. 최신은 ${latest}예요.`)];
  if (installed === latest) return [f("ok", "cli-current", `${name} ${installed}은 최신이에요.`)];
  return [
    f("info", "cli-update", `${name} ${installed} → ${latest} 새 버전이 있어요 (${pkg}).`),
    f("info", "cli-changelog", `바뀐 점: ${changelogUrl("npx", pkg)}`),
  ];
}
