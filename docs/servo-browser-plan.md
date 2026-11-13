# Pado 브라우저: Servo 기반 설계

2026-11-13 결정. 보이는 브라우저의 목표 엔진은 **Servo**예요. Windows·macOS·Linux를 먼저 검증해요. Android·OpenHarmony는 후속 대상이고, iOS의 Servo 지원을 전제로 하지 않아요.

## 방향

별도의 DOM·JavaScript·Web API·CDP 엔진을 직접 만드는 이전 계획은 보류해요. Servo의 HTML·DOM·JavaScript·스타일·레이아웃·렌더링을 재사용하고, Pado는 작업 공간·에이전트 제어·관문·문맥 압축·수명 관리를 만들어요. JavaScript 엔진을 V8로 교체하지 않아요.

Servo 선택은 제품의 경량성·호환성을 증명한 것이 아니에요. 실제 수치는 같은 페이지와 작업으로 비교해요.

## 현재 상태

| 부분 | 상태 |
|---|---|
| 현재 앱의 보이는 브라우저와 가벼운 모드 | 기존 WebView2 경로 유지 |
| Servo 제어 실험 | `experiments/servo-browser/driver.mjs`: W3C WebDriver 어댑터 |
| 계약·실패 처리 시험 | `driver.test.mjs`: 모의 WebDriver 서버로 검증 |
| 실제 Servo 시험 | `driver.real.test.mjs`: 별도의 Servo 시험 endpoint를 준비했을 때만 실행 |
| Pado 창 안에 Servo 내장 | Windows 자식 창 실험 코드 작성. Servo 라이브러리 직접 내장·다른 OS는 후속 작업 |
| 대형 사이트·로그인·다중 작업 격리 | 아직 검증하지 않았어요 |

`PADO_SERVO_EMBED_EXPERIMENT=1`과 검증한 `servoshell.exe`의 절대 경로(`PADO_SERVO_EXECUTABLE`)를 지정한 뒤 Pado를 시작하면 브라우저 패널에 **Servo 시험**이 나타나요. **현재 화면 출력 실패가 확인돼 기본값은 꺼짐이에요.** 앱은 자동 설치·바이너리 다운로드·로그인 데이터 가져오기를 하지 않아요. 시험 실행은 별도 프로필을 사용하고 WebDriver 포트를 열지 않아요. URL을 바꾸면 기존 시험 프로세스를 종료하고 새로 열어요.

### 2026-11-13 진행 기록

- 공식 Servo 0.8.0 Windows ZIP(103,547,374바이트)을 임시 폴더에 받아 공식 SHA-256 파일과 대조했어요. 바이너리는 저장소에 넣지 않아요.
- Windows 방화벽의 세 프로필이 활성화되고 기본 인바운드가 차단이며 Servo 허용 규칙이 없는 상태에서, 임시 WebDriver 작업자로 로컬 fixture 시험을 돌렸어요. 한국어 `파도` 입력·실제 클릭·DOM 결과 확인이 통과했어요(시험 본문 약 0.61초, 콜드 스타트 시간은 아님). 작업자와 임시 프로필은 시험 후 정리했어요.
- `run-real.mjs`는 `PADO_SERVO_ISOLATED_TEST=1`을 명시한 테스트 환경에서만 작업자를 시작해요. 이 변수 자체가 네트워크 격리를 구현하지는 않아요.
- Windows 창 탑재는 `src-tauri/src/servo.rs`, 패널은 `src/agents/ServoPane.tsx`예요. 작업당 1개·전체 2개 상한, Job Object로 종료 관리, 위치·크기·표시/숨김, 작업 종료 정리를 연결했어요. 렌더링 픽셀은 Servo가 그리며 스크린샷 스트리밍이 아니에요.
- 이 경로는 Windows의 외부 프로세스 창을 붙이는 실험이며, 크로스플랫폼 Servo WebView API 내장은 아니에요. 에이전트의 기존 CDP 연결과 로그인 공유는 연결하지 않았어요.
- 실제 Pado 화면에서 창 재부착과 크기 변경을 시도했지만 렌더링 영역이 검게 나왔어요. 제목 없는 보조 창을 잡는 문제는 고쳤으나, 실제 페이지 창을 붙인 뒤에도 화면 출력은 해결되지 않았어요. 투명 창 옵션을 빼도 해결되지 않았어요. 따라서 이 시험은 실패이며 완료로 보지 않아요.
- 같은 fixture를 독립 Servo 창으로 열면 페이지는 보이지만, 기본 sans-serif에서 한글이 네모로 표시됐어요. DOM 문자열 입력과 글꼴 렌더링은 별개이고, 글꼴 fallback·한국어 IME는 미해결이에요.
- 시험 경로에서 약 226~298MiB의 Servo 프로세스 전용 메모리가 관측됐어요. 공식 Windows 배포물의 압축 해제 크기는 약 277MiB였어요. 기존 WebView와 맞춘 벤치마크가 아니므로 경량성 우위를 뜻하지 않아요.
- (2026-11-14에 원인을 찾아 고쳤어요. 아래 "한글이 네모로 나오던 원인"을 보세요.)
- 다음 단계는 공식 Servo WebView API와 GPU 렌더링 표면을 직접 연결하는 별도 작업자예요. 재부착 방식의 출력 문제, 한국어 글꼴·IME, 종료·프로필 정리를 통과시키기 전에는 기본 브라우저로 전환하지 않아요.
- 최종 확인: 타입 검사 통과, JS 계약·수명 관리 9개 통과, Rust 앱 35개 통과·기존 1개 제외, 실제 Servo fixture 1개 통과. Pado 패널을 기존 브라우저로 돌리면 시험 Servo 프로세스가 종료되는 것을 확인했어요. Windows 내장 화면 출력 시험의 실패는 자동 테스트 통과와 별도로 남겨요.

