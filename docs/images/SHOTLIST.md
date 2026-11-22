# 촬영 목록

README(`README.md`, `README.en.md`)에서 비워 두거나 임시 스크린샷을 쓰는 자리예요. 자리마다 README에 `<!-- 촬영 목록 Sn -->` 주석이 있어요. 찍고 나면 이 표의 상태를 바꾸고 주석 자리에 이미지를 넣어요.

## 찍는 규칙

- 릴리스 빌드(설치본)로 찍어요. 데이터 폴더는 `LOCALAPPDATA`를 임시 폴더로 바꿔 깨끗하게 시작해요([docs/native-editor.md](../native-editor.md)의 W10 방법).
- 창 크기 1400×860, DPI 100%, 기본 테마(Pado Ink). 한국어판과 영어판을 따로 찍고 파일 이름 끝에 `-ko`·`-en`을 붙여요.
- 화면에 개인 경로, 사용자 이름, 이메일, 토큰, 회사 저장소 이름이 보이지 않게 해요. 예제 저장소는 공개 저장소나 임시로 만든 폴더를 써요.
- 영어판은 상태 줄까지 영어인지 확인해요. 지금 영어 스크린샷(`f1-offline-search-en.png`)의 상태 줄에는 "AI 제안을 취소했어요", "아직 커밋 안 함"이 한국어로 남아 있어요. 언어를 바꾸기 전에 뜬 글이 남은 것인지 확인하고 다시 찍어요.
- PNG는 1MB 안팎, GIF는 15초 이내·5MB 이하로 줄여요.

## 목록

| 번호 | 자리 | 무엇을 | 파일 이름(제안) | 상태 |
|---|---|---|---|---|
| S1 | README 맨 위 | 15초 데모 GIF: 작업 맡기기 → 차례 끝 → 검증 보고서의 "먼저 볼 곳" → 멀티버퍼에서 구역 수락 | `pado-demo-15s.gif` | 없음. 지금은 `w10-multibuffer-review.png`를 씀 |
| S2 | 빠른 시작 | 작업 입력창(권한 단추, 따로 복사본·비교 선택이 보이게)과 끝난 차례의 검증 보고서 | `quickstart-task-{ko,en}.png` | 없음 |
| S3 | 기능 | 함께 돌리기(비교) 점수표, 후보 2~3개 | `compare-scorecard-{ko,en}.png` | 한국어만 있음(`f1-compare-scorecard-ko.png`) |
| S4 | 기능 | 검증 보고서: 위험 신호, 영향 범위, 테스트, 교차 검토가 한 화면에 | `verification-report-{ko,en}.png` | 없음 |
| S5 | 기능 | 오프라인 모드가 켜진 상태 줄과, 막힌 연결을 알리는 안내 | `offline-mode-{ko,en}.png` | 설정 검색 화면만 있음(`f1-offline-search-en.png`) |
| S6 | README.en 맨 위 | S1 또는 멀티버퍼 검토의 영어판 | `multibuffer-review-en.png` | 없음 |
| S7 | 지원 에이전트 | 에이전트 연결 화면(준비 상태, 설치·로그인 안내)과 ACP 에이전트 직접 등록 | `agents-{ko,en}.png` | 없음 |
| S8 | 기능 | 로컬 탭 완성 영어판 | `tab-completion-en.png` | 한국어만 있음(`f1-tab-completion-ko.png`) |
