//! Окно читалки.
use crate::{
    book::{Book, Place},
    chapters::{self, Job},
    copies,
    engine::Precision,
    help::{self, Tab},
    link::{self, Letter, Letters},
    maker::{self, Act, Maker},
    many::{self, Many},
    reader::{Event, Reader, Setup, Status, Work},
    record,
    settings::{self, Settings},
    text,
    view::{self, Colors, color},
    window::Clock,
};
use eframe::egui::{self, Color32, Key, Modifiers, RichText, Vec2};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

const TITLE: &str = "Pocket-TTS Reader";
const MARGIN: f32 = 14.0;
const VOICES: [&str; 4] = ["wav", "flac", "mp3", "ogg"];

pub struct App {
    root: PathBuf,
    settings: Settings,
    saved: Settings,
    save_at: Option<Instant>,
    reader: Reader,
    model: Option<PathBuf>,
    voices: Vec<PathBuf>,
    book: Option<Book>,
    page: Page,
    /// Указатель: отсюда F5 начинает читать.
    pointer: Place,
    /// Указатель поставлен во время чтения: не уводить его за голосом.
    moved: bool,
    phrase: Option<(usize, usize, usize)>,
    spoken: Option<(usize, usize)>,
    note: String,
    error: Option<String>,
    ask: Option<Ask>,
    /// Окошко «Записать несколько книг».
    many: Option<Many>,
    help: Option<Tab>,
    shown: bool,
    /// Открыто окошко «Вид».
    view: bool,
    /// Часы для окна, которое рисует процессор.
    pub clock: Option<Clock>,
    /// Окошко «Создать голос».
    maker: Option<Maker>,
    /// Папка последней записи — для кнопки «Открыть папку».
    recorded: Option<PathBuf>,
    done: Option<String>,
    closing: bool,
    /// Окно уже развёрнуто на весь экран при запуске.
    maximized: bool,
    /// Идёт подготовка книги.
    job: Option<Job>,
    /// F5 уже нажата: чтение начнётся, как только книга будет готова.
    waiting: bool,
    /// Глава, которая читается, в книге, открытой целиком.
    reading: usize,
    /// Книги из Сортировщика и Проводника.
    letters: Option<Letters>,
}

/// Окошко «Записать в MP3».
struct Ask {
    rows: Vec<Row>,
    /// Последняя тронутая галочка: щелчок с Shift отмечает всё до неё.
    last: usize,
    /// Прокрутить список к открытой главе.
    show: bool,
    again: bool,
}

/// Глава в этом окошке.
struct Row {
    item: record::Item,
    on: bool,
    /// Букв для голоса, 0 — неизвестно.
    letters: usize,
    minor: bool,
}

/// Прокрутка книги. Высота строк измеряется понемногу, чтобы длинная книга открывалась сразу.
#[derive(Default)]
struct Page {
    heights: Vec<f32>,
    measured: Vec<bool>,
    unmeasured: usize,
    layout: (f32, f32),
    offset: f32,
    view: f32,
    /// Куда прокрутить: место и где оно должно оказаться.
    target: Option<Target>,
}

#[derive(Clone, Copy)]
enum Target {
    /// Открыли книгу: место на треть ниже верха.
    Show(Place),
    /// Фраза [начало, конец): перелистнуть, только если не видна целиком.
    Follow(usize, usize, usize),
    By(f32),
}

fn files(folder: &Path, test: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> =
        std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| test(p)).collect();
    found.sort_by_key(|p| p.to_string_lossy().to_lowercase());
    found
}

pub(crate) const BY_AUTHOR: &str = "Папка автора, а в ней папки его книг. Автор берётся из FB2; у TXT его нет, там всё остаётся как обычно.\nНачатая книга продолжается в прежней папке.";

pub(crate) fn duration(time: Duration) -> String {
    let minutes = time.as_secs().div_ceil(60);
    if minutes < 60 { format!("{minutes} мин") } else { format!("{} ч {:02} мин", minutes / 60, minutes % 60) }
}

/// «Глава первая · 20 мин», короткие и служебные части бледнее.
fn chapter_label(name: &str, letters: usize, minor: bool) -> RichText {
    let text = if letters > 0 { format!("{name} · {}", duration(record::sound(letters))).replace(" мин", "\u{a0}мин") } else { name.into() };
    if minor { RichText::new(text).weak() } else { RichText::new(text) }
}

