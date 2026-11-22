<!-- 한국어와 영어 모두 괜찮아요 / Korean or English is fine. 보안 문제는 PR 대신 SECURITY.md를 따라 비공개로 알려 주세요 / Report security issues privately per SECURITY.md, not in a PR. -->

## 무엇을 바꿨나 · What changed

<!-- 사용자가 겪는 전과 후, 그리고 바꾼 방식 / Before and after as the user sees it, and how -->

## 왜 · Why

<!-- 어떤 문제를 푸는지, 다른 방법 대신 이걸 고른 이유 / The problem, and why this approach -->

관련 이슈 · Issue: #

## 화면 · Screenshots

<!-- 화면이나 동작이 바뀌면 전·후 스크린샷이나 짧은 영상을 붙여 주세요. 없으면 N/A와 이유 / Before and after for UI or behaviour changes; otherwise N/A and why -->

## 확인 · Checks

- [ ] `npm run test:native`와 `cargo test --release --workspace`가 통과해요 / both pass
- [ ] 새 경고를 남기지 않았어요 / no new warnings
- [ ] 화면 글은 `ko.json`과 `en.json`에 같은 키로 넣었어요 / UI text is in both `ko.json` and `en.json` (해당 없으면 지워 주세요 / delete if not relevant)
- [ ] 새 네트워크 연결은 `pado_core::net` 관문을 거치고 오프라인 모드에서 막혀요 / new connections go through `pado_core::net` and are blocked offline (해당 없으면 지워 주세요)
- [ ] 의존성을 바꿨다면 `node scripts/third-party-notices.mjs`로 고지를 다시 만들었어요 / regenerated notices if dependencies changed (해당 없으면 지워 주세요)
- [ ] `docs/features.md`와 `CHANGELOG.md`의 `[Unreleased]`를 고쳤어요 / updated the docs and changelog (해당 없으면 지워 주세요)
- [ ] 모든 커밋에 DCO 서명(`git commit -s`)이 있어요 / every commit is signed off

## 실제 창에서 확인한 것 · Tried in the real app

<!-- Windows 버전, DPI, 해 본 것과 못 해 본 것 / Windows version, DPI, what you tried and what you couldn't -->
