# Pado 전용 로컬 분류기: 비교와 실제 학습 결과

후속 구현: [상태·후보 조건부 판단기와 Rust 배정·예약·복구 엔진](DECISION.md).
공개 실행 결과 학습: [Windows 특화를 제외한 다국어 모델 선택 실험](PUBLIC-DATA.md).
아래는 최초 고정 라벨 분류기의 비교 기록이며 후속 후보 순위 모델의 성적과는 별개다.

2026-11-15. **첫 개발 후보는 다국어 MiniLM이다. 자동 실행용으로 채택한 것은 아니다.**
동일한 한국어 시드 데이터로 세 공개 모델의 LoRA 분류 어댑터를 실제 학습했다.
약 1억 파라미터 인코더가 이번 작은 실험에서는 두 생성형 백본보다 정확하고 빨랐다.
이는 전체 에이전트 조정 능력에 대한 순위가 아니다.

## 비교

| 백본 / 형태 | 개발 평가 정확도 | Macro F1 | CPU forward 중앙값 | CPU Python 프로세스 RSS |
|---|---:|---:|---:|---:|
| SmolLM2-360M-Instruct / LoRA 분류 | 43.75% (14/32) | 0.419 | 168.85ms | 2,176MiB |
| Qwen3-0.6B / LoRA 분류 | 71.875% (23/32) | 0.725 | 172.96ms | 3,079MiB |
| 다국어 MiniLM-L12-v2 / LoRA 분류 | **81.25% (26/32)** | **0.808** | **11.93ms** | **1,090MiB** |
| 같은 MiniLM / FP32 ONNX | 81.25% (26/32) | 별도 산출 안 함 | 아래 참조 | 771MiB |
| 같은 MiniLM / 채널별 INT8 ONNX | 75% (24/32) | 별도 산출 안 함 | 아래 참조 | **440MiB** |
| 문자 2·3-gram 최근접 예제 / 신경망 없음 | 50% (16/32) | 별도 산출 안 함 | 32문항 전체 약 58ms | 별도 측정 안 함 |

INT8 ONNX는 **118,487,979바이트(약 118MB / 113MiB)**이며 토크나이저는 별도로 약 17MB다.
4개 CPU 스레드에서 토큰화+분류 중앙값 **2.27ms**, p95 **3.38ms**였다.
FP32 ONNX는 470,866,821바이트이며 같은 방식으로 중앙값 4.70ms, p95 5.94ms였다.
FP32 내보내기는 32문항 전체에서 원본 PyTorch와 같은 예측을 냈다.
다른 행은 8개 CPU 스레드의 모델 forward만 측정했다. 측정 범위가 달라 직접적인 배수 비교는 하지 않는다.
RSS는 런타임과 라이브러리까지 포함한 프로세스 메모리이며 모델 가중치 크기가 아니다.
콜드 스타트, 장시간 메모리, 다른 PC는 아직 측정하지 않았다.

환경: Windows, RTX 3080 10GB, Python 3.12.16, PyTorch 2.11.0+cu128.
GPU 학습 시간은 각각 약 36.7초 / 33.3초 / 7.9초였다. 다운로드·설치는 제외한다.
공유 PC의 다른 작업과 일부 준비 작업이 겹쳤으므로 정밀한 성능 벤치마크로 해석하지 않는다.

## 이 모델이 하는 일

`read / edit / plan / review / research / parallel / recover / clarify` 중 하나를 분류한다.
출력 문장이나 도구 호출을 생성하지 않는다. 따라서 생성 중 응답이 잘리거나 없는 에이전트 이름을 만들어내는 경로는 없다.
그러나 **오분류와 잘못된 높은 확률은 존재한다.** 무환각이나 무중단을 보장하지 않는다.

`decide()`는 런타임이 제공한 후보 목록에서 가용성과 능력을 확인한 뒤 성과·비용 순으로 한 후보를 제안한다.
낮은 확률, 모호한 요청, 병렬 계획, 복구, 가용 후보 없음은 `needs_review`로 반환한다.
어떤 응답도 실제 작업을 실행하지 않는다. 예제 후보 ID는 실제 Pado 계정과 무관하다.
권한 확인, 파일 충돌, 의존관계, 체크포인트, 중복 실행 방지, 작업 완료 판정은 이 분류기의 기능이 아니다.
현재 `dispatch.rs`의 기록이나 승인 여부를 자동으로 정답 라벨로 변환하지 않는다.

## 데이터와 신뢰도 한계