fn stem(path: &Path) -> String {
    path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Что можно записать: главы книги или файлы папки с готовыми главами. Отмечена открытая глава.
fn rows(book: &Book, pointer: Place) -> Vec<Row> {
    use record::{Item, Source};
    if book.chapters.is_empty() {
        let files = book.path.parent().map(record::chapters).unwrap_or_default();
        let row = |f: PathBuf| {
            let letters = std::fs::read_to_string(&f).map_or(0, |t| text::letters(&t));
            Row { on: f == book.path, letters, minor: false, item: Item { name: stem(&f), source: Source::File(f) } }
        };
        return files.into_iter().map(row).collect();
    }
    let current = book.chapter_at(pointer);
    let row = |(i, c): (usize, &crate::book::Chapter)| Row {
        item: Item { name: record::chapter_name(i, &c.name), source: Source::Text(book.chapter_text(i).0) },
        on: i == current,
        letters: c.letters,
        minor: chapters::minor(&c.name, c.letters),
    };
    book.chapters.iter().enumerate().map(row).collect()
}

fn galley(ui: &egui::Ui, line: &str, (size, colors): (f32, &Colors), width: f32, mark: Option<(usize, usize)>) -> Arc<egui::Galley> {
    let font = egui::FontId::proportional(size);
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = width;
    let byte = |n: usize| line.char_indices().nth(n).map_or(line.len(), |(i, _)| i);
    let (a, b) = mark.map_or((0, 0), |(a, b)| (byte(a), byte(b)));
    for (part, background) in [(&line[..a], Color32::TRANSPARENT), (&line[a..b], color(colors.phrase)), (&line[b..], Color32::TRANSPARENT)] {
        if !part.is_empty() || line.is_empty() {
            job.append(part, 0.0, egui::TextFormat { font_id: font.clone(), color: color(colors.ink), background, ..Default::default() });
        }
    }
    ui.fonts_mut(|f| f.layout_job(job))
}

fn at(galley: &egui::Galley, column: usize) -> egui::Rect {
    galley.pos_from_cursor(egui::text::CCursor::new(column))
}

impl App {
    pub fn new(ctx: &egui::Context, root: PathBuf, settings: Settings, warning: Option<String>, letter: Letter) -> Self {
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let fonts = std::env::var_os("WINDIR").map_or("C:\\Windows".into(), PathBuf::from).join("Fonts");
        if let Ok(data) = std::fs::read(fonts.join("segoeui.ttf")) {
            let mut set = egui::FontDefinitions::default();
            set.font_data.insert("segoe".into(), Arc::new(egui::FontData::from_owned(data)));
            set.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "segoe".into());
            ctx.set_fonts(set);
        }
        ctx.all_styles_mut(|s| {
            for (_, font) in &mut s.text_styles {
                font.size *= 1.12;
            }
            s.spacing.button_padding = Vec2::new(10.0, 5.0);
        });
        let model = files(&root.join("custom_models"), |p| p.join("onnx/flow_lm_main.onnx").is_file()).into_iter().next();
        let reader = Reader::new(root.join("runtime/onnxruntime.dll"), root.join("custom_speech.txt"), std::env::var_os("READER_SILENT").is_some());
        let mut app = Self {
            saved: settings.clone(),
            save_at: None,
            reader,
            model,
            voices: Vec::new(),
            book: None,
            page: Page::default(),
            pointer: (0, 0),
            moved: false,
            phrase: None,
            spoken: None,
            note: String::new(),
            error: warning,
            ask: None,
            many: None,
            help: None,
            shown: false,
            view: false,
            clock: None,
            maker: None,
            recorded: None,
            done: None,
            closing: false,
            maximized: false,
            job: None,
            waiting: false,
            reading: 0,
            letters: Letters::listen(&root, ctx.clone()),
            settings,
            root,
        };
        app.find_voices();
        if app.model.is_none() {
            app.error = Some(format!("В папке {} нет модели с подпапкой onnx.", app.root.join("custom_models").display()));
        }
        let last = app.settings.book.as_ref().map(|b| settings::restore(&app.root, b)).filter(|p| copies::has(&app.root, p) || p.is_file());
        if letter.book.is_some() {
            app.receive(letter);
        } else if let Some(path) = last {
            app.open_book(&path, false, true);
        }
        if !app.reader.silent {
            link::leave_address();
        }
        if let Some(setup) = app.setup() {
            app.reader.warm(setup);
        } else if app.model.is_some() {
            app.make_voice(); // первый запуск: голосов ещё нет
        }
        app
    }

    fn find_voices(&mut self) {
        self.voices = files(&self.root.join("voices"), |p| {
            p.extension().is_some_and(|e| VOICES.iter().any(|v| e.eq_ignore_ascii_case(v)))
        });
        let chosen = self.settings.voice.as_ref().map(|v| settings::restore(&self.root, v)).filter(|p| p.is_file());
        match chosen {
            Some(path) if !self.voices.contains(&path) => self.voices.push(path),
            Some(_) => {}
            None => self.settings.voice = self.voices.first().map(|v| settings::store(&self.root, v)),
        }
    }

    fn voice(&self) -> Option<PathBuf> {
        self.settings.voice.as_ref().map(|v| settings::restore(&self.root, v))
    }

    fn setup(&self) -> Option<Setup> {
        let precision = if self.settings.fast { Precision::Mixed } else { Precision::Full };
        Some(Setup { model: self.model.clone()?, voice: self.voice()?, precision })
    }

    fn setup_changed(&mut self) {
        if let Some(setup) = self.setup() {
            self.reader.change(setup);
        }
    }

    fn remember(&mut self) {
        if let Some(book) = &self.book {
            self.settings.places.insert(settings::key(&self.root, &book.path), self.pointer);
        }
    }

    /// Книга из Сортировщика или Проводника, иногда с просьбой сразу читать.
    fn receive(&mut self, letter: Letter) {
        let Some(path) = letter.book else { return };
        if self.reader.recording().active {
            self.error = Some("Идёт запись в MP3. Когда она закончится или вы её остановите, откройте книгу ещё раз.".into());
            return;
        }
        (self.ask, self.many) = (None, None);
        self.close_maker();
        let same = self.book.as_ref().is_some_and(|b| settings::key(&self.root, &b.path) == settings::key(&self.root, &path));
        if !same && !self.open(&path, false) || !letter.read {
            return;
        }
        match self.reader.view().status {
            Status::Idle => self.play(),
            Status::Paused => self.reader.toggle_pause(),
            _ => {}
        }
    }

    fn open(&mut self, path: &Path, from_start: bool) -> bool {
        self.open_book(path, from_start, false)
    }

    /// `quick` — сетевую книгу брать из копии, не дожидаясь сети.
    fn open_book(&mut self, path: &Path, from_start: bool, quick: bool) -> bool {
        if self.reader.recording().active {
            return false;
        }
        let path = std::path::absolute(path).unwrap_or_else(|_| path.into());
        let book = match copies::open(&self.root, &path, quick) {
            Ok(book) => book,
            Err(error) => {
                self.error = Some(format!("{error:#}"));
                return false;
            }
        };
        self.reader.stop();
        let place = self.settings.places.get(&settings::key(&self.root, &path)).copied();
        self.pointer = place.filter(|p| !from_start && p.0 < book.lines.len()).unwrap_or((0, 0));
        self.settings.book = Some(settings::store(&self.root, &path));
        self.note.clear();
        self.waiting = false;
        self.job = (!book.ready).then(|| Job::start(self.root.clone(), path.clone(), book.source(), book.titles.clone()));
        self.page = Page { target: Some(Target::Show(self.pointer)), ..Page::default() };
        (self.phrase, self.spoken, self.moved) = (None, None, false);
        self.book = Some(book);
        true
    }

    fn choose_book(&mut self) {
        let dialog = rfd::FileDialog::new().set_title("Книга или глава").set_directory(self.library());
        if let Some(path) = dialog.add_filter("Книги", &["txt", "fb2", "zip"]).pick_file() {
            self.take(&path);
        }
    }

    /// Книгу выбрал человек: следующую он, скорее всего, возьмёт там же.
    /// Главы, которые программа открывает сама, эту папку не меняют.
    fn take(&mut self, path: &Path) {
        if self.open(path, false)
            && let Some(folder) = self.book.as_ref().and_then(|b| b.path.parent())
        {
            self.settings.library = Some(settings::store(&self.root, folder));
        }
    }

    /// Откуда выбирать книгу: прежняя папка, а если её нет — рядом с открытой книгой.
    fn library(&self) -> PathBuf {
        let known = self.settings.library.as_ref().map(|f| settings::restore(&self.root, f)).filter(|f| f.is_dir());
        known.or_else(|| Some(self.book.as_ref()?.path.parent()?.into())).unwrap_or_else(|| self.root.clone())
    }

    /// Книга подготовилась в фоне: на экране то же самое, но теперь её можно читать.
    fn prepared(&mut self) {
        let Some(result) = self.job.as_ref().and_then(Job::take) else { return };
        self.job = None;
        let waiting = std::mem::take(&mut self.waiting);
        match result {
            Ok(mut book) => {
                book.author = self.book.take().and_then(|b| b.author);
                self.book = Some(book);
                if waiting {
                    self.play();
                }
            }
            Err(error) => self.error = Some(format!("{error:#}")),
        }
    }

    fn choose_voice(&mut self) {
        let dialog = rfd::FileDialog::new().set_title("Образец голоса").set_directory(self.root.join("voices"));
        if let Some(path) = dialog.add_filter("Звук", &VOICES).pick_file() {
            self.settings.voice = Some(settings::store(&self.root, &path));
            self.find_voices();
            self.setup_changed();
        }
    }

    fn make_voice(&mut self) {
        self.stop();
        self.maker = Some(Maker::new(self.root.join("cache").join("voice")));
    }

    fn close_maker(&mut self) {
        if let Some(maker) = self.maker.take() {
            self.reader.stop();
            maker.clear();
            if let Some(setup) = self.setup() {
                self.reader.warm(setup);
            }
        }
    }

    fn try_voice(&mut self, voice: PathBuf) {
        let Some(model) = self.model.clone() else { return };
        let precision = if self.settings.fast { Precision::Mixed } else { Precision::Full };
        if let Err(error) = self.reader.start(Setup { model, voice, precision }, maker::TRIAL.into(), 0) {
            self.reader.stop();
            self.error = Some(format!("{error:#}"));
        }
    }

    fn maker_window(&mut self, ctx: &egui::Context) {
        let status = self.reader.view().status;
        let Some(maker) = &mut self.maker else { return };
        let ready = maker.finished();
        let act = maker.show(ctx, status);
        if let Some(path) = ready {
            self.try_voice(path);
        }
        match act {
            Act::Nothing => {}
            Act::Browse => {
                self.reader.stop();
                let dialog = rfd::FileDialog::new().set_title("Запись голоса").add_filter("Звук", &VOICES);
                if let Some(path) = dialog.pick_file()
                    && let Some(maker) = &mut self.maker
                {
                    maker.open(path);
                }
            }
            Act::Play(path) => self.try_voice(path),
            Act::Stop => self.reader.stop(),
            Act::Save(path, name) => match maker::save(&path, &self.root.join("voices"), &name) {
                Ok(saved) => {
                    self.settings.voice = Some(settings::store(&self.root, &saved));
                    self.find_voices();
                    self.close_maker();
                    self.note = format!("Голос «{}» сохранён и выбран", stem(&saved));
                }
                Err(error) => self.error = Some(format!("{error:#}")),
            },
            Act::Close => self.close_maker(),
        }
    }

    /// F5: читать с предложения под указателем. Во время чтения — перейти к новому указателю.
    fn play(&mut self) {
        if self.reader.recording().active || self.reader.active() && !self.moved {
            return;
        }
        let Some(book) = &self.book else { return };
        if !book.ready {
            // После ошибки подготовки F5 пробует ещё раз.
            if self.job.is_none() {
                self.job = Some(Job::start(self.root.clone(), book.path.clone(), book.source(), book.titles.clone()));
            }
            self.waiting = true;
            return;
        }
        let place = book.sentence_start(self.pointer);
        let (source, base) = book.text_from(place);
        self.start(source, base, place);
    }

    fn start(&mut self, source: String, base: usize, place: Place) {
        let Some(setup) = self.setup() else {
            self.error = Some("Голос не выбран. В списке «Голос» вверху нажмите «Создать голос…».".into());
            return;
        };
        if text::letters(&source) == 0 {
            self.note = "Дальше нет текста".into();
            return;
        }
        self.pointer = place;
        self.reading = self.book.as_ref().map_or(0, |b| b.chapter_of(base));
        (self.moved, self.phrase, self.spoken) = (false, None, None);
        self.note.clear();
        if let Err(error) = self.reader.start(setup, source, base) {
            self.reader.stop();
            self.error = Some(format!("{error:#}"));
        }
    }

    fn stop(&mut self) {
        self.waiting = false;
        if self.reader.active() {
            self.reader.stop();
            self.note = "Остановлено".into();
        }
        (self.phrase, self.moved) = (None, false);
    }

    fn follow(&mut self) {
        let event = self.reader.poll();
        if self.maker.is_some() {
            // Звучит проба голоса, а не книга.
            if let Some(Event::Failed(message)) = event {
                self.error = Some(message);
            }
            return;
        }
        match event {
            Some(Event::Failed(message)) => {
                self.phrase = None;
                self.note = "Чтение прервано ошибкой".into();
                self.error = Some(message);
            }
            Some(Event::Finished) => {
                self.phrase = None;
                let next = self.reading + 1;
                let chapter = self.book.as_ref().and_then(|b| Some((b.chapters.get(next)?.place, b.chapter_text(next))));
                if let Some((place, (source, base))) = chapter {
                    // Указатель, поставленный во время чтения, остаётся на месте.
                    if self.settings.next_file {
                        self.start(source, base, place);
                    } else {
                        if !std::mem::take(&mut self.moved) {
                            self.pointer = place;
                        }
                        self.note = "Глава дочитана".into();
                    }
                    return;
                }
                self.pointer = (0, 0); // дочитанная глава в следующий раз начнётся сначала
                self.remember();
                let next = self.book.as_ref().filter(|b| b.chapters.is_empty()).and_then(Book::next_file).filter(|_| self.settings.next_file);
                if next.is_some_and(|path| self.open(&path, true)) {
                    self.play();
                } else {
                    self.note = "Дочитано".into();
                }
            }
            None => {}
        }
        let view = self.reader.view();
        if view.status != Status::Idle && view.letters.is_some() && view.letters != self.spoken {
            self.spoken = view.letters;
            self.phrase = view.letters.and_then(|(a, b)| self.book.as_ref()?.span(a, b));
            if let Some((line, start, end)) = self.phrase.filter(|_| !self.moved) {
                self.pointer = (line, start);
                self.page.target = Some(Target::Follow(line, start, end));
            }
        }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        if self.error.is_some() || self.ask.is_some() || self.many.is_some() || self.help.is_some() || self.maker.is_some() || self.done.is_some() || self.closing {
            return;
        }
        let pressed = |modifiers, key| ctx.input_mut(|i| i.consume_key(modifiers, key));
        // Сначала сочетания: F5 без Shift сработала бы и на Shift+F5.
        if pressed(Modifiers::SHIFT, Key::F5) || pressed(Modifiers::NONE, Key::Escape) {
            self.stop();
        }
        if pressed(Modifiers::NONE, Key::F1) {
            self.help = Some(Tab::Help);
        }
        if pressed(Modifiers::NONE, Key::F5) {
            self.play();
        }
        let space = ctx.input_mut(|i| {
            let first = i.events.iter().any(|e| matches!(e, egui::Event::Key { key: Key::Space, pressed: true, repeat: false, .. }));
            i.consume_key(Modifiers::NONE, Key::Space) && first
        });
        if space || pressed(Modifiers::NONE, Key::F6) {
            self.reader.toggle_pause();
        }
        if pressed(Modifiers::COMMAND, Key::O) && !self.reader.recording().active {
            self.choose_book();
        }
        let step = self.page.view - self.settings.font * 2.0;
        for (key, by) in [(Key::PageDown, step), (Key::PageUp, -step), (Key::ArrowDown, 60.0), (Key::ArrowUp, -60.0)] {
            if pressed(Modifiers::NONE, key) {
                self.page.target = Some(Target::By(by));
            }
        }
        let zoom = ctx.input(|i| i.zoom_delta());
        if zoom != 1.0 {
            self.settings.font = (self.settings.font * zoom).clamp(12.0, 48.0);
        }
        if let Some(path) = ctx.input(|i| i.raw.dropped_files.first().and_then(|f| f.path.clone())) {
            self.take(&path);
        }
    }

    fn top(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui.button("Открыть книгу…").on_hover_text("TXT, FB2 или FB2 в zip · Ctrl+O").clicked() {
                self.choose_book();
            }
            let current = self.book.as_ref().map_or(0, |b| b.chapter_at(self.pointer));
            let list = self.book.as_ref().map_or(&[][..], |b| &b.chapters);
            if list.len() > 1 {
                let mut chosen = None;
                ui.label("Глава:");
                egui::ComboBox::from_id_salt("chapter")
                    .width(260.0)
                    .height(600.0)
                    .truncate()
                    .selected_text(&list[current].name)
                    .show_ui(ui, |ui| {
                        // Первый показ списка: прокрутить к текущей главе.
                        let pass = ui.ctx().cumulative_pass_nr();
                        let id = egui::Id::new("chapters_shown");
                        let opened = ui.data(|d| d.get_temp::<u64>(id)).is_none_or(|last| last + 1 < pass);
                        ui.data_mut(|d| d.insert_temp(id, pass));
                        for (i, chapter) in list.iter().enumerate() {
                            // Слишком длинное имя растянуло бы список на весь экран.
                            let mut name: String = chapter.name.chars().take(70).collect();
                            if name.len() < chapter.name.len() {
                                name = format!("{}…", name.trim_end());
                            }
                            // На цвете выбранной строки бледное не видно.
                            let minor = i != current && chapters::minor(&chapter.name, chapter.letters);
                            let row = ui.selectable_label(i == current, chapter_label(&name, chapter.letters, minor));
                            if i == current && opened {
                                row.scroll_to_me(Some(egui::Align::Center));
                            }
                            if row.clicked() {
                                chosen = Some(chapter.place);
                            }
                        }
                    });
                // Отдельно от имени: длинное имя обрезается, а время должно быть видно.
                ui.label(duration(record::sound(list[current].letters))).on_hover_text("Примерно столько звучит вся глава");
                if let Some(place) = chosen {
                    self.pointer = place;
                    self.page.target = Some(Target::Show(place));
                    self.moved = self.reader.active();
                }
            }
            ui.separator();
            ui.label("Голос:");
            let current = self.voice();
            let mut chosen = None;
            let (mut browse, mut create) = (false, false);
            egui::ComboBox::from_id_salt("voice")
                .width(260.0)
                .truncate()
                .selected_text(current.as_deref().map_or("не выбран".into(), stem))
                .show_ui(ui, |ui| {
                    for path in &self.voices {
                        if ui.selectable_label(current.as_ref() == Some(path), stem(path)).clicked() {
                            chosen = Some(path.clone());
                        }
                    }
                    ui.separator();
                    create = ui.selectable_label(false, "Создать голос…").on_hover_text("Программа сама вырежет хороший образец из длинной записи").clicked();
                    browse = ui.selectable_label(false, "Готовый образец…").clicked();
                });
            if let Some(path) = chosen.filter(|p| Some(p) != current.as_ref()) {
                self.settings.voice = Some(settings::store(&self.root, &path));
                self.setup_changed();
            }
            if browse {
                self.choose_voice();
            }
            if create {
                self.make_voice();
            }
            ui.separator();
            ui.label("Качество:");
            let before = self.settings.fast;
            ui.selectable_value(&mut self.settings.fast, false, "Полное").on_hover_text("Лучший звук. Обычный выбор.");
            ui.selectable_value(&mut self.settings.fast, true, "Быстрое")
                .on_hover_text("Для слабого компьютера и работы от батареи: примерно вдвое быстрее, звук чуть хуже.");
            if before != self.settings.fast {
                self.setup_changed();
            }
            ui.separator();
            if ui.selectable_label(self.view, "Вид").on_hover_text("Цвета, размер шрифта").clicked() {
                self.view = !self.view;
            }
            if ui.button("Справка").on_hover_text("Клавиши, папки, словари и «О программе» · F1").clicked() {
                self.help = Some(Tab::Help);
            }
        });
    }

    fn bottom(&mut self, ui: &mut egui::Ui) {
        let view = self.reader.view();
        let active = view.status != Status::Idle;
        ui.horizontal(|ui| {
            let jump = active && self.moved;
            let label = if jump { "▶ Читать отсюда" } else { "▶ Читать" };
            if ui.add_enabled(self.book.is_some() && !self.waiting && (!active || jump), egui::Button::new(label)).on_hover_text("С предложения, где стоит указатель · F5").clicked() {
                self.play();
            }
            let pause = if view.status == Status::Paused { "Продолжить" } else { "Пауза" };
            if ui.add_enabled(active, egui::Button::new(pause)).on_hover_text("Пробел или F6").clicked() {
                self.reader.toggle_pause();
            }
            if ui.add_enabled(active || self.waiting, egui::Button::new("Стоп")).on_hover_text("Shift+F5 или Esc. Место сохраняется.").clicked() {
                self.stop();
            }
            let ready = self.book.as_ref().is_some_and(|b| b.ready) && !active;
            if ui.add_enabled(ready, egui::Button::new("Записать в MP3…")).on_disabled_hover_text("Нужна открытая книга. Остановите чтение и дождитесь, пока она подготовится").clicked() {
                self.ask = self.book.as_ref().map(|b| Ask { rows: rows(b, self.pointer), last: 0, show: true, again: false });
            }
            if ui.add_enabled(!active && self.job.is_none(), egui::Button::new("Несколько книг…")).on_hover_text("Записать в MP3 все книги папки с подпапками, например на ночь").on_disabled_hover_text("Остановите чтение и дождитесь, пока книга подготовится").clicked() {
                self.choose_many();
            }
            ui.checkbox(&mut self.settings.next_file, "Потом следующая глава")
                .on_hover_text("Дочитав главу, сразу читать следующую");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let state = match view.status {
                    Status::Idle => {
                        return match &self.job {
                            Some(job) => {
                                let start = if self.waiting { "Готовлю книгу, чтение начнётся само" } else { "Готовлю книгу" };
                                ui.label(format!("{start} · {:.0}%", job.share() * 100.0))
                            }
                            None => ui.label(&self.note),
                        };
                    }
                    Status::Loading => "Загрузка модели и голоса…",
                    Status::Buffering => "Готовлю следующие фразы…",
                    Status::Playing => "Чтение",
                    Status::Paused => "Пауза",
                };
                let mut line = state.to_owned();
                if let Some((index, total)) = view.number {
                    let seconds = view.played as u32;
                    line += &format!(" · фраза {index} из {total} · {}:{:02}", seconds / 60, seconds % 60);
                }
                ui.label(line)
            });
        });
    }

    fn text(&mut self, ui: &mut egui::Ui) {
        let Some(book) = &self.book else {
            ui.centered_and_justified(|ui| {
                ui.label(RichText::new("Откройте книгу: TXT или FB2.\n\nЩелчок ставит указатель, F5 читает с этого предложения.").color(color(self.settings.colors.ink)).size(self.settings.font))
            });
            return;
        };
        let page = &mut self.page;
        let size = self.settings.font;
        let colors = self.settings.colors;
        let look = (size, &colors);
        let width = ui.available_width() - 2.0 * MARGIN - 14.0;
        page.view = ui.available_height();
        if page.layout != (size, width) || page.heights.len() != book.lines.len() {
            // Новый размер шрифта или окна: сохраняем на экране ту же строку.
            if page.target.is_none() && !page.heights.is_empty() {
                let mut y = 0.0;
                let top = page.heights.iter().take_while(|h| { y += **h; y <= page.offset }).count();
                page.target = Some(self.phrase.map_or(Target::Show((top, 0)), |(l, a, b)| Target::Follow(l, a, b)));
            }
            page.layout = (size, width);
            let row = size * 1.33_f32;
            page.heights = book.lines.iter().map(|l| (l.chars().count() as f32 * size * 0.5 / width).ceil().max(1.0) * row).collect();
            page.measured = vec![false; book.lines.len()];
            page.unmeasured = 0;
        }
        // Точные высоты: порциями, не сдвигая видимый текст.
        let started = Instant::now();
        let mut top: f32 = page.heights[..page.unmeasured].iter().sum();
        while page.unmeasured < book.lines.len() && started.elapsed() < Duration::from_millis(8) {
            let i = page.unmeasured;
            if !page.measured[i] {
                let height = galley(ui, &book.lines[i], look, width, None).size().y;
                if top + page.heights[i] <= page.offset {
                    page.offset += height - page.heights[i];
                }
                page.heights[i] = height;
                page.measured[i] = true;
            }
            top += page.heights[i];
            page.unmeasured += 1;
        }
        if page.unmeasured < book.lines.len() {
            ui.ctx().request_repaint();
        }
        let mark = |line: usize| self.phrase.filter(|p| p.0 == line).map(|p| (p.1, p.2));
        if let Some(target) = page.target.take() {
            let place = |line: usize, column: usize| {
                let line = line.min(book.lines.len().saturating_sub(1));
                let galley = galley(ui, book.lines.get(line).map_or("", |l| l), look, width, None);
                let rect = at(&galley, column);
                let y: f32 = page.heights[..line].iter().sum::<f32>() + MARGIN;
                (y + rect.top(), y + rect.bottom())
            };
            page.offset = match target {
                Target::Show((line, column)) => place(line, column).0 - page.view / 3.0,
                Target::Follow(line, start, end) => {
                    let (top, bottom) = (place(line, start).0, place(line, end).1);
                    let visible = top >= page.offset && bottom <= page.offset + page.view;
                    if visible { page.offset } else { top - 4.0 }
                }
                Target::By(step) => page.offset + step,
            }
            .max(0.0);
        }
        let total: f32 = page.heights.iter().sum::<f32>() + 2.0 * MARGIN + page.view / 2.0;
        let mut clicked = None;
        let scroll = egui::ScrollArea::vertical().auto_shrink(false).vertical_scroll_offset(page.offset);
        let output = scroll.show_viewport(ui, |ui, visible| {
            let (area, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), total), egui::Sense::click());
            let mut y = MARGIN;
            for (i, line) in book.lines.iter().enumerate() {
                let height = page.heights[i];
                if y + height >= visible.top() && y <= visible.bottom() {
                    let galley = galley(ui, line, look, width, mark(i));
                    let origin = area.min + Vec2::new(MARGIN, y);
                    if let Some(position) = response.interact_pointer_pos().filter(|p| response.clicked() && (origin.y..origin.y + height).contains(&p.y)) {
                        clicked = Some((i, galley.cursor_from_pos(position - origin).index));
                    }
                    let caret = (self.pointer.0 == i).then(|| at(&galley, self.pointer.1).translate(origin.to_vec2()));
                    ui.painter().galley(origin, galley, color(colors.ink));
                    if let Some(caret) = caret {
                        ui.painter().vline(caret.left(), caret.y_range(), egui::Stroke::new(2.0_f32, colors.caret()));
                    }
                }
                y += height;
                if y > visible.bottom() {
                    break;
                }
            }
            response.on_hover_cursor(egui::CursorIcon::Text);
        });
        page.offset = output.state.offset.y;
        if let Some(place) = clicked {
            self.pointer = place;
            self.moved = self.reader.active();
        }
    }

    /// Общая папка записей.
    fn records(&self) -> PathBuf {
        self.settings.records.as_ref().map_or(self.root.join("output"), |f| settings::restore(&self.root, f))
    }

    /// Куда писать: папка записей и в ней папка книги. true — книга начата в другой папке и продолжится там.
    fn record_folder(&self) -> (PathBuf, bool) {
        let base = self.records();
        let Some(book) = &self.book else { return (base, false) };
        if !book.chapters.is_empty() {
            let name = chapters::safe_name(&chapters::title(&book.path), 70);
            // Сюда писались главы этой книги, когда она готовилась в отдельную папку.
            let earlier = base.join(format!("{name} — для озвучки"));
            if earlier.is_dir() {
                return (earlier, self.settings.by_author && book.author.is_some());
            }
            let plain = PathBuf::from(name);
            let author = book.author.as_ref().map_or_else(|| plain.clone(), |a| record::with_author(&base, &plain, a));
            let places = [plain, author].map(|f| (base.join(&f), record::recorded(&base.join(f))));
            let folder = record::place(&places, self.settings.by_author).0.clone();
            let moved = folder != places[usize::from(self.settings.by_author)].0;
            return (folder, moved);
        }
        // Книга лежит прямо в папке output: своя папка ей не нужна.
        let folder = match book.path.parent().and_then(|p| p.file_name()) {
            Some(name) if name != "output" => base.join(name),
            _ => base,
        };
        (folder, false)
    }

    fn record_row(&mut self, ui: &mut egui::Ui) {
        let progress = self.reader.recording();
        ui.horizontal(|ui| {
            if ui.button("Остановить запись").on_hover_text("Готовые главы останутся, недописанная удалится").clicked() {
                self.reader.stop_recording();
            }
            let left = match progress.left() {
                Some(time) => format!("осталось ≈ {}", duration(time)),
                None => "считаю время…".into(),
            };
            ui.add(egui::ProgressBar::new(progress.share()).desired_width(180.0).show_percentage());
            let (index, total) = progress.number;
            let mut line = left;
            if let Some((index, total, name)) = &progress.book {
                line += &format!(" · книга {index} из {total} · {name}");
            }
            if total > 0 {
                line += &format!(" · глава {index} из {total}");
            }
            ui.add(egui::Label::new(format!("{line} · {}", progress.chapter)).truncate());
        });
    }

    fn record_windows(&mut self, ctx: &egui::Context) {
        if let Some(report) = self.reader.take_report() {
            if report.pace > 0.0 {
                self.settings.pace[usize::from(self.settings.fast)] = report.pace;
            }
            let end = match () {
                () if report.stopped => "Запись остановлена.",
                () if report.broken => "Запись прервана, дальше писать не получилось.",
                () => "Запись закончена.",
            };
            let mut message = format!("{end}\nЗаписано глав: {}.", report.written);
            if !report.books.is_empty() {
                message += &format!("\n\nКниги:\n{}", report.books.join("\n"));
            }
            if !report.problems.is_empty() {
                message += &format!("\n\nНе записано:\n{}", report.problems.join("\n"));
            }
            self.done = Some(message);
        }
        if let Some(message) = &self.done {
            let modal = egui::Modal::new("done".into()).show(ctx, |ui| {
                ui.set_max_width(560.0);
                egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| ui.label(message));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Открыть папку").clicked()
                        && let Some(folder) = self.recorded.as_ref().filter(|f| f.is_dir())
                    {
                        let _ = std::process::Command::new("explorer").arg(folder).spawn();
                    }
                    ui.button("Закрыть").clicked()
                })
                .inner
            });
            if modal.inner || modal.should_close() {
                self.done = None;
            }
        }
        self.ask_window(ctx);
        self.many_window(ctx);
        if ctx.input(|i| i.viewport().close_requested()) && self.reader.recording().active && !self.closing {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.closing = true;
        } else if self.closing {
            let mut stay = !self.reader.recording().active;
            let modal = egui::Modal::new("closing".into()).show(ctx, |ui| {
                ui.label("Идёт запись. Если закрыть программу, готовые главы останутся,\nа текущую придётся записать заново.");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    stay |= ui.button("Продолжить запись").clicked();
                    if ui.button("Закрыть программу").clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
            });
            if stay || modal.should_close() {
                self.closing = false;
            }
        }
    }

    fn ask_window(&mut self, ctx: &egui::Context) {
        let (folder, moved) = self.record_folder();
        let author = self.book.as_ref().filter(|b| !b.chapters.is_empty()).and_then(|b| b.author.clone());
        let Some(ask) = &mut self.ask else { return };
        let (mut start, mut close, mut browse) = (None, false, false);
        let modal = egui::Modal::new("record".into()).show(ctx, |ui| {
            ui.set_width(560.0);
            ui.heading("Записать в MP3");
            ui.add_space(6.0);
            let done: Vec<bool> = ask.rows.iter().map(|r| record::target(&folder, &r.item.name).exists()).collect();
            ui.horizontal(|ui| {
                let marked = ask.rows.iter().filter(|r| r.on);
                let (count, letters) = marked.fold((0, 0), |(n, sum), r| (n + 1, sum + r.letters));
                let time = if letters > 0 { format!(" · {} звука", duration(record::sound(letters))) } else { String::new() };
                ui.label(format!("Отмечено глав: {count} из {}{time}", ask.rows.len()));
                for (label, on) in [("Все", true), ("Ни одной", false)] {
                    if ui.button(label).clicked() {
                        ask.rows.iter_mut().for_each(|r| r.on = on);
                    }
                }
                ui.weak("Shift — подряд");
            });
            ui.add_space(4.0);
            let shift = ui.input(|i| i.modifiers.shift);
            let height = (ctx.content_rect().height() - 360.0).clamp(120.0, 480.0);
            let mut touched = None;
            egui::ScrollArea::vertical().max_height(height).auto_shrink([false, true]).show(ui, |ui| {
                for (i, Row { item, on, letters, minor }) in ask.rows.iter_mut().enumerate() {
                    let name = if done[i] { format!("{} · записана", item.name) } else { item.name.clone() };
                    let first = ask.show && *on;
                    let row = ui.checkbox(on, chapter_label(&name, *letters, *minor));
                    if first {
                        ask.show = false;
                        ask.last = i;
                        row.scroll_to_me(Some(egui::Align::Center));
                    }
                    if row.changed() {
                        touched = Some((i, *on));
                    }
                }
            });
            if let Some((i, on)) = touched {
                if shift {
                    ask.rows[i.min(ask.last)..=i.max(ask.last)].iter_mut().for_each(|r| r.on = on);
                }
                ask.last = i;
            }
            ui.add_space(6.0);
            ui.label(format!("Куда: {}", folder.display()));
            browse = ui.button("Другая папка…").clicked();
            if let Some(author) = &author {
                ui.checkbox(&mut self.settings.by_author, format!("Раскладывать по авторам: {}", author.name)).on_hover_text(BY_AUTHOR);
                if moved {
                    ui.weak("Главы этой книги уже есть в прежней папке, новые попадут туда же.");
                }
            }
            ui.add_space(6.0);
            let ready = ask.rows.iter().zip(&done).filter(|(r, done)| r.on && **done).count();
            if ready > 0 {
                ui.checkbox(&mut ask.again, format!("Записать заново уже готовые: {ready}"));
            }
            let chosen = |(row, done): &(&Row, &bool)| row.on && (ask.again || !**done);
            let count = ask.rows.iter().zip(&done).filter(chosen).count();
            let quality = if self.settings.fast { "быстрое" } else { "полное" };
            ui.label(format!("Качество: {quality}. Компьютер не уснёт, пока идёт запись."));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let label = match count {
                    0 if ready > 0 => "Всё уже записано".into(),
                    0 => "Отметьте главы".into(),
                    _ => format!("Записать: {count}"),
                };
                if ui.add_enabled(count > 0, egui::Button::new(label)).clicked() {
                    start = Some(ask.rows.iter().zip(&done).filter(chosen).map(|(row, _)| row.item.clone()).collect::<Vec<_>>());
                }
                close = ui.button("Отмена").clicked();
            });
        });
        if browse {
            if let Some(path) = rfd::FileDialog::new().set_title("Папка для записей").set_directory(self.records()).pick_folder() {
                self.settings.records = Some(settings::store(&self.root, &path));
            }
        } else if let Some(items) = start {
            self.ask = None;
            match self.setup() {
                Some(setup) => {
                    (self.phrase, self.moved, self.recorded) = (None, false, Some(folder.clone()));
                    self.note.clear();
                    self.reader.record(setup, Work::Chapters(items), folder);
                }
                None => self.error = Some("Голос не выбран. В списке «Голос» вверху нажмите «Создать голос…».".into()),
            }
        } else if close || modal.should_close() {
            self.ask = None;
        }
    }

    fn choose_many(&mut self) {
        let start = self.many.as_ref().map_or_else(|| self.library(), |m| m.source.clone());
        if let Some(path) = rfd::FileDialog::new().set_title("Папка с книгами").set_directory(start).pick_folder() {
            self.many = Some(Many::new(path, &self.records()));
        }
    }

    fn many_window(&mut self, ctx: &egui::Context) {
        let (base, pace, fast) = (self.records(), self.settings.pace, self.settings.fast);
        let Some(window) = &mut self.many else { return };
        let act = window.show(ctx, &base, &mut self.settings.fast, &mut self.settings.by_author, pace);
        if fast != self.settings.fast {
            self.setup_changed();
        }
        match act {
            None => {}
            Some(many::Act::Close) => self.many = None,
            Some(many::Act::Source) => self.choose_many(),
            Some(many::Act::Target) => {
                if let Some(path) = rfd::FileDialog::new().set_title("Папка для записей").set_directory(&base).pick_folder() {
                    self.settings.records = Some(settings::store(&self.root, &path));
                    self.many = self.many.take().map(|m| m.retarget(&path));
                }
            }
            Some(many::Act::Start(books)) => {
                self.many = None;
                match self.setup() {
                    Some(setup) => {
                        (self.phrase, self.moved, self.recorded) = (None, false, Some(base.clone()));
                        self.note.clear();
                        self.reader.record(setup, Work::Books(books, self.root.clone()), base);
                    }
                    None => self.error = Some("Голос не выбран. В списке «Голос» вверху нажмите «Создать голос…».".into()),
                }
            }
        }
    }

    fn save_later(&mut self, ctx: &egui::Context) {
        self.remember();
        if let Some(rect) = ctx.input(|i| {
            let v = i.viewport();
            v.inner_rect.filter(|_| v.minimized != Some(true) && v.maximized != Some(true))
        }) {
            self.settings.window = Some([rect.width().round(), rect.height().round()]);
        }
        if self.settings == self.saved {
            return;
        }
        let when = *self.save_at.get_or_insert_with(|| Instant::now() + Duration::from_secs(2));
        if Instant::now() >= when {
            self.save();
        }
    }

    fn save(&mut self) {
        self.save_at = None;
        self.saved = self.settings.clone();
        if let Err(error) = self.settings.save(&self.root) {
            self.note = format!("Настройки не сохраняются: {error}");
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        // Первый кадр уже на экране.
        if !self.shown && ui.ctx().cumulative_pass_nr() >= 2 {
            self.shown = true;
            crate::window::shown(&self.root);
        }
        self.frame(ui);
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.finish();
    }
}

