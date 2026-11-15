# 작업 공간 배치 미리보기

`workspace.html`은 외부 라이브러리·네트워크 요청 없는 독립 HTML이다. 상단에서 편집·에이전트·작업을 전환하며 터미널 단추로 하단 패널을 연다. 실제 파일 편집·에이전트 실행·테스트 결과가 아니라 배치 검토용 예제다. 파일 선택·설정 등 나머지 버튼은 실제 제품 기능에 연결하지 않았다.

## 반영한 구조

- 편집: 파일 탐색과 편집 영역. 대화 패널은 숨긴다.
- 에이전트: 편집 옆에 대화와 입력창. 프로필·권한 설명은 제거하고 선택 메뉴만 둔다.
- 작업: 대기·진행·검토를 넓게 표시. 작업별 범위와 실행 주체를 짧게 표시한다.
- 아이콘에는 툴팁을 제공하고 화면에는 설명문을 늘리지 않는다. 좁은 에이전트 화면에서는 파일 패널을 접어 편집 공간을 확보한다.

## 참고한 공개 자료

- [Cursor Agents Window](https://cursor.com/docs/agent/agents-window): 편집과 여러 에이전트 작업을 별도 공간으로 다루는 구조.
- [Zed Getting Started](https://zed.dev/docs/getting-started): 편집 중심과 에이전트 중심 레이아웃 전환.
- [Orca Worktrees](https://www.onorca.dev/docs/model/worktrees), [First session](https://www.onorca.dev/docs/first-session): 작업별 공간과 변경 비교 흐름.

배치를 해석해 만든 Pado의 초안이며 해당 제품의 소스 코드를 읽거나 복사하지 않았다.

## 확인

브라우저에서 세 화면 전환, 대화 패널 숨김, 하단 터미널 열기를 확인했다. 실제 에이전트 사용은 0회다. 네이티브 이식·실제 편집·IME·리사이즈 동선 검증은 아직 하지 않았다. 네이티브에 옮긴 것과 함께 `20b50d4`로 커밋했다.

## 구조 탐색 개선

프로젝트 종류에 관계없이 모듈 → 소스·리소스·테스트·빌드 구조로 보는 초안을 추가했다. 파일 보기로 실제 디렉터리 계층과 전환한다. TypeScript web 모듈과 Rust api 모듈을 예제로 사용한다. 파일 선택 → 현재 경로·에이전트 첨부 문맥 → 선택 모듈의 빌드·테스트·실행 결과 → 관련 파일과 진단으로 이동을 연결했다. 실제 의존성 분석이나 프로젝트 자동 인식은 아직 없다. 새 화면이나 Android 전용 기능을 실제로 구현한 것이 아니다.

참고: [Android Studio 프로젝트 구조](https://developer.android.com/studio/projects), [IntelliJ Project 도구창](https://www.jetbrains.com/help/idea/project-tool-window.html). 파일 구조와 논리 구조를 전환하고 트리를 접어 탐색하는 원리를 참고했다. 해당 제품이 이 미리보기의 범용 파이프라인을 제공한다는 뜻은 아니다.
