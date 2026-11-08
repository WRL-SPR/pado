// The verification gate's look at an agent's turn (engine 2, docs/verification-gate-plan.md): what
// in the changed files deserves a second look. Text only, so it is quick and needs no tools; the
// tests and the blast radius come on top (session.ts, impact.ts).
import type { GateFinding } from "../lib/ipc";

export interface ChangedFile {
  path: string;
  /** null: the file is new. */
  before: string | null;
  /** null: the file was deleted. */
  after: string | null;
}

const name = (p: string) => p.split(/[\\/]/).pop() ?? p;
const lines = (t: string | null) => (t ?? "").split(/\r?\n/);

/** Lines in `after` that weren't in `before` (by content, which is enough to look for patterns). */
function added(f: ChangedFile): { text: string; line: number }[] {
  const old = new Set(lines(f.before));
  return lines(f.after)
    .map((text, i) => ({ text, line: i + 1 }))
    .filter((l) => l.text.trim() && !old.has(l.text));
}

const SECRETS: [RegExp, string][] = [
  [/AKIA[0-9A-Z]{16}/, "AWS 액세스 키"],
  [/\bgh[pousr]_[A-Za-z0-9]{36,}/, "GitHub 토큰"],
  [/\bgithub_pat_[A-Za-z0-9_]{40,}/, "GitHub 토큰"],
  [/\bsk-(?:ant-|proj-)?[A-Za-z0-9_-]{24,}/, "API 키"],
  [/\bxox[abprs]-[A-Za-z0-9-]{10,}/, "Slack 토큰"],
  [/\bAIza[0-9A-Za-z_-]{35}\b/, "Google API 키"],
  [/-----BEGIN (?:RSA |EC |OPENSSH |DSA |)PRIVATE KEY-----/, "개인 키"],
];
/** `password = "…"` and the like, with a value that isn't a placeholder or read from elsewhere. */
const ASSIGNED = /\b(api[_-]?key|secret|password|passwd|access[_-]?token|auth[_-]?token)\b["']?\s*[:=]\s*["']([^"'\s]{12,})["']/i;
const PLACEHOLDER = /^(x+|\*+|<.*>|\$\{.*\}|your[_-]|example|changeme|dummy|test|sample|placeholder)/i;

const TEST_FILE = /(^|[\\/])(tests?|__tests__|spec)[\\/]|[._-](test|spec)\.[a-z0-9]+$|_test\.(go|py)$|[\\/]test_[^\\/]*\.py$/i;
const SKIP = /\b(it|test|describe)\.(skip|only)\(|\bx(it|describe|test)\(|@pytest\.mark\.skip|#\[ignore\]|\bt\.Skip\(|@Disabled\b|\[Ignore\]/;

const LOCKFILES = new Set(["package-lock.json", "pnpm-lock.yaml", "yarn.lock", "cargo.lock", "poetry.lock", "pipfile.lock", "go.sum", "composer.lock", "gemfile.lock", "bun.lockb"]);
const CI = /(^|[\\/])\.github[\\/]workflows[\\/]|(^|[\\/])\.gitlab-ci\.yml$|(^|[\\/])azure-pipelines\.ya?ml$|(^|[\\/])\.circleci[\\/]|(^|[\\/])Jenkinsfile$/i;
const SETTINGS = /(^|[\\/])(\.npmrc|\.yarnrc(\.yml)?|\.pypirc|tauri\.conf\.json)$|(^|[\\/])capabilities[\\/][^\\/]+\.json$/i;
const ENV_FILE = /(^|[\\/])\.env(\.[\w-]+)?$/i;

/** Packages a package.json lists now that it didn't before. */
function newPackages(f: ChangedFile): string[] {
  const deps = (t: string | null) => {
    try {
      const p = JSON.parse(t ?? "{}");
      return new Set([...Object.keys(p.dependencies ?? {}), ...Object.keys(p.devDependencies ?? {})]);
    } catch {
      return new Set<string>();
    }
  };
  const was = deps(f.before);
  return [...deps(f.after)].filter((d) => !was.has(d));
}

const short = (list: string[]) => (list.length > 3 ? `${list.slice(0, 3).join(", ")} 외 ${list.length - 3}개` : list.join(", "));

/** What in a turn's changes deserves a second look. */
export function riskSignals(files: ChangedFile[]): GateFinding[] {
  const out: GateFinding[] = [];
  const secrets: string[] = [];
  const skipped: string[] = [];
  for (const f of files) {
    for (const l of f.after === null ? [] : added(f)) {
      const known = SECRETS.find(([re]) => re.test(l.text));
      const assigned = ASSIGNED.exec(l.text);
      if (known) secrets.push(`${name(f.path)}:${l.line} (${known[1]})`);
      else if (assigned && !PLACEHOLDER.test(assigned[2])) secrets.push(`${name(f.path)}:${l.line} (${assigned[1]})`);
      if (TEST_FILE.test(f.path) && SKIP.test(l.text)) skipped.push(`${name(f.path)}:${l.line}`);
    }
  }
  if (secrets.length) out.push({ level: "danger", rule: "secret", text: `비밀값처럼 보이는 글이 코드에 들어갔어요: ${short(secrets)}` });

  const removedTests = files.filter((f) => f.after === null && f.before !== null && TEST_FILE.test(f.path)).map((f) => name(f.path));
  if (removedTests.length) out.push({ level: "warn", rule: "test-removed", text: `테스트 파일을 지웠어요: ${short(removedTests)}` });
  if (skipped.length) out.push({ level: "warn", rule: "test-skipped", text: `테스트를 건너뛰거나 하나만 돌게 했어요 (skip/only): ${short(skipped)}` });

  const locks = files.filter((f) => LOCKFILES.has(name(f.path).toLowerCase())).map((f) => name(f.path));
  if (locks.length) out.push({ level: "warn", rule: "dependencies", text: `의존성 잠금 파일이 바뀌었어요: ${short(locks)}` });
  const pkgs = files.filter((f) => name(f.path).toLowerCase() === "package.json").flatMap(newPackages);
  if (pkgs.length) out.push({ level: "warn", rule: "new-package", text: `새 패키지를 들였어요: ${short(pkgs)}` });
  const ci = files.filter((f) => CI.test(f.path)).map((f) => name(f.path));
  if (ci.length) out.push({ level: "warn", rule: "ci", text: `CI 설정이 바뀌었어요: ${short(ci)}` });
  const settings = files.filter((f) => SETTINGS.test(f.path)).map((f) => name(f.path));
  if (settings.length) out.push({ level: "warn", rule: "settings", text: `권한이나 패키지 출처 설정이 바뀌었어요: ${short(settings)}` });
  const env = files.filter((f) => ENV_FILE.test(f.path) && f.after !== null).map((f) => name(f.path));
  if (env.length) out.push({ level: "warn", rule: "env-file", text: `환경 변수 파일을 만들거나 바꿨어요: ${short(env)}` });
  return out;
}
