# TAK 뷰어

`.tak`과 `.takm`의 마커와 움직임을 3D로 살펴보는 Windows와 macOS 프로그램이에요. 주석을 달려면 `.takm` 사본을 만들어 사용해요. 파일 읽기 성공은 Motive와의 호환성이나 동등한 동작을 검증했다는 뜻이 아니에요.

아직 사용 허가 조건(라이선스)을 정하지 않았어요.

## 설치와 빌드

Windows 64비트에서는 [최신 버전](https://github.com/Rukkha1024/tak-viewer/releases/latest)에서
`tak_viewer-windows-x64.zip`을 받아 압축을 풀고 `tak_viewer.exe`를 실행해요.
함께 들어 있는 `THIRD-PARTY-NOTICES.txt`에 사용한 프로그램과 자료의 이용 조건이 있어요.

### 소스 코드로 직접 만들기

Windows에서 Git, Rust와 Cargo, Microsoft C++ 빌드 도구의 **C++를 사용한 데스크톱 개발**을 설치해요. 저장소는 ZIP 대신 `git clone`으로 받아요.

프로그램을 업데이트하려면 `빌드.cmd`를 더블클릭해요. 현재 브랜치의 추적 대상으로부터 `git pull --ff-only`로 최신 코드를 받은 뒤 실행 파일을 빌드해요. 업데이트에 실패하면 빌드를 중단해요. 로컬 수정과 충돌하거나 브랜치 이력이 갈라졌다면 Git 오류를 먼저 해결해야 해요. 실행 중인 뷰어는 그대로 유지되므로, 완료 후 새 실행 파일을 열어요.

최신 코드를 받지 않고 현재 소스만 빌드하려면 다음 명령을 사용해요.

```powershell
cargo build --release --locked
```

`빌드.cmd`의 기본 결과는 `%LOCALAPPDATA%\tak_viewer\target_public\release\tak_viewer.exe`예요. 위 Cargo 명령은 별도 설정이 없다면 `target\release\tak_viewer.exe`를 만들어요. 처음 실행은 의존 도구를 내려받으므로 시간이 걸릴 수 있어요.

macOS 설치 방법은 [맥용 빌드와 설치](docs/macos.md)를 보세요.

## 사용

프로그램을 열고 파일을 선택하거나 창에 끌어 놓아요. 여러 파일과 마커 그래프, 힘판 데이터를 살펴볼 수 있어요. 조작법과 명령은 [뷰어 사용법](tak_viewer/README.md)을 보세요.

`.takm`을 만들 때 카메라 기록만 빼고 다른 데이터는 보존하도록 설계했어요. 주석은 `.takm` 안에 저장돼요. 자세한 구조와 제한은 [TAKM 파일 형식](docs/takm.md)을 보세요. `.takm`의 Motive 호환성은 검증하지 않았어요.

## 문서와 검사

- [구조와 캡처 경로](docs/architecture.md)
- [화면 디자인과 참고 자료](docs/design.md)
- [읽기와 계산 부분](tak_core/README.md)
- [변경 사항](CHANGELOG.md)

자동 검사는 저장소 폴더에서 `cargo test --workspace --locked`로 실행해요.
