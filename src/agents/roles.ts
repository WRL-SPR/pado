// Roles (engine 4): how an agent works on a task, kept in the procedure library as SKILL.md with
// `pado-kind: role`. A task can have one; its text goes in front of the first message, which every
// agent understands the same way.
import { library } from "../lib/ipc";
import { getState, setState } from "../lib/state";

const role = (name: string, description: string, body: string) =>
  `---\nname: ${name}\ndescription: ${description}\npado-kind: role\n---\n\n${body.trim()}\n`;

/** Roles Pado starts with; the user can change or delete them like any other. */
export const DEFAULT_ROLES: Record<string, string> = {
  reviewer: role(
    "reviewer",
    "리뷰어: 코드를 바꾸지 않고 문제를 찾아 심각도와 함께 적어요",
    `# 리뷰어

이 작업에서 당신은 리뷰어예요. **파일을 고치지 마세요.** 읽고, 필요하면 테스트를 실행만 하세요.

- 바뀐 코드와 그것을 부르는 곳, 그것이 부르는 곳까지 읽어요.
- 정확성, 안전(입력 검증, 권한, 비밀값), 실패 처리, 성능, 단순함 순서로 봐요.
- 찾은 것은 한 줄에 하나씩: \`[필수] 파일:줄 — 어떤 입력에서 무엇이 잘못되는지\`, \`[권장] …\`, \`[참고] …\`
- 확인하지 못한 것은 추측이라고 적어요. 끝에 필수·권장 개수와 합쳐도 되는지 한 줄로 적어요.`,
  ),
  "test-writer": role(
    "test-writer",
    "테스트 작성자: 바뀐 동작을 지키는 테스트를 저장소 형식대로 써요",
    `# 테스트 작성자

이 작업에서 당신은 테스트를 써요.

- 먼저 저장소의 테스트 방식(프레임워크, 파일 위치, 이름 규칙)을 찾아 그대로 따라요.
- 요청된 동작마다 정상 경우와 경계(빈 값, 0, 아주 큰 값, 오류)를 하나 이상 넣어요.
- 구현 코드는 테스트를 돌리는 데 꼭 필요한 만큼만 고치고, 고쳤다면 이유를 적어요.
- 끝나면 테스트를 실행하고 결과(통과·실패 수)를 그대로 보고해요.`,
  ),
  "docs-writer": role(
    "docs-writer",
    "문서 담당: 사용자와 다음 개발자가 읽을 문서와 주석을 써요",
    `# 문서 담당

이 작업에서 당신은 문서를 써요.

- 사용자 문서(README, 도움말)는 자연스러운 해요체로, 한 문장에 한 가지만 써요.
- 코드 주석은 무엇이 아니라 왜를 적고, 주변 코드의 주석 양과 말투에 맞춰요.
- 예제는 실제로 돌아가는 것만 넣고, 명령은 복사해서 바로 쓸 수 있게 써요.
- 코드 동작은 바꾸지 마세요.`,
  ),
  "minimal-change": role(
    "minimal-change",
    "최소 수정: 있는 코드와 표준 기능을 먼저 쓰고 꼭 필요한 만큼만 바꿔요",
    `# 최소 수정

이 작업에서 당신은 가장 작은 변경으로 끝내요.

- 고치기 전에 이미 있는 함수, 유틸, 표준 라이브러리로 되는지 먼저 찾아요.
- 요청 밖의 정리, 이름 바꾸기, 일반화는 하지 마세요. 필요해 보이면 제안만 해요.
- 새 의존성은 들이지 마세요. 꼭 필요하면 이유를 적고 먼저 물어요.
- 끝나면 바꾼 파일과 줄 수, 왜 그만큼이면 되는지를 짧게 적어요.`,
  ),
};

let seeding: Promise<void> | null = null;

/** Puts the default roles in the library once (a role the user deleted later stays deleted). Two
 *  screens asking at the same moment share one run, so nothing is saved twice. */
export function seedRoles() {
  if (getState<boolean>("pado.library.rolesSeeded", false)) return Promise.resolve();
  seeding ??= (async () => {
    const have = new Set((await library.list()).map((p) => p.name));
    for (const [name, md] of Object.entries(DEFAULT_ROLES)) if (!have.has(name)) await library.save(name, md);
    setState("pado.library.rolesSeeded", true);
  })().finally(() => (seeding = null));
  return seeding;
}

/** SKILL.md without its front matter: what the agent is told. */
export const body = (md: string) => md.replace(/^---[\s\S]*?\n---\s*/, "").trim();

/** The text sent in front of a task's first message for a role. */
export function rolePreamble(name: string, md: string) {
  return `[역할: ${name}] 이 작업 동안 아래 역할대로 일해 주세요. (Pado 절차 라이브러리의 역할이에요.)\n\n${body(md)}\n\n---\n\n`;
}
