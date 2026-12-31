//! Справка и «О программе».
use eframe::egui::{self, RichText};

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Help,
    About,
}

const KEYS: [(&str, &str); 9] = [
    ("Щелчок по тексту", "поставить указатель"),
    ("F5", "читать с предложения под указателем; во время чтения — перейти к нему"),
    ("Пробел или F6", "пауза и продолжение"),
    ("Shift+F5 или Esc", "стоп, место сохраняется"),
    ("Ctrl+O", "открыть книгу; файл можно и перетащить в окно"),
    ("Ctrl+колесо", "размер шрифта, он есть и в окошке «Вид»"),
    ("PgUp, PgDn, ↑, ↓", "листать"),
    ("Shift+щелчок", "в окне записи: отметить главы или книги подряд"),
    ("F1", "эта справка"),
];

const HELP: [(&str, &str); 10] = [
    ("Книга", "Подходят TXT, FB2 и FB2 в zip. Книга сразу готовится к чтению: ударения, «ё», числа и латиница словами, список глав. \
Обычно это несколько секунд. F5 можно нажать раньше, чтение начнётся само. Сам файл книги не меняется."),
    ("Главы", "Поиск глав рассчитан на файл с одной книгой. Сборники и собрания сочинений одним файлом не проверялись: \
они откроются, но список глав может получиться неточным."),
    ("Голос", "В списке «Голос» нажмите «Создать голос…» и выберите запись, где один человек говорит или читает по-русски. \
Программа сама найдёт лучшие 10–16 секунд, выровняет громкость и тембр и прочитает этим голосом пробную фразу. Не понравилось — «Другой вариант». \
Сама запись не меняется. Лучше всего живая запись в 44,1 или 48 кГц на несколько минут, без музыки и шума; озвучка другой программой подходит плохо.\n\
Готовые образцы лежат в папке voices, туда можно положить и свой. Готовый образец — чистая русская речь без шума и музыки, законченные фразы, \
лучше всего 10–16 секунд; WAV, FLAC, MP3 или OGG. Из более длинного берутся первые 10–16 секунд, до паузы. Копировать можно только свой голос или голос человека, который на это согласился."),
    ("Качество", "«Полное» — лучший звук. «Быстрое» примерно вдвое быстрее, для слабого компьютера и работы от батареи."),
    ("Запись в MP3", "Рядом с каждой главой видно, сколько она примерно звучит; короткие и служебные части бледнее. Отметьте главы галочками, каждая запишется в свой файл в папке output или в той, которую вы выберете. \
Записанные главы пропускаются. Недописанная глава называется .mp3.part. Записи разными голосами храните в разных папках."),
    ("Несколько книг", "Кнопка «Несколько книг…» записывает подряд все книги папки и её подпапок, например за ночь. Лишнее можно снять галочками. \
Подпапки сохраняются, у каждой книги своя папка. Не успело за ночь — запустите снова: готовые главы пропускаются. Ошибка в одной книге не мешает остальным, \
в конце виден итог. Если пропала сетевая папка, программа ждёт её до пяти минут; если кончается место на диске, останавливается. \
Из zip берётся одна книга. За один раз показывается не больше 500 книг."),
    ("Цвета и шрифт", "Кнопка «Вид»: четыре готовые темы или свои цвета текста, фона и звучащей фразы, размер шрифта."),
    ("Окно без видеокарты", "Если видеокарта или её драйвер не подходят, программа сама переходит на рисование процессором. \
Если окно пустое или искажено, включите это сами: «Вид» → «Рисовать окно без видеокарты» или файл «Запуск без видеокарты.cmd»."),
    ("Папка cache", "Здесь лежит готовое к чтению, чтобы книга в следующий раз открылась сразу. Хранятся только 40 последних книг, \
самые старые удаляются сами, поэтому папка не растёт без конца: обычно это до 50 МБ. Книги с сетевых дисков копируются \
в cache\\books, тоже не больше 40 последних. Ваши собственные файлы программа не удаляет. Папку cache можно стереть \
в любой момент, когда программа закрыта: книги подготовятся заново."),
    ("Словари", "Текстовые файлы рядом с программой, строки «что = как»: custom_stress.txt — ударения, custom_phrases.txt — замены фраз, \
custom_translit.txt — чтение латиницы, custom_speech.txt — произношение. Ударение отмечается знаком «+» перед гласной: з+амок. \
После правки откройте книгу заново; custom_speech.txt действует сразу, со следующего F5."),
];

