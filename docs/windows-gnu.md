# Сборка на Windows с GNU-тулчейном без MinGW

Если `cargo build` пишет `linker link.exe not found`, значит, не установлен MSVC. Есть два пути.

## Вариант 1 (рекомендуется): MSVC

Установите Visual Studio Build Tools с компонентом «Разработка классических приложений на C++»,
затем выполните `cargo build --release`.

## Вариант 2: GNU-тулчейн из rustup

```powershell
rustup toolchain install stable-x86_64-pc-windows-gnu
$gnu = "$env:USERPROFILE\.rustup\toolchains\stable-x86_64-pc-windows-gnu\lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained"
$env:PATH = "$gnu;$env:PATH"
# В self-contained нет import-библиотеки shlwapi — GNU ld умеет линковаться прямо с DLL:
New-Item -ItemType Directory -Force "$env:TEMP\gnulibs" | Out-Null
Copy-Item C:\Windows\System32\shlwapi.dll "$env:TEMP\gnulibs\"
$env:RUSTFLAGS = "-L $env:TEMP\gnulibs"
cargo +stable-x86_64-pc-windows-gnu build --release
```

`Cargo.lock` закрепляет версии `parking_lot`, `libloading`, `arboard` и `webbrowser`
без `raw-dylib`: с `raw-dylib` нужен `dlltool` вместе с ассемблером `as`, а в составе rustup их нет.
