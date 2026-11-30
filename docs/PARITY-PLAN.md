# План: функциональный паритет с IntelliJ IDEA и совместимость с плагинами

Цель: та же функциональность и тот же рабочий процесс, что в IntelliJ IDEA, но в 5–10 раз меньше памяти.
Если нужна совместимость с плагинами IntelliJ, она подключается **опционально**: тогда и память тратится только при включении.

## 0. Исходные данные

**Эталон:** IntelliJ IDEA Ultimate 2025.3 (build 253.28294.334), установлена на этом ПК.
- 151 встроенный плагин, 141 jar в `lib/`, 4 ГБ на диске.
- `-Xmx2048m` по умолчанию, на практике 1–3 ГБ RAM.

**Ferrite сейчас:** ~73 МБ RAM, бинарник ~4 МБ. Что уже есть — в [PLAN.md](../PLAN.md), этап 1.

### Как изучаем IntelliJ (законно)

| Источник | Что даёт | Можно? |
|---|---|---|
| **intellij-community** на GitHub (Apache 2.0) | Исходники платформы: редактор, PSI, Java-анализ, инспекции, рефакторинги, отладчик, Maven/Gradle, Git | **Да**, это главный справочник по поведению |
| **JetBrains/rd** (Apache 2.0) | Протокол связи «тонкий клиент ↔ backend» | Да |
| **Fernflower** (Apache 2.0) | Декомпилятор `.class` из IntelliJ | Да, можно встроить как sidecar |
| **kotlin-lsp** от JetBrains (open source) | Kotlin-поддержка через LSP | Да |
| Запуск установленной IDEA и наблюдение «чёрным ящиком» | Поведение UI, горячие клавиши, замеры RAM для сравнения | Да |
| Метаданные плагинов (`plugin.xml`) из Marketplace | Какие точки расширения реально используются (для приоритизации совместимости) | Да, это только метаданные |
| Декомпиляция и reverse engineering **Ultimate** (`productCode: IU`) | — | **Нет.** EULA JetBrains это запрещает. Плагин `reverse-engineer-anything` к IDEA Ultimate не применяем |

Почти всё нужное есть в открытом коде, поэтому реверс не требуется.
Ultimate-функции (Spring, Database, JS/TS, HTTP Client, UML…) реализуем по публичной документации и по поведению, без изучения их кода.

## 1. Каталог функций IntelliJ и статус в Ferrite

Обозначения: ✅ есть · 🟡 частично · ⬜ нет · **U** — только в Ultimate.

### 1.1 Ядро редактора и IDE
| Функция IntelliJ | Ferrite | Этап |
|---|---|---|
| Редактор, подсветка, номера строк, автоотступ | ✅ | — |
| Rope-буфер, огромные файлы, виртуальный рендер строк | ⬜ | Ф0 |
| Мультикурсор, column selection, Extend Selection (Ctrl+W), дублирование строки, перемещение строк | ⬜ | Ф0 |
| Сворачивание кода (folding), парные скобки, sticky lines, indent guides | ⬜ | Ф0 |
| Search Everywhere (Shift Shift), Find Action (Ctrl+Shift+A), Recent Files (Ctrl+E) | ⬜ | Ф0 |
| Поиск и замена в файле и проекте с regex (Ctrl+F/R, Ctrl+Shift+F/R) | 🟡 поиск по проекту | Ф0 |
| Tool windows (прикрепление, плавающие, сплиты редактора), New UI-раскладка | 🟡 | Ф0 |
| Настройки (Settings) с поиском, схемы шрифтов и цветов, keymaps (IntelliJ/Eclipse/VS/NetBeans) | 🟡 | Ф0 |
| Local History | ⬜ | Ф0 |
| Встроенный терминал | ⬜ | Ф0 |
| EditorConfig, Code Style | ⬜ | Ф2 |