### 2026-11-14 한글이 네모로 나오던 원인

독립 Servo 0.8.0 창으로 로컬 파일을 열어 그림으로 확인했어요. WebDriver는 켜지 않았고, 열린 포트가 없는 것을 확인했어요.

- 원인: 이 Servo는 Windows 글꼴을 시스템이 보여 주는 이름으로만 찾아요. 한국어 Windows에서 맑은 고딕의 이름은 "맑은 고딕"인데, 쪽들과 Servo 자신의 마지막 대체 목록은 "Malgun Gothic"으로 찾아요. 그래서 기본 글꼴, `sans-serif`, `monospace`, `'Malgun Gothic'`, `Gulim, Batang` 어느 것으로도 한글이 네모였고, `font-family: '맑은 고딕'`이라고 쓴 줄만 제대로 나왔어요.
- 고친 것: Servo를 띄울 때 `fonts_default`를 "맑은 고딕"으로 정한 설정 파일을 `--prefs-file`로 넘겨요(`src-tauri/src/servo.rs`). 이것 하나로 글꼴을 정하지 않은 줄, `Arial`, `'Segoe UI', sans-serif`, `Consolas, monospace` 줄의 한글이 모두 나왔고, 영문은 쪽이 정한 글꼴 그대로였어요. 설정 파일은 작업 프로필 안에 두어서 프로필과 함께 지워져요.
- 그 이름의 글꼴이 없는 경우를 없는 이름으로 흉내 내 봤어요. 설정이 없을 때와 똑같이 나왔어요. 영문 Windows에서 실제로 어떻게 나오는지는 확인하지 못했어요.
- Pado 창 안에서는 확인하지 못했어요. 창에 붙이면 검게 나오는 문제가 그대로라서, 이 수정은 독립 창에 같은 인자를 줘서 확인한 것이에요.
- 본 것 그대로: 쪽이 글자색과 배경색을 정하지 않으면 흰 바탕에 아주 옅은 글자로 나왔어요(시스템이 어두운 테마일 때). 색을 정한 쪽은 괜찮았어요. 원인은 찾지 않았어요.
- 메모리는 이번에도 쪽 하나에 전용 약 246MB였어요. 네이티브 Pado 전체(약 92MB)보다 커요. 가볍다고 말할 근거가 아직 없어요.
- 네이티브 앱(`crates/pado-native`)에는 브라우저가 아직 없어요. Servo 시험은 옛 셸에서만 켤 수 있어요.

## 공통 제어부와 엔진 연결

```text
연결된 에이전트 / Pado 화면
          ↓
공통 Browser API + 코드 실행기
          ↓
작업 소유권 · 취소 · 시간/응답 한도 · 검증 관문
          ↓
Servo 전용 드라이버
          ↓
격리된 브라우저 작업자 — Servo WebView / 이벤트 루프 / 렌더링 표면
```

