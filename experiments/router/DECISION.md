# 상태·후보 조건부 판단기와 배정 엔진

2026-11-15. JEV의 판단/결정 분리와 Kona의 전체 경로·제약 평가를 참고한 구현이다.
두 제품의 비공개 아키텍처나 가중치를 재현했다는 의미는 아니다.

## 구현된 경로

`호스트 상태 → 로컬 후보 적합도·정보 충분성 → Rust 전체 배정 탐색 → 상태 예약 저장 → 호스트 실행 이벤트 → 재판단`

- `judgments.py`: 같은 소형 다국어 인코더를 요청과 후보 설명에 공유한다. 대조 학습으로 후보 순위를,
  별도 헤드로 정보 충분성을 학습한다. 후보 ID·에이전트 이름·모델 이름은 인코딩하지 않는다.
  능력·전문화는 후보 설명과 capabilities에 넣는다. 최초의 8종 고정 분류 헤드를 사용하지 않는다.
- `judge_runtime.py`: ONNX Runtime + tokenizers로 로컬 판단을 수행한다. 기본은 INT8이며 PyTorch와 네트워크가 필요 없다.
  프로젝트·작업 문맥을 요청에 포함하고, 후보 설명·능력을 별도로 인코딩한다. 장문이나 잘못된 출력은 점수를 생략해 보류한다.
- `crates/pado-core/src/decision.rs`: 가용성·필수 능력·권한·예산·동시 실행 수·후보별 용량·파일 범위·선행 작업·재시도 횟수를 검사한다.
  유효한 동시 배정 수를 최대로 하고, 그 안에서 적합도 합을 최대화하고, 동점이면 비용을 최소화한다.
  개별 작업별 탐욕적 선택이 아니다. 최대 16개 작업·후보, 탐색 100,000노드이며 초과하면 부분 최적해를 실행하지 않고 오류를 반환한다.
- `pado-decide`: 위 Rust 엔진을 JSON stdin/stdout으로 호출하는 실행 파일이다. 임의 명령이나 모델이 만든 도구 이름은 실행하지 않는다.
- `control.py`: 실제 로컬 판단 결과를 Rust에 전달하고, 검토 가능한 report를 저장한다. `reserve`는 상태를 다시 읽고
  **정확한 원본 상태와 계획을 재검증**한 뒤 잠금·임시 파일·fsync·원자적 교체로 예약을 보존한다.

모델은 의미 적합도를 추정하고, Rust가 명시된 제약을 검사한다. 학습된 에너지 함수로 전체 추론 경로를 개선하는 EBM은 구현하지 않았다.

## 실행 상태와 복구

`pending/failed → reserved → running → review → done`

- 예약에 revision·작업 ID·시도 번호로 구성한 run_id가 붙는다. 저장 후에만 호스트가 작업자를 시작해야 한다.
- 재시작 시 reserved/running/stalled/review 작업은 새로 배정하지 않는다. 실제 세션 상태를 먼저 대조한다.
- stalled는 자동 실패로 간주하지 않는다. 호스트가 실패를 확정하면 failed가 되고, 실패한 후보를 제외해 새 모델 조합을 선택한다.
- 오래된 실행 ID로 새 시도를 끝낼 수 없고, 같은 이벤트는 중복 적용하지 않는다.
- 작업자의 완료 주장은 review에 해당한다. 검증이 끝난 **호스트의 verified 이벤트**가 있어야 done이 된다.
- 예약 예산은 보수적으로 차감하며 자동 환불하지 않는다. 실제 청구량 정산은 호스트 책임이다.
- 크래시 후 남은 `.lock`은 자동으로 지우지 않는다. 호스트 세션을 확인한 뒤 잠금을 해제해야 한다.

현재 상태 저장·CLI 경로까지 연결했다. **GPUI 작업판의 자동 작업자 시작·실제 세션 대조에는 아직 연결하지 않았다.**
현재 운영 중인 수동 배정·검증·권한 흐름을 이 실험이 바꾸지 않는다.

## 실제 학습과 개발 평가