### 1.2 Понимание Java-кода (сердце IntelliJ)
| Функция | Ferrite | Этап |
|---|---|---|
| Ошибки до запуска | ✅ (синтаксис + javac) | — |
| Индекс символов проекта, JDK и библиотек (jar, src.zip) | ⬜ | Ф1 |
| Go to Class/File/Symbol (Ctrl+N, Ctrl+Shift+N, Ctrl+Alt+Shift+N) | ⬜ | Ф1 |
| Точный Go to Declaration/Implementation, Find Usages (Alt+F7), Highlight Usages | 🟡 эвристика | Ф1 |
| Type/Call/Method Hierarchy, File Structure (Ctrl+F12) | 🟡 структура | Ф1 |
| Типизированное автодополнение (по типу выражения, после `.`), Smart Completion, Postfix (`.var`, `.for`, `.if`) | 🟡 по словам | Ф1 |
| Parameter Info (Ctrl+P), Quick Doc (Ctrl+Q), Inlay hints | ⬜ | Ф1 |
| Инспекции (в IntelliJ их ~1000 для Java) и Quick Fix по Alt+Enter: импорт, создание метода/поля, cast… | ⬜ | Ф2 |
| Optimize Imports, Reformat Code (Ctrl+Alt+L), Generate (Alt+Insert: getters/equals/toString/конструкторы) | ⬜ | Ф2 |
| Рефакторинги: Rename, Move, Extract Method/Variable/Constant/Field/Parameter, Inline, Change Signature, Safe Delete… (~40) | ⬜ | Ф2 |
| Анализ потока данных (nullability, всегда-true условия), Structural Search & Replace | ⬜ | Ф2 |
| Live Templates, File Templates | 🟡 встроенные шаблоны | Ф2 |

### 1.3 Сборка, запуск, тесты, отладка
| Функция | Ferrite | Этап |
|---|---|---|
| Запуск main, консоль, stdin | ✅ | — |
| Импорт модели Maven/Gradle: модули, зависимости, source sets, синхронизация | 🟡 запуск команд | Ф3 |
| Run Configurations (Application, JUnit, Maven, Gradle, Remote JVM), gutter-иконки ▶ | ⬜ | Ф3 |
| JUnit 4/5, TestNG: дерево тестов, повтор упавших | ⬜ | Ф3 |
| Coverage (JaCoCo) | ⬜ | Ф3 |
| Отладчик: точки останова (условные, логирующие), шаги, Variables/Watches, Evaluate (Alt+F8), HotSwap, Stream Debugger | ⬜ | Ф4 |
| Профайлер (async-profiler, JFR), Decompiler (.class), Bytecode Viewer | ⬜ | Ф4 |

### 1.4 VCS
| Функция | Ferrite | Этап |
|---|---|---|
| Git: статус в дереве, изменения в gutter, commit, push/pull, ветки, rebase, cherry-pick, stash | ⬜ | Ф5 |
| Diff и трёхсторонний merge, Annotate (blame), Log с графом | ⬜ | Ф5 |
| GitHub/GitLab: Pull/Merge Requests, ревью | ⬜ | Ф5 |
| Mercurial, SVN, Perforce | ⬜ | Ф9 |

### 1.5 Языки и форматы
| Язык | Как делаем | Этап |
|---|---|---|
| Kotlin | kotlin-lsp (JetBrains, open source) + tree-sitter | Ф6 |
| Groovy, Gradle DSL | tree-sitter + groovy-language-server | Ф6 |
| XML, JSON, YAML, TOML, Markdown (с превью), properties, shell, proto, SQL-подсветка | tree-sitter + LSP (lemminx, yaml-ls, taplo, marksman…) | Ф6 |
| HTML/CSS/JS/TS/React/Vue/Angular **U** | tree-sitter + typescript-language-server, vscode-css/html | Ф8 |
| TextMate-бандлы | Нативно (syntect) | Ф6 |

### 1.6 Фреймворки и инструменты (в основном **U**)
| Функция | Как делаем | Этап |
|---|---|---|
| Lombok | Своя поддержка в анализаторе (генерация членов) / lombok-агент для JDT LS | Ф2 |
| Spring/Spring Boot **U** | Spring Tools Language Server (open source) | Ф8 |
| Jakarta EE, JPA/Hibernate, Micronaut, Quarkus **U** | LSP или собственные модули после Spring | Ф9 |
| Database Tools / SQL **U** | Свой клиент + JDBC-sidecar | Ф8 |
| HTTP Client (`.http`) **U** | Нативно на Rust (формат открыт) | Ф8 |
| Docker, Kubernetes | CLI + API | Ф8 |
| UML-диаграммы классов **U** | Из своего индекса | Ф9 |
| Settings Sync, локализация, Features Trainer, Remote Dev/WSL/SSH | Свои реализации | Ф9 |
| AI (ML-ранжирование, Full Line) | Опционально, локальная модель или API | Ф9 |

## 2. Архитектура понимания кода (главное решение)

Есть три варианта:

| Вариант | Глубина | RAM | Срок до пользы |
|---|---|---|---|
| **A. Свой анализатор Java на Rust** (парсер, индекс, разрешение имён, типы, инспекции) | Растёт постепенно | **Минимум** (индекс на диске, mmap) | Долго |
| **B. Eclipse JDT LS через LSP** (EPL, open source) | Сразу: дополнение, рефакторинги, quick-fix, форматтер | +300–600 МБ, пока включён | Быстро |
| **C. Headless IntelliJ Community как backend** | Максимальная, совпадает с IntelliJ | +1–2 ГБ | Средне |

**Решение: гибрид A + B, C — только для плагинов (раздел 3).**
- **Быстрый путь (A, всегда включён, на Rust).** Инкрементальный парсинг (tree-sitter-java), чтение `.class`/jar/`jmod`/`ct.sym`, индекс на диске.
  Покрывает навигацию, Go to Class, Find Usages, структуру, типизированное автодополнение по известным типам и базовые инспекции.
- **Глубокий путь (B, по умолчанию «по требованию»).** JDT LS запускается для рефакторингов, сложных quick-fix и форматирования и выгружается после простоя.
  Режимы в настройках: «Лёгкий» (только A + javac), «Полный» (A + B постоянно).
- javac-проверку (уже есть) оставляем как эталон ошибок компиляции.

## 3. Совместимость с плагинами IntelliJ

### Почему «просто запустить плагин» нельзя
Плагин IntelliJ — это jar для JVM. Он программирует против **IntelliJ Platform API**: тысячи классов, сотни точек расширения, PSI, VFS, индексы, Swing UI.
Для такого плагина нужна сама платформа IntelliJ. Переписать её API на Rust 1-в-1 нереально.
Поэтому совместимость делаем **уровнями**:

| Уровень | Какие плагины | Как | Стоимость RAM |
|---|---|---|---|
| **L1. Декларативные** | Темы UI (`*.theme.json`), цветовые схемы (`*.icls`), keymaps, Live/File Templates, TextMate-бандлы, code style | Ferrite открывает `.zip`/`.jar` плагина, читает `plugin.xml` и ресурсы, применяет нативно. **Без JVM** | 0 |
| **L2. Плагины-обёртки над протоколами** | Языковые плагины на LSP, отладчики на DAP, внешние форматтеры/линтеры | Нативные LSP/DAP-клиенты Ferrite + адаптер-манифест (какой сервер запускать) | Только сам сервер |
| **L3. Полные code-плагины** | Всё остальное (инспекции на PSI, tool windows, свои языки) | **Compat-backend:** отдельный процесс с headless IntelliJ Platform из intellij-community (Apache 2.0) с установленными плагинами. Связь по протоколу rd (как JetBrains Remote Development: тонкий клиент + backend). Ferrite получает от backend подсветки, инспекции, дополнение, actions; Swing-окна плагинов backend показывает сам | +1–2 ГБ, **только когда включён** |
| **L4. Свои плагины Ferrite** | Новые расширения | WASM (wasmtime): изоляция, лимит памяти, любые языки (Rust, Kotlin/Wasm, AssemblyScript) | Минимум |

**Ограничения, о которых честно предупреждаем:**
- Плагины, завязанные на **Ultimate** (Spring, Database, JS и т.п.), на Community-платформе не работают. Лицензия не позволяет запускать Ultimate-модули вне IntelliJ.
- Устанавливать платные плагины Marketplace можно только с лицензией их автора.
- В L3 UI плагинов выглядит «по-интеллиджевски» (Swing), а не как остальной Ferrite.

### Как выбираем, что поддержать первым
Скрипт-исследование (Ф7.0) скачивает метаданные топ-300 плагинов Marketplace: только `plugin.xml`, без кода.
Он считает, какие точки расширения используются чаще всего и сколько плагинов закрывается уровнями L1/L2 без JVM.
Ожидание: заметная доля популярных плагинов — это темы, схемы, keymaps и LSP-обёртки, то есть L1/L2.

## 4. Этапы

Размеры: S — дни, M — 1–3 недели, L — 1–2 месяца, XL — квартал и больше (для одного разработчика с Claude).