**모든 엔진이 CDP 포트 하나를 제공한다는 이전 가정은 철회해요.** Servo가 Chromium CDP와 Playwright를 그대로 지원한다고 가정하지 않아요. 공통 계약은 Pado Browser API예요.

- 실험: Servo의 W3C WebDriver를 Node 내장 HTTP 클라이언트로 제어해요.
- 제품: Servo WebView API에 연결한 Rust 작업자가 권한이 제한된 로컬 IPC로 Pado와 통신해요.
- 기존 Chromium 연결은 필요한 동안 별도 드라이버로 유지해요. 어댑터마다 지원 기능을 보고해요.
- 정적 문서는 HTTP 본문 추출로 처리할 수 있어요. 로그인·스크립트 실행·화면 확인 결과를 HTTP 결과로 대체하지 않아요.
- 엔진 사이에서 쿠키·스토리지·진행 중인 페이지가 자동 이전된다고 약속하지 않아요. 제출 실패 후 다른 엔진으로 저절로 재실행하지 않아요.

## 실제 실험 API

```js
import { ServoBrowser } from './experiments/servo-browser/driver.mjs';

const browser = await ServoBrowser.connect({
  endpoint: 'http://127.0.0.1:7000',
  authorize: async (action) => padoGate.check(action), // 제품 관문 연결은 후속 작업
});
try {
  await browser.navigate('http://127.0.0.1:3000');
  const before = await browser.snapshot({ limit: 6000 });
  await browser.locator('#search').fill('검색어');
  await browser.locator('button[type=submit]').click();
  const after = await browser.snapshot({ limit: 6000 });
} finally {
  await browser.close();
}
```

- 탐색·입력·클릭은 매번 `authorize`가 허용해야 해요. 기본값은 거부예요. 여러 동작을 코드로 묶어도 관문을 건너뛰지 않아요.
- 세션의 동작은 직렬로 처리해요. 요소가 여러 개 맞으면 실패해요. 사라진 요소는 조회 단계에서만 다시 찾아요.
- 표시·활성화 상태를 기다린 뒤 WebDriver의 입력·클릭을 사용해요. 이것만으로 Playwright의 모든 actionability 검사와 동등하다고 보지는 않아요.
- 명령을 보낸 뒤 결과를 모르는 클릭·입력은 자동 재시도하지 않아요. 이중 제출을 막기 위해서예요.
- 스냅샷은 글자 수를 제한한 상위 문서의 DOM 요약이에요. 접근성 트리나 iframe·Shadow DOM 전체 지원이 아니에요. 폼 value를 직접 읽지 않지만 페이지 본문에 표시된 개인정보까지 제거하지는 않아요.
- 관문 이벤트에는 입력 내용을 넣지 않아요. 제품 관문은 작업·출처·요소를 판단해야 해요. 신뢰한 호스트가 코드를 실행하고 웹 페이지가 제어 API를 호출하지 못하게 해요.

역할·접근성 이름 기반 요소 찾기, iframe·Shadow DOM, 변경분 스냅샷, 결과 조건 대기, 사용자 인계는 다음 구현이에요. 성공 절차의 저장은 비밀값 제거와 용량 상한까지 갖춘 뒤 붙여요.

## 격리와 가벼움

- 외부 페이지를 Pado의 파일·자격 증명 권한으로 실행하지 않아요. 제품은 별도 작업자와 OS 권한 경계를 사용해요. 단일 프로세스라는 숫자보다 격리가 우선이에요.
- 작업별로 탭 소유권을 정해요. 계정 저장소는 기본 분리하고, 로그인 공유는 사용자가 고른 사이트에만 허용해요.
- WebView 여러 개를 같은 Servo 인스턴스에 만들었다고 계정이 격리됐다고 보지 않아요. 서로 다른 프로필을 안전하게 격리하는 API부터 검증해요.
- 최초 실험의 동시 작업자는 2개로 제한하고 나머지는 대기시켜요. 유휴 작업자는 종료해요. 숨긴 창의 렌더링 비용도 측정해요.
- 취소·작업 종료 때 네트워크·타이머·하위 프로세스가 정리되는지 확인해요. 캐시·스크린샷·로그에는 상한을 둬요.

