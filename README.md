<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/brand/logo-dark.svg">
  <img src="docs/brand/logo-light.svg" width="280" alt="VRCLT">
</picture>

**Перевод голоса для VRChat и Discord**

[![Сборка](https://img.shields.io/github/actions/workflow/status/hellpr1ck/VRCLT_RU/build.yml?branch=main&label=build)](https://github.com/hellpr1ck/VRCLT_RU/actions)
[![Лицензия MIT](https://img.shields.io/badge/license-MIT-2ea8e6)](LICENSE)
[![Windows x64](https://img.shields.io/badge/Windows-x64-2ea8e6)](https://github.com/hellpr1ck/VRCLT_RU/releases)

[Скачать для Windows](https://github.com/hellpr1ck/VRCLT_RU/releases/latest) · [Инструкции](https://github.com/hellpr1ck/VRCLT_RU/wiki) · [Изменения](CHANGELOG.md)

![Консоль VRCLT](docs/images/native-console-en.png)

</div>

# VRCLT

Программа для двустороннего перевода речи в VRChat и Discord. Переведённая речь воспроизводится на выбранном Windows-аудиоустройстве (в том числе Voicemeeter), а текст может отправляться в VRChat OSC Chatbox. Речь собеседников выводится русскими субтитрами на компьютере и в SteamVR. Сессия перевода запускается вручную кнопкой **Начать**.

## Подключения

| Сервис | Назначение | Бесплатный режим |
|---|---|---|
| [Voice Kit](https://ttsapi.ru/account) | Распознавание речи и TTS | Free: 30 минут STT и 10 000 символов TTS в месяц; без потоковой обработки |
| [Google Translate](https://github.com/hua1995116/google-translate-open-api) | Перевод текста | Неофициальный веб-интерфейс без ключа; Google может ограничивать автоматические запросы |
| [MyMemory](https://mymemory.translated.net/doc/usagelimits.php) | Дополнительный перевод | Без ключа, до 5 000 символов в сутки анонимно |
| [LibreTranslate (public mirror)](https://github.com/LibreTranslate/LibreTranslate) | Дополнительный перевод | Бесплатные community-hosted mirrors; доступность не гарантируется |

**Рекомендуемая связка:** Voice Kit STT → Google Translate → MyMemory → LibreTranslate → Argos (локально). При HTTP-ошибке, лимите, пустом или невалидном ответе приложение автоматически пробует следующий переводчик; Argos запускается только при выборе локального режима или переходе на него как на резерв. Для озвучки отдельно выберите Voice Kit, Kokoro или Piper. LibreTranslate использует бесплатные публичные mirrors, включая российский endpoint https://translate.lotigara.ru/translate; они поддерживаются сторонними владельцами, поэтому доступность не гарантируется.


## Полностью локальный режим

Для работы без отправки аудио в облачные сервисы выберите:

- **STT:** Whisper tiny — локальное распознавание с автоопределением языка и пунктуацией. Общая модель около 78 МБ. CPU runtime компактный; NVIDIA CUDA runtime около 702 МБ и требует совместимого драйвера (551.61+). Выбери CPU или CUDA и установи нужный движок в **Сервисы**. Файлы хранятся рядом с VRCLT.exe в `data/models/whisper`.
- **Перевод:** Argos Translate — автономный перевод предложений. Для него нужны Python-пакет `argostranslate` и языковые пары. Управление Argos пока выполняется отдельно; его кнопки войдут в общий менеджер локальных компонентов.
- **TTS:** Kokoro или Piper — локальная озвучка. Сначала выберите язык, затем конкретный голос и установите только его; русские голоса исключены. Текущая ONNX-сборка Kokoro предлагает 28 английских голосов (США/Великобритания). Piper получает каталог моделей с разных языков и показывает качество голоса и дополнительные варианты диктора, если модель многоголосая. Файлы располагаются рядом с VRCLT.exe в `data/models/tts`. Для установки требуется Python с pip: Kokoro — 3.10–3.13, Piper — 3.9–3.13.

Для установки Argos (пока вручную) в PowerShell:

```powershell
python -m pip install argostranslate
argospm update
argospm install translate-ru_en
argospm install translate-en_ru
```

Whisper и Argos распознают и переводят локально после установки соответствующих файлов. Kokoro и Piper озвучивают локально, если выбранный голос установлен. Whisper не отправляет аудио в Voice Kit. Микрофонная речь переводится только при уверенном определении русского языка; иностранная речь пропускается. Для субтитров захватывается только звук выбранного приложения. Во время загрузки модели или голоса в **Сервисах** отображается прогресс установки.

## Быстрый запуск

1. Откройте **Сервисы** и выберите STT, переводчик, голос Voice Kit и озвучку.
2. Выберите Google Translate без ключа либо MyMemory. Для локального режима выберите Whisper tiny и нажмите установку CPU или CUDA в разделе **Сервисы**; Argos пока устанавливается отдельно. Для локальной озвучки выберите Kokoro или Piper, язык и один голос, затем нажмите **Установить выбранный голос**. Kokoro сейчас поддерживает только английские голоса; для остальных доступных языков используйте Piper. Ключ Voice Kit нужен только для облачного STT/TTS.
3. Выберите свой русский микрофон и Windows-устройство вывода TTS. Для Voicemeeter выберите его виртуальный Input/endpoint, затем настройте Voicemeeter и микрофон VRChat/Discord вручную.
4. Выберите приложение для субтитров. Микрофонная речь автоматически проверяется на язык: русская переводится на выбранный язык, английская и любая другая пропускается без перевода. Whisper локально определяет язык и расставляет пунктуацию; Voice Kit делает это в облаке. Канал субтитров по-прежнему захватывает только звук выбранного приложения и переводит распознанную речь на русский.
5. Нажмите **Начать**. После запуска приложения сессия не стартует сама.

VB-CABLE не устанавливается и не требуется для переведённого TTS. Устройство вывода можно выбрать вручную; текстовый режим/OSC Chatbox остаются отдельными возможностями.

## VR-интерфейс

В SteamVR доступны панель управления, меню на запястье и субтитры поверх игры. Панели можно перемещать и изменять их размер. Перевод также поддерживает отправку текста через VRChat OSC Chatbox.

## Шумоподавление

Дополнительно можно включить DeepFilterNet3 на CPU. По умолчанию обработка речи не требует отдельной тяжёлой модели на GPU.

## Сборка

Нужны Rust stable MSVC, Visual Studio C++ Build Tools, CMake и libclang.

```powershell
./scripts/build_native.ps1 -Test
./scripts/package_release.ps1 -SkipBuild
```

## Лицензия

[MIT](LICENSE). Лицензии сторонних компонентов находятся в [licenses](licenses) и отображаются в окне **О программе**. Piper устанавливается отдельным локальным Python-пакетом под GPL-3.0; он не встраивается в бинарный файл VRCLT. Модели Kokoro распространяются под Apache-2.0. VRCLT — независимый проект, не связанный с VRChat, Discord или Valve.
