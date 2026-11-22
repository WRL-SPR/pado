# 공개 전: 라우터 가중치 브랜치 떼어 내기

저장소를 공개(public)하기 **직전에** 관리자가 직접 하는 절차예요. 라우터 실험의 학습된 가중치는 공개 저장소에 두지 않고 비공개 저장소에 따로 보관하기로 했어요(2026-11-22 결정).

## 지금 상태 (2026-11-22 확인)

- 가중치는 `model/engine-v3` 브랜치 하나에만 있어요. 커밋 `4c1b346`("Preserve trained Pado router model snapshots with Git LFS")이 `models/` 아래 248개 파일을 더했고, `*.onnx`, `*.safetensors`, `tokenizer.json`은 Git LFS로 올라가 있어요.
- `main`과 다른 브랜치, PR 참조(`refs/pull/*`)에는 이 커밋이 없어요. `main`의 히스토리에도 `models/`는 없어요.
- 기반 모델은 모두 Apache-2.0이에요: `Qwen/Qwen3-0.6B`, `HuggingFaceTB/SmolLM2-360M-Instruct`, `sentence-transformers/paraphrase-multilingual-MiniLM-L12-v2`. 어댑터 폴더(`qwen`, `smol`, `minilm`, `candidate-ranker` 등)에는 LICENSE와 수정 고지가 빠져 있어요. 비공개로 옮긴 뒤 언젠가 배포한다면 그때 채워요.

> 브랜치를 지워도 GitHub의 LFS 저장소에 올라간 파일은 남아요. 저장소 소유자가 LFS 파일을 직접 지우는 방법은 없고, 저장소를 지우거나 GitHub 지원팀에 요청해야 해요. 그래서 4단계가 필요해요.

## 1. 비공개 저장소로 옮기기

```powershell
# 새 비공개 저장소
gh repo create WRL-SPR/pado-models --private --description "Pado router weights (private)"

# 가중치 브랜치와 LFS 파일을 모두 받은 복사본
git clone --no-checkout https://github.com/WRL-SPR/pado.git pado-models-move
cd pado-models-move
git fetch origin model/engine-v3:model/engine-v3
git lfs fetch origin model/engine-v3

# 비공개 저장소로: 브랜치와 LFS 파일
git remote add private https://github.com/WRL-SPR/pado-models.git
git push private model/engine-v3:main
git lfs push --all private model/engine-v3
```

## 2. 옮긴 것 확인하기

```powershell
git clone https://github.com/WRL-SPR/pado-models.git pado-models-check
cd pado-models-check
git lfs fsck                       # 모든 LFS 파일이 받아지고 해시가 맞는지
git lfs ls-files | Measure-Object  # 원래 브랜치의 LFS 파일 수와 같은지
git rev-parse HEAD                 # 원래 브랜치 끝 커밋과 같은지
```

원래 브랜치 끝 커밋은 `git ls-remote https://github.com/WRL-SPR/pado.git refs/heads/model/engine-v3`로 봐요. 다르면 여기서 멈춰요.

## 3. 공개 저장소에서 브랜치 지우기

```powershell
git push https://github.com/WRL-SPR/pado.git --delete model/engine-v3
```

그리고 이 커밋을 품은 참조가 남지 않았는지 확인해요.

```powershell
git clone --mirror https://github.com/WRL-SPR/pado.git pado-mirror-check
cd pado-mirror-check
git for-each-ref --contains 4c1b346 2>$null   # 아무것도 나오지 않아야 해요
git rev-list --all -- models | Select-Object -First 1   # 아무것도 나오지 않아야 해요
```

`4c1b346`을 품은 PR이나 태그가 나오면 그 참조도 정리해요. 지금은 없어요.

## 4. GitHub에 남은 것 지우기

브랜치를 지워도 커밋 `4c1b346`은 GitHub의 가비지 컬렉션 전까지 주소로 열리고, LFS 파일은 저장소 저장 공간에 계속 남아요. 공개하기 전에 [GitHub Support](https://support.github.com/contact)에 다음을 요청해요.

- 저장소: `WRL-SPR/pado`
- 요청: 브랜치 `model/engine-v3`(커밋 `4c1b346`)를 지웠으니 가비지 컬렉션을 돌리고 캐시된 보기를 지워 달라, 그리고 이 커밋이 가리키던 Git LFS 객체를 지워 달라.

답을 기다리기 어렵다면, 대신 깨끗한 저장소를 새로 만들어 `main`만 옮겨 공개하는 방법도 있어요. 다만 이슈, PR, 별, 설정이 따라오지 않아요.

## 5. 지워졌는지 확인하기

```powershell
# 커밋이 더 열리지 않아야 해요 (404 또는 422)
gh api repos/WRL-SPR/pado/commits/4c1b346

# LFS 파일 하나를 물어서 없다고 나와야 해요
# (oid와 size는 pado-models-check에서 `git lfs ls-files -l`로 하나 골라요)
$body = '{"operation":"download","transfers":["basic"],"objects":[{"oid":"<oid>","size":<size>}]}'
$body | curl.exe -s -u "x:$(gh auth token)" -X POST --data-binary "@-" `
  -H "Accept: application/vnd.git-lfs+json" -H "Content-Type: application/vnd.git-lfs+json" `
  https://github.com/WRL-SPR/pado.git/info/lfs/objects/batch
# 응답의 objects[0]에 "error"(code 404)가 있어야 해요. "actions"의 download 주소가 오면 아직 남아 있어요
# (2026-11-22에 head.safetensors로 물어보니 download 주소가 왔어요: 지금은 남아 있어요)
```

## 6. 문서 정리

- [experiments/router/README.md](../experiments/router/README.md)의 "실제 생성된 가중치"는 관리자 PC의 경로를 말해요. 가중치는 공개 저장소에 없고 비공개 저장소에 있다는 문장이 이미 들어 있어요. 비공개 저장소 이름은 공개 문서에 적지 않아요.
- 루트 `README.md`, `README.en.md`는 가중치를 말하지 않아요. 고칠 것이 없어요.
- 이 절차를 마치면 이 문서의 "지금 상태"를 마친 날짜와 결과로 바꿔요.