Servo v0.8.0 시험용 WebDriver 서버는 소스에서 `0.0.0.0`에 바인딩해요. **클라이언트의 loopback 주소 제한은 서버의 외부 접근을 막아 주지 않아요.** 어댑터는 엔진을 자동 실행하지 않아요. 실제 시험은 격리된 환경에서 준비한 endpoint만 사용하고, 배포 전에는 loopback 전용 바인딩·인증 또는 OS 접근 제어가 있는 IPC로 바꿔야 해요.

최초 URL 검사만으로 페이지의 리다이렉트·새 창·후속 탐색이 통제되지는 않아요. 제품에서는 Servo의 탐색 delegate에도 URL 정책을 적용해야 해요. 따라서 현재 실험은 통제된 로컬 fixture용이에요.

## 운영체제별 검증

| 운영체제 | 연결과 확인 항목 |
|---|---|
| Windows | Servo 표면 → gpui, 한국어 IME·클립보드·DPI·GPU·작업자 종료 |
| macOS | Servo 표면 → gpui, 앱 서명·권한·IME·Retina |
| Linux | X11·Wayland 각각의 표면·입력·클립보드·GPU·프로세스 격리 |
| Android·OpenHarmony | 데스크톱 계약 검증 뒤 플랫폼별 embedding 시험 |
| iOS | Servo 지원을 약속하지 않아요. 플랫폼 지원·배포 조건에 따라 별도 결정 |

같은 Rust 코드로 만들더라도 OS별 표면·IME·샌드박스·배포까지 자동 해결되는 것은 아니에요.

## 시험과 도입 순서

```sh
node --test experiments/servo-browser/driver.test.mjs
# 격리된 환경의 독립 Servo 시험 프로세스를 준비한 뒤:
PADO_SERVO_WEBDRIVER=http://127.0.0.1:7000 node --test experiments/servo-browser/driver.real.test.mjs
```

PowerShell에서는 먼저 `$env:PADO_SERVO_WEBDRIVER='http://127.0.0.1:7000'`으로 지정해요. 사용자 브라우저나 진행 중인 세션에는 연결하지 않아요.

1. 모의 서버: 세션 생성·정리, 동작별 관문, 모호한 요소, 조회 재시도와 클릭 재실행 방지, 시간 제한.
2. 실제 Servo: 로컬 HTML 렌더링·탐색·입력·클릭·DOM 갱신. 모의 시험과 구분해 기록해요.
3. 세 OS에서 같은 시나리오: 한국어 입력, SPA, 폼, 업로드·다운로드, iframe·Shadow DOM, 팝업, 캔버스, 네트워크 오류, 취소·충돌 복구.
4. 사용자가 고른 개발 사이트와 localhost 앱. 지원하지 않는 Web API는 기능 부족으로 보고해요.
5. 기존 WebView와 같은 페이지·작업·동시 실행 수·캐시 조건으로 비교: 첫 화면, 동작 p50/p95, 전체 프로세스 트리의 전용 메모리와 최고치, 유휴 CPU, 전송 바이트, 성공률, 모델 호출·토큰 수.

실측 전에는 몇 배 가볍다거나 고정 MB 목표를 달성했다고 쓰지 않아요. 호환성·격리·종료 검증을 통과한 기능부터 옵트인으로 연결한 뒤 기본값 전환을 판단해요.

## 공식 근거

- [Servo의 플랫폼과 embedding](https://servo.org/)
- [시험 기준 Servo v0.8.0](https://github.com/servo/servo/releases/tag/v0.8.0)
- [WebDriver 구현](https://github.com/servo/servo/blob/v0.8.0/components/webdriver_server/lib.rs)
- [데스크톱 이벤트 루프](https://github.com/servo/servo/blob/v0.8.0/ports/servoshell/desktop/app.rs)
- [Playwright actionability](https://playwright.dev/docs/actionability)
- [Ego Lite의 공간 분리와 코드 조작](https://github.com/citrolabs/ego-lite)
- [Lightpanda의 렌더링 없는 실행](https://lightpanda.io/docs/core-concepts/architecture-overview)

Servo는 MPL-2.0이에요. 이 실험은 Servo 코드를 복사하거나 바이너리를 번들하지 않아요. 실제 의존성과 배포 단계에서 Servo 및 전이 의존성의 고지·소스 제공 조건을 배포물에 반영해요.