| Этап | Содержание | Размер | Критерий готовности |
|---|---|---|---|
| **Ф0. Платформа IDE** | Rope (`ropey`) + tree-sitter, виртуальный рендер; система Actions + keymap IntelliJ по умолчанию; Search Everywhere; tool windows и сплиты; Settings с поиском; folding, мультикурсор, Extend Selection; Local History; терминал (`alacritty_terminal`) | L | Файл на 50 МБ открывается < 1 с и < 150 МБ RAM; все горячие клавиши из таблицы IntelliJ Default keymap для этих функций совпадают |
| **Ф1. Java-индекс на Rust** | Чтение class/jar/jmod/ct.sym, src.zip-javadoc; дисковый индекс (mmap, `fst`); разрешение имён и типов (подмножество JLS); Go to Class/Symbol, Find Usages, иерархии, Parameter Info, Quick Doc, типизированное дополнение, postfix | XL | На проекте ~1 млн строк индексация в фоне, RAM IDE < 250 МБ; Find Usages совпадает с IntelliJ на эталонном наборе ≥ 95% |
| **Ф2. Инспекции, quick-fix, рефакторинги** | JDT LS по требованию; Alt+Enter; Reformat/Optimize Imports/Generate; Rename/Move/Extract/Inline/Change Signature; Lombok; Live/File Templates; EditorConfig | XL | Топ-30 инспекций и топ-15 рефакторингов IntelliJ (по частоте использования) работают на тестовом корпусе |
| **Ф3. Сборка и тесты** | Импорт Maven (effective-pom) и Gradle (Tooling API sidecar); модули и classpath; Run Configurations, gutter ▶; JUnit/TestNG-дерево; JaCoCo | L | Spring PetClinic (Maven) и проект на Gradle multi-module импортируются, тесты запускаются из gutter |
| **Ф4. Отладчик** | JDWP-клиент на Rust (спецификация открыта); точки останова всех типов, Variables/Watches, Evaluate через компиляцию выражения, HotSwap; Decompiler (Vineflower/Fernflower sidecar), Bytecode viewer, профайлер (async-profiler/JFR) | XL | Сценарии отладки из чек-листа (≈40 действий) повторяют поведение IntelliJ |
| **Ф5. VCS** | Git (`gix` + git CLI): gutter-изменения, commit-панель, ветки, log-граф, diff/merge, blame; GitHub/GitLab PR | L | Полный цикл «ветка → правки → commit → push → PR → merge-конфликт» без выхода из IDE |
| **Ф6. Другие языки** | Общий LSP-клиент; Kotlin (kotlin-lsp), Groovy, XML/JSON/YAML/TOML/Markdown/properties/shell/proto; TextMate | L | Подсветка, ошибки, дополнение и навигация для каждого языка из списка |
| **Ф7. Плагины** | 7.0 исследование EP; L1-загрузчик; L2-адаптеры LSP/DAP; L4 WASM API; L3 compat-backend (headless intellij-community + rd) | XL | L1: темы и схемы из Marketplace применяются; L3: 5 выбранных open-source code-плагинов работают через backend |
| **Ф8. Инструменты уровня Ultimate** | HTTP Client, Database (JDBC sidecar), Spring Tools LS, Docker/Kubernetes, веб-языки | XL | — |
| **Ф9. Полировка** | Settings Sync, локализации, Features Trainer, remote/WSL/SSH, Hg/SVN/Perforce, UML, AI, инсталлятор, автообновление | L | — |

**Порядок:** Ф0 → Ф1 → Ф2 и Ф3 параллельно → Ф5 → Ф4 → Ф7 (L1/L2 можно начать раньше, сразу после Ф0) → Ф6 → Ф8 → Ф9.

## 5. Бюджет памяти (держим тестами в CI)

| Сценарий | Ferrite (цель) | IntelliJ (ориентир) |
|---|---|---|
| Пустое окно | < 60 МБ | ~600–800 МБ |
| Проект 100 тыс. строк, режим «Лёгкий» | < 150 МБ | 1–1,5 ГБ |
| Проект 1 млн строк, «Лёгкий» | < 300 МБ | 2–3 ГБ |
| + JDT LS («Полный») | + 300–600 МБ | — |
| + compat-backend для плагинов L3 | + 1–2 ГБ | — |

Короткоживущие процессы (javac-проверка, сборка) в бюджет не входят.

## 6. Как проверяем паритет

1. **Чек-лист паритета.** Таблица действий IntelliJ: меню, горячие клавиши, инспекции, рефакторинги. По каждому — статус и ссылка на тест. Источники — документация JetBrains и наблюдение за установленной IDEA.
2. **Эталонный корпус.** Открытые проекты (Spring PetClinic, Guava, JUnit 5, Apache Commons). На них сравниваем результаты Find Usages, ошибок и рефакторингов с IntelliJ, запущенной рядом.
3. **Замеры** RAM, времени старта и индексации на каждом PR.

## 7. Что не делаем
- Не копируем логотипы, иконки, название и фирменный стиль JetBrains.
- Не декомпилируем и не реверсим IntelliJ IDEA Ultimate и платные плагины.
- Не запускаем Ultimate-модули вне IntelliJ.