- 에이전트가 작성한 합성 한국어 원문 **64개**, 접두어 4종으로 확장한 학습 입력 **256개**.
- 학습 원문과 다른 개발 평가 문장 **32개**, 종류마다 4개. 사용자 코드·대화는 업로드하지 않았다.
- 모든 모델에 같은 데이터·seed 42·6 epochs·배치 8·학습률 3e-4·LoRA rank 8 적용.
- 생성형 백본은 q_proj/v_proj와 분류 헤드를 학습한다. 인코더는 query/value와 classifier/pooler를 학습한다.
  따라서 동일 구조의 비교가 아니라 동일한 작업·데이터·학습 예산의 초기 비교다.
- 입력은 최대 128토큰이며, 넘으면 잘라서 추론하지 않고 검토로 보낸다.
- 확률 0.8은 **보정되지 않은 실험값**이다. MiniLM FP32에서 후보 제안 가능 문항 8개 중 오답 0개,
  INT8에서 7개 중 오답 0개였지만, 작은 표본에서 안전성을 증명하지 않는다.
- Smol은 제안 가능 9개 중 3개, Qwen은 16개 중 5개가 오답이었다. 높은 softmax 확률도 보증이 아니다.
- INT8은 원래 per-tensor 방식에서 71.875%였고, per-channel 방식에서 75%였다.
  같은 개발 평가를 보고 양자화 방식을 선택했으므로 **독립 최종 테스트 성적이 아니다.**
- 실제 프로젝트 문맥, 여러 의도가 섞인 요청, 악의적 입력, 장문, 한국어 말투 변화, 실행 후 완료율은 미검증이다.
- 분류 결과에 따라 대규모 작업을 자동 실행할 단계가 아니다. 다음에는 프로젝트별로 분리한 실제 검토 데이터와
  별도 validation/test를 확보하고, 재학습·확률 보정·거절 정책을 검증해야 한다.

## 라이선스와 후보 선정

