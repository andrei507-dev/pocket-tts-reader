# Лицензии чужих частей

Программа целиком — CC BY-NC-SA 4.0, текст в `../LICENSE`. Эти части сохраняют свои лицензии:

| Часть | Где | Лицензия |
|---|---|---|
| Kyutai pocket-tts, © Kyutai Labs | модель голоса, `custom_models` | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) |
| Shtorm-PocketTTS-RU v2 fast, автор Shtorm | русский файнтюн, `custom_models`; переведён в ONNX, часть сжата до int8 | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) |
| RuVoice TTS, © kost-t-human; Windows-сборка — azimutspb | `src/prep/accent.rs`, `src/prep/rules.rs`, `data/dicts`; переписано на Rust | CC BY-NC-SA 4.0, `../LICENSE` |
| Словари АОТ (aot.ru) | `data/stress/morph.bin`, в составе RuVoice TTS | LGPL, `LGPL-2.1.txt` |
| Silero Stress, © Silero Team | `data/stress/silero_stress.safetensors`, `silero_ru.json`, `ngrams.txt` | MIT, `silero-stress-MIT.txt` |
| pymorphy3 | разбор слов, `src/prep/morph.rs` | MIT, `pymorphy3-MIT.txt` |
| OpenCorpora | словарь, `data/morph` | [CC BY-SA 3.0](https://creativecommons.org/licenses/by-sa/3.0/) |
| RUAccent | `data/stress/yo_words.txt` | MIT, `RUAccent-MIT.txt` |
| CMUdict, © Carnegie Mellon University | `data/cmudict` | BSD, `../data/cmudict/LICENSE` |
| num2words, © Savoir-faire Linux | таблицы числительных, `src/prep/spell.rs` | LGPL 2.1, `LGPL-2.1.txt` |
| LAME | запись MP3, встроен через `mp3lame-encoder` | LGPL, `LGPL-2.1.txt` |
| ONNX Runtime, © Microsoft | `runtime` | MIT, `../runtime/ONNX-Runtime-LICENSE.txt` |
| Microsoft Visual C++ Runtime, © Microsoft | `msvcp140*.dll`, `vcruntime140*.dll` в архиве программы, без изменений | условия Microsoft для распространяемых файлов Visual Studio |
| Fluent UI System Icons, © Microsoft | основа значка, `assets` | MIT |

Библиотеки Rust перечислены в `../Cargo.toml` и `../Cargo.lock`, у каждой своя свободная лицензия.