/// Название, зачем оно здесь, лицензия и адрес.
const PARTS: [(&str, &str, &str); 11] = [
    ("Kyutai pocket-tts", "модель голоса, © Kyutai Labs, CC BY 4.0", "https://huggingface.co/kyutai/pocket-tts"),
    ("Shtorm-PocketTTS-RU v2 fast", "русский файнтюн этой модели, автор Shtorm, CC BY 4.0. Веса переведены в ONNX, часть сжата до int8",
        "https://huggingface.co/ArtShtorm/Shtorm-PocketTTS-RU"),
    ("RuVoice TTS", "правила и словари ударений, © kost-t-human, CC BY-NC-SA 4.0. Переписаны на Rust по Windows-сборке azimutspb",
        "https://github.com/kost-t-human/ruvoice-tts"),
    ("Silero Stress", "нейросети ударений, © Silero Team, MIT", "https://github.com/snakers4/silero-stress"),
    ("pymorphy3", "разбор слов, MIT", "https://github.com/no-plagiarism/pymorphy3"),
    ("OpenCorpora", "словарь русского языка, CC BY-SA", "https://opencorpora.org"),
    ("RUAccent", "список слов с «ё», MIT", "https://github.com/Den4ikAI/ruaccent"),
    ("CMUdict", "английское произношение, © Carnegie Mellon University, BSD", "https://github.com/cmusphinx/cmudict"),
    ("num2words", "образец для чисел словами, LGPL 2.1", "https://github.com/savoirfairelinux/num2words"),
    ("ONNX Runtime", "запуск модели, © Microsoft, MIT", "https://github.com/microsoft/onnxruntime"),
    ("LAME", "запись MP3, LGPL", "https://lame.sourceforge.io"),
];

/// Окно поверх книги. true — закрыть.
pub fn show(ctx: &egui::Context, tab: &mut Tab) -> bool {
    let size = ctx.content_rect().size();
    let modal = egui::Modal::new("help".into()).show(ctx, |ui| {
        ui.set_width((size.x - 80.0).clamp(300.0, 760.0));
        ui.horizontal(|ui| {
            ui.selectable_value(tab, Tab::Help, "Справка");
            ui.selectable_value(tab, Tab::About, "О программе");
        });
        ui.separator();
        ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
        egui::ScrollArea::vertical()
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
            .id_salt(*tab == Tab::Help)
            .max_height((size.y - 190.0).max(120.0))
            .auto_shrink([false, true])
            .show(ui, |ui| match tab {
                Tab::Help => help(ui),
                Tab::About => about(ui),
            });
        ui.separator();
        ui.button("Закрыть").clicked()
    });
    modal.inner || modal.should_close()
}

fn help(ui: &mut egui::Ui) {
    egui::Grid::new("keys").num_columns(2).spacing([20.0, 6.0]).show(ui, |ui| {
        for (key, what) in KEYS {
            ui.strong(key);
            ui.label(what);
            ui.end_row();
        }
    });
    for (title, text) in HELP {
        ui.add_space(10.0);
        ui.strong(title);
        ui.label(text);
    }
}

fn about(ui: &mut egui::Ui) {
    ui.label(RichText::new(concat!("Pocket-TTS Reader ", env!("CARGO_PKG_VERSION"))).heading().strong());
    ui.label("Читает книги вслух и пишет их в MP3. Работает на процессоре и без интернета.");
    ui.add_space(8.0);
    ui.label("Автор: andrei507-dev — замысел, решения и проверка на слух.");
    ui.label("Код написан вместе с Claude (Anthropic).");
    ui.hyperlink("https://github.com/andrei507-dev/pocket-tts-reader");
    ui.add_space(8.0);
    ui.strong("Лицензия");
    ui.label("CC BY-NC-SA 4.0: программой можно бесплатно пользоваться, делиться ею и менять её, если назвать авторов, \
не зарабатывать на ней и оставить переделкам ту же лицензию. У частей ниже остаются их собственные лицензии. \
Программа даётся как есть, без гарантий.");
    ui.hyperlink("https://creativecommons.org/licenses/by-nc-sa/4.0/deed.ru");
    ui.add_space(8.0);
    ui.strong("Чужой труд, без которого программы бы не было");
    for (name, what, link) in PARTS {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.hyperlink_to(name, link).on_hover_text(link);
            ui.label(format!(" — {what}."));
        });
    }
    ui.add_space(6.0);
    ui.label("Толчком к работе стал PocketTTS Android Engine (The-unknown-Shadowman). Спасибо всем!");
}