| 후보 | 확인한 조건 | 이번 처리 |
|---|---|---|
| [SmolLM2-360M](https://huggingface.co/HuggingFaceTB/SmolLM2-360M-Instruct) | Apache 2.0, 영어 중심 | 실제 학습 |
| [Qwen3-0.6B](https://huggingface.co/Qwen/Qwen3-0.6B) | Apache 2.0 | 실제 학습. 단순 텍스트 분류 아키텍처 비교 기준 |
| [다국어 MiniLM](https://huggingface.co/sentence-transformers/paraphrase-multilingual-MiniLM-L12-v2) | Apache 2.0, 다국어 문장 인코더 | 실제 학습·ONNX 변환 |
| [Qwen3.5-0.8B](https://huggingface.co/Qwen/Qwen3.5-0.8B) | Apache 2.0, 멀티모달 | 이번 실행에서는 미측정. 최신성만으로 우위 판정하지 않음 |
| [FunctionGemma 270M](https://ai.google.dev/gemma/terms) | Gemma 약관·사용 제한 전달 의무 | 기본 탑재 조건을 단순하게 하기 위해 이번 실험에서 제외 |
| [LFM2.5-1.2B](https://huggingface.co/LiquidAI/LFM2.5-1.2B-Instruct/blob/main/LICENSE) | 자체 약관·상업 이용 매출 조건 | 이번 실험에서 제외 |

코드는 저장소의 MIT 라이선스를 따른다. 베이스 모델은 Apache 2.0이며 파생 가중치 배포 시
라이선스·관련 고지·수정 표시를 유지해야 한다. `NOTICE`, `LICENSE-BASE`를 내보낸 모델에 포함했다.
원본 인코더의 sentence-embedding 기능을 그대로 제공하는 모델이 아니라, 분류 헤드를 추가해 특화한 모델이다.

## 재실행

학습용 환경과 실행용 환경을 분리한다. GPU 학습에는 환경에 맞는 PyTorch를 먼저 설치한다.
이번에는 Python 3.12 가상환경과 CUDA 12.8용 torch==2.11.0을 사용했다.

```powershell
python -m pip install -r experiments/router/export-requirements.txt
# Windows의 긴 경로를 피하고 가중치를 git 밖에 둔다.
$env:PADO_ROUTER_ARTIFACTS = "$env:USERPROFILE/.codex/models/pado-router"
python experiments/router/router.py self-test
python experiments/router/router.py baseline
python experiments/router/router.py train --model smol --epochs 6
python experiments/router/router.py train --model qwen --epochs 6
python experiments/router/router.py train --model minilm --epochs 6
python experiments/router/router.py benchmark --model minilm
python experiments/router/export.py
```

각 `result-*.json`에는 원본 모델 revision, 데이터 SHA256, 상세 오답과 측정값을 남긴다.
어댑터에는 베이스 가중치가 포함되지 않는다. PyTorch 재실행 시 해당 revision의 베이스도 필요하다.
최초 학습·다운로드 시 Hugging Face에 접속한다.

배포용 추론은 **torch/transformers 없이** ONNX Runtime·Rust tokenizers 기반 Python 시제품으로 실행된다.
모델·토크나이저 파일을 로컬에서 읽으며 네트워크 호출을 하지 않는다.

```powershell
python -m pip install -r experiments/router/runtime-requirements.txt
$env:PADO_ROUTER_ARTIFACTS = "$env:USERPROFILE/.codex/models/pado-router"
python experiments/router/local.py --benchmark
python experiments/router/local.py --precision fp32 --benchmark
python experiments/router/local.py --text '누락된 입력 검사를 넣어줘' --candidates experiments/router/candidates.example.json
```

실제 생성된 가중치: `%USERPROFILE%/.codex/models/pado-router/` 아래 모델별 어댑터와 `onnx/`. 학습된 가중치는 이 공개 저장소에 두지 않고 따로 보관한다([docs/model-weights-separation.md](../../docs/model-weights-separation.md)).
개발 환경: `%TEMP%/pado-router-venv/` (임시 경로이므로 영구 설치는 아님).
앱 기본 동작에는 아직 연결하지 않았다. 검증되지 않은 배정을 사용자의 실제 작업에 적용하지 않기 위해서다.

## 다음 채택 기준

### JEV·Kona를 참고한 다음 설계

현재 8종 분류기는 초기 기준선이다. 목표는 고정 라벨 분류를 넘어 **상태와 후보에 조건화된 판단기**다.

- [TypeSafe JEV의 공식 설명](https://typesafe.ai/blog/dont-call-it-a-decision-model)은 모델이 판단하고
  코드가 결정을 내리는 분리를 강조한다. [공식 workflow 평가](https://evals.typesafe.ai/)는
  Choice(후보 선택), Noul(참/거짓 판단), Score(기준에 따른 평가)를 조합한다.
  Pado에서는 작업·프로젝트 상태·후보의 능력을 입력하고 각 후보의 적합성과 정보 충분성을 평가하는 형태로 참고한다.
- [Logical Intelligence Kona의 공식 설명](https://logicalintelligence.com/blog/energy-based-models-for-reasoning)은
  전체 추론 경로의 품질을 평가하는 에너지 모델과 제약을 이용한 개선을 설명한다.
  Pado에서는 개별 에이전트 점수뿐 아니라 전체 배정의 충돌·의존관계·예산을 검사하는 구조로 참고한다.
  이는 Kona의 비공개 모델을 재현하거나 MiniLM을 EBM으로 변환했다는 의미가 아니다.
- 의미 해석이나 성공 확률은 학습 모델의 불확실한 추정이다. 권한·가용성·예산·파일 충돌처럼
  명시된 제약은 Rust가 검사한다. 명시된 제약 통과를 전체 작업 정답의 증명이라고 부르지 않는다.

다음 데이터 단위는 `(요청, 프로젝트 상태, 후보 능력·가용성·비용, 후보 배정, 검토된 적합도, 실행 결과)`다.
에이전트 이름을 외우지 않도록 후보 ID를 바꾸고 순서를 섞은 평가, 처음 보는 후보·프로젝트 평가를 포함한다.
가능한 배정들 사이의 pairwise 순위와 ‘충분한 정보인가’ 판정을 학습하고, 검증셋으로 확률을 보정한다.
실패·정체·부분 완료 상태도 넣어 재배정과 종료 판단을 별도로 평가한다.
학습된 점수로 후보를 정렬하되 제약을 위반하면 실행하지 않으며, 유효한 후보가 없으면 확인을 요청한다.

위 성적은 기존 8종 분류기의 결과다. 후보 조건부 순위 모델·전체 배정·실행 상태 예약은
[후속 구현](DECISION.md)에 구현·학습·검증 결과를 별도로 기록했다.

1. 실제 요청을 권한을 받아 수집·비식별화하고, 유사 문장과 같은 프로젝트가 train/test에 섞이지 않게 분리한다.
2. 복합 요청을 단일 라벨로 억지로 분류하지 않도록 다중 의도·작업 난이도·필요 능력을 별도 평가한다.
3. validation으로 확률과 거절 기준을 정한 뒤, 손대지 않은 test에서 제안 오류율과 커버리지를 함께 잰다.
4. 앱에서 먼저 관찰 모드로 실행하고, 사람의 배정과 비교한다. 이 단계에서도 모델이 직접 작업을 실행하지 않는다.
5. 권한·중복 실행 방지·상태 저장·재개는 Rust 실행기에서 검증한 뒤 자동 배정을 연결한다.