- 원문 학습 64개. 동일 인코더에 요청·후보 설명을 넣고 관련성·대조 순위·충분성 손실로 20 epochs 학습했다.
- 시드 42, LoRA rank 8, 베이스는 `sentence-transformers/paraphrase-multilingual-MiniLM-L12-v2`, Apache 2.0.
- 32개 개발 요청 중 후보 정답이 있는 28개에서 7개 후보 설명을 비교했다.
- FP32: **23/28 (82.14%)**, INT8: **25/28 (89.29%)** top-1.
- 충분성·적합도 모두 0.8 이상인 요청은 두 버전 모두 12개였고, 그중 **오답은 1개**였다.
- INT8 모델 118,302,468바이트, FP32 470,245,923바이트. 토크나이저는 별도 약 17MB다.
- 요청마다 7개 후보를 다시 인코딩하는 보수적 CPU 측정에서 중앙값 FP32 약 38ms, INT8 약 31ms였다.
  앱 전체 지연이나 다른 PC의 결과는 아니다.
- FP32 ONNX는 원래 PyTorch와 모든 개발 요청의 순위가 같았고, 충분성 값의 차이는 1e-4 이하였다.
- 후보 ID 변경·순서 뒤집기 불변성과 긴 입력 보류를 실행해 확인했다.
- 초기 요청/후보 cross-encoder는 top-1 5/28로 실패하여 채택하지 않았다. `result-pairwise.json`에 결과를 남겼다.

확률은 아직 보정되지 않았다. 같은 개발셋으로 구조와 양자화를 선택했으며 독립 최종 시험이 아니다.
개발셋의 후보 설명은 학습과 같고, 실제 프로젝트 문맥과 미지의 후보 설명으로 성능을 입증하지 않았다.
따라서 위 숫자를 프론티어 비교, JEV 동급 성능, 무환각 또는 자동 실행 안전성으로 해석하면 안 된다.
다음 데이터는 상태·후보 설명·적합도 검토·실행 결과를 묶고 프로젝트와 후보 설명을 분리해 평가해야 한다.

## 재현 및 사용

저장소 루트 `pado/`에서 실행한다. 학습·내보내기 의존성은 기존 `export-requirements.txt`와 PyTorch,
추론·제어에는 `runtime-requirements.txt`만 필요하다. 실제 설치 환경·경로는 [README](README.md)에 있다.

```powershell
$env:PADO_ROUTER_ARTIFACTS = 'C:/Users/user/.codex/models/pado-router'
$env:CARGO_TARGET_DIR = 'C:/Users/user/AppData/Local/pado-target'
cargo +stable-x86_64-pc-windows-msvc build --manifest-path crates/pado-core/Cargo.toml --bin pado-decide
python experiments/router/judgments.py --epochs 20
python experiments/router/export_judge.py
python experiments/router/check_judge.py

# 예제 상태는 호스트 구조를 보여 주는 fixture이며 실제 계정이나 프로젝트 권한이 아니다.
Copy-Item experiments/router/state.example.json C:/Users/user/.codex/models/pado-router/demo-state.json
python experiments/router/control.py plan --engine C:/Users/user/AppData/Local/pado-target/debug/pado-decide.exe --state C:/Users/user/.codex/models/pado-router/demo-state.json --report C:/Users/user/.codex/models/pado-router/demo-plan.json
python experiments/router/control.py reserve --engine C:/Users/user/AppData/Local/pado-target/debug/pado-decide.exe --state C:/Users/user/.codex/models/pado-router/demo-state.json --report C:/Users/user/.codex/models/pado-router/demo-plan.json

$env:PADO_DECIDE_BIN = 'C:/Users/user/AppData/Local/pado-target/debug/pado-decide.exe'
$env:PADO_ROUTER_MODEL_TEST = '1'
python experiments/router/test_control.py
cargo +stable-x86_64-pc-windows-msvc test --manifest-path crates/pado-core/Cargo.toml --lib
```

`plan`은 상태를 변경하지 않는다. `reserve`가 만든 run_id를 읽어 호스트가 실행한 뒤,
`control.py event --engine ... --state ... --task ... --run-id ... --event started|stalled|failed|unverified|verified`
로 상태를 갱신할 수 있다. 이 이벤트는 모델 응답에서 자동 실행하면 안 된다.
프로젝트 경로의 실제 파일·심볼릭 링크와 일치하는 범위, 권한·가용성·비용의 사실성은 호스트가 제공해야 한다.