impl App {
    /// Один кадр окна, кто бы его ни рисовал.
    pub fn frame(&mut self, ui: &mut egui::Ui) {
        let ctx = &ui.ctx().clone();
        let colors = self.settings.colors;
        ctx.set_theme(if colors.light() { egui::Theme::Light } else { egui::Theme::Dark });
        if self.reader.silent {
            // Проверка без звука: время идёт, как при настоящем чтении.
            let step = ctx.input(|i| i.unstable_dt).min(1.0);
            self.reader.pull((step * crate::audio::RATE as f32) as usize);
        }
        // Не with_maximized: окно создаётся скрытым, и Windows оставляет ему прежний размер.
        if !self.maximized && ctx.cumulative_pass_nr() > 0 {
            self.maximized = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
        }
        if let Some(letter) = self.letters.as_ref().and_then(Letters::last) {
            if ctx.input(|i| i.viewport().minimized) == Some(true) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            self.receive(letter);
        }
        self.prepared();
        self.follow();
        self.keys(ctx);
        let recording = self.reader.recording().active;
        egui::Panel::top("top").show_inside(ui, |ui| {
            ui.add_space(4.0);
            ui.add_enabled_ui(!recording, |ui| self.top(ui));
            ui.add_space(4.0);
        });
        egui::Panel::bottom("bottom").show_inside(ui, |ui| {
            ui.add_space(4.0);
            if recording { self.record_row(ui) } else { self.bottom(ui) }
            ui.add_space(4.0);
        });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(color(colors.paper))).show_inside(ui, |ui| self.text(ui));
        if let Some(message) = self.error.clone() {
            let modal = egui::Modal::new("error".into()).show(ctx, |ui| {
                ui.set_max_width(520.0);
                ui.label(message);
                ui.add_space(8.0);
                ui.button("Понятно").clicked()
            });
            if modal.inner || modal.should_close() {
                self.error = None;
            }
        }
        if self.error.is_none() && self.help.as_mut().is_some_and(|tab| help::show(ctx, tab)) {
            self.help = None;
        }
        if self.error.is_none() && self.help.is_none() {
            self.maker_window(ctx);
        }
        if self.view {
            view::show(ctx, &mut self.settings, &mut self.view);
        }
        self.record_windows(ctx);
        // Пробел не должен нажимать кнопку, по которой щёлкнули мышью.
        if self.maker.is_none() && self.many.is_none() && !self.view {
            ctx.memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
            });
        }
        let title = self.book.as_ref().map_or(TITLE.into(), |b| {
            let folder = b.path.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy()).unwrap_or_default();
            format!("{} — {folder} — {TITLE}", stem(&b.path))
        });
        ctx.send_viewport_cmd_to_title(title);
        self.save_later(ctx);
        let delay = if self.reader.active() || recording || self.job.is_some() || self.maker.is_some() || self.many.is_some() { Duration::from_millis(100) } else { Duration::from_secs(1) };
        match &self.clock {
            Some(clock) => clock.after(delay),
            None => ctx.request_repaint_after(delay),
        }
    }

    pub fn finish(&mut self) {
        self.reader.stop();
        self.reader.stop_recording();
        self.remember();
        self.save();
        // Даём записи убрать недописанный файл.
        let started = Instant::now();
        while self.reader.recording().active && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

trait Title {
    fn send_viewport_cmd_to_title(&self, title: String);
}

impl Title for egui::Context {
    /// Команда окну уходит, только когда заголовок изменился: иначе окно перерисовывалось бы без конца.
    fn send_viewport_cmd_to_title(&self, title: String) {
        let id = egui::Id::new("title");
        if self.data(|d| d.get_temp::<String>(id)).as_ref() != Some(&title) {
            self.data_mut(|d| d.insert_temp(id, title.clone()));
            self.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
    }
}
