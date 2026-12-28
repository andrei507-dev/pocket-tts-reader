//! Окно читалки.
use crate::{
    book::{Book, Place},
    chapters::Job,
    engine::Precision,
    reader::{Event, Reader, Setup, Status},
    record,
    settings::{self, Settings},
    text,
};
use eframe::egui::{self, Color32, Key, Modifiers, Vec2};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

const TITLE: &str = "Pocket-TTS Reader";
// Цвета текста, как в Pocket-TTS Offline v.4.
const PAPER: Color32 = Color32::from_rgb(0x23, 0x23, 0x2d);
const INK: Color32 = Color32::from_rgb(0xff, 0xff, 0x7f);
const PHRASE: Color32 = Color32::from_rgb(0x2c, 0x48, 0x76);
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
    /// Папка последней записи — для кнопки «Открыть папку».
    recorded: Option<PathBuf>,
    done: Option<String>,
    closing: bool,
    /// Окно уже развёрнуто на весь экран при запуске.
    maximized: bool,
    /// Идёт подготовка книги.
    job: Option<Job>,
}

/// Окошко «Записать в MP3».
struct Ask {
    /// Вся папка, а не выбранные файлы.
    folder: bool,
    /// Выбранные файлы; сначала это открытая глава.
    picked: Vec<PathBuf>,
    chapters: Vec<PathBuf>,
    again: bool,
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

fn duration(time: Duration) -> String {
    let minutes = time.as_secs().div_ceil(60);
    if minutes < 60 { format!("{minutes} мин") } else { format!("{} ч {:02} мин", minutes / 60, minutes % 60) }
}

fn stem(path: &Path) -> String {
    path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn galley(ui: &egui::Ui, line: &str, size: f32, width: f32, mark: Option<(usize, usize)>) -> Arc<egui::Galley> {
    let font = egui::FontId::proportional(size);
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = width;
    let byte = |n: usize| line.char_indices().nth(n).map_or(line.len(), |(i, _)| i);
    let (a, b) = mark.map_or((0, 0), |(a, b)| (byte(a), byte(b)));
    for (part, background) in [(&line[..a], Color32::TRANSPARENT), (&line[a..b], PHRASE), (&line[b..], Color32::TRANSPARENT)] {
        if !part.is_empty() || line.is_empty() {
            job.append(part, 0.0, egui::TextFormat { font_id: font.clone(), color: INK, background, ..Default::default() });
        }
    }
    ui.fonts(|f| f.layout_job(job))
}

fn at(galley: &egui::Galley, column: usize) -> egui::Rect {
    galley.pos_from_ccursor(egui::text::CCursor::new(column))
}

impl App {
    pub fn new(cc: &eframe::CreationContext, root: PathBuf, settings: Settings, warning: Option<String>, open: Option<PathBuf>) -> Self {
        cc.egui_ctx.set_theme(egui::Theme::Dark);
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let fonts = std::env::var_os("WINDIR").map_or("C:\\Windows".into(), PathBuf::from).join("Fonts");
        if let Ok(data) = std::fs::read(fonts.join("segoeui.ttf")) {
            let mut set = egui::FontDefinitions::default();
            set.font_data.insert("segoe".into(), Arc::new(egui::FontData::from_owned(data)));
            set.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "segoe".into());
            cc.egui_ctx.set_fonts(set);
        }
        cc.egui_ctx.all_styles_mut(|s| {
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
            recorded: None,
            done: None,
            closing: false,
            maximized: false,
            job: None,
            settings,
            root,
        };
        app.find_voices();
        if app.model.is_none() {
            app.error = Some(format!("В папке {} нет модели с подпапкой onnx.", app.root.join("custom_models").display()));
        }
        let last = app.settings.book.as_ref().map(|b| settings::restore(&app.root, b)).filter(|p| p.is_file());
        if let Some(path) = open.or(last) {
            app.open(&path, false);
        }
        if let Some(setup) = app.setup() {
            app.reader.warm(setup);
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

    fn open(&mut self, path: &Path, from_start: bool) -> bool {
        if self.reader.recording().active {
            return false;
        }
        let path = std::path::absolute(path).unwrap_or_else(|_| path.into());
        let book = match Book::open(&path) {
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
        self.note = if book.prepared() { String::new() } else { "Текст без ударений: нажмите «Подготовить»".into() };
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

    fn prepare(&mut self) {
        if let Some(book) = &self.book {
            self.job = Some(Job::start(self.root.clone(), book.path.clone(), book.source(), book.titles.clone()));
        }
    }

    /// Окошко подготовки; готовая книга открывается с первой главы.
    fn prepare_window(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.job else { return };
        egui::Modal::new("prepare".into()).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label("Готовлю книгу к озвучиванию…");
            ui.add_space(6.0);
            ui.add(egui::ProgressBar::new(job.share()).show_percentage());
            ui.add_space(8.0);
            if ui.button("Отмена").clicked() {
                job.stop();
            }
        });
        let Some(result) = job.take() else { return };
        self.job = None;
        match result {
            Ok(Some(done)) => {
                let name = done.folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
                if self.open(&done.first, true) {
                    self.done = Some(format!("Книга готова. Файлов с главами: {}.\nПапка рядом с книгой: {name}\n\nОткрыта первая глава, F5 — читать.", done.count));
                }
                self.recorded = Some(done.folder);
            }
            Ok(None) => self.note = "Подготовка отменена".into(),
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

    /// F5: читать с предложения под указателем. Во время чтения — перейти к новому указателю.
    fn play(&mut self) {
        if self.reader.recording().active || self.reader.active() && !self.moved {
            return;
        }
        let Some(book) = &self.book else { return };
        let Some(setup) = self.setup() else {
            self.error = Some("Не выбран голос: положите образец в папку voices или выберите файл.".into());
            return;
        };
        let place = book.sentence_start(self.pointer);
        let (source, base) = book.text_from(place);
        if text::letters(&source) == 0 {
            self.note = "Дальше в файле нет текста".into();
            return;
        }
        self.pointer = place;
        (self.moved, self.phrase, self.spoken) = (false, None, None);
        self.note.clear();
        if let Err(error) = self.reader.start(setup, source, base) {
            self.reader.stop();
            self.error = Some(format!("{error:#}"));
        }
    }

    fn stop(&mut self) {
        if self.reader.active() {
            self.reader.stop();
            self.note = "Остановлено".into();
        }
        (self.phrase, self.moved) = (None, false);
    }

    fn follow(&mut self) {
        match self.reader.poll() {
            Some(Event::Failed(message)) => {
                self.phrase = None;
                self.note = "Чтение прервано ошибкой".into();
                self.error = Some(message);
            }
            Some(Event::Finished) => {
                self.phrase = None;
                self.pointer = (0, 0); // дочитанная глава в следующий раз начнётся сначала
                self.remember();
                let next = self.book.as_ref().and_then(Book::next_file).filter(|_| self.settings.next_file);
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
        if self.error.is_some() || self.ask.is_some() || self.done.is_some() || self.closing || self.job.is_some() {
            return;
        }
        let pressed = |modifiers, key| ctx.input_mut(|i| i.consume_key(modifiers, key));
        // Сначала сочетания: F5 без Shift сработала бы и на Shift+F5.
        if pressed(Modifiers::SHIFT, Key::F5) || pressed(Modifiers::NONE, Key::Escape) {
            self.stop();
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
            let raw = self.book.as_ref().is_some_and(|b| !b.prepared());
            let idle = !self.reader.active() && !self.reader.recording().active;
            if ui
                .add_enabled(raw && idle, egui::Button::new("Подготовить"))
                .on_hover_text("Расставить ударения и «ё», прочитать числа словами и разделить книгу на главы.\nСама книга не меняется, рядом появится папка «… — для озвучки».")
                .on_disabled_hover_text(if raw { "Сначала остановите чтение или запись" } else { "Нужна книга, которая ещё не подготовлена" })
                .clicked()
            {
                self.prepare();
            }
            ui.separator();
            ui.label("Голос:");
            let current = self.voice();
            let mut chosen = None;
            let mut browse = false;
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
                    browse = ui.selectable_label(false, "Другой файл…").clicked();
                });
            if let Some(path) = chosen.filter(|p| Some(p) != current.as_ref()) {
                self.settings.voice = Some(settings::store(&self.root, &path));
                self.setup_changed();
            }
            if browse {
                self.choose_voice();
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
        });
    }

    fn bottom(&mut self, ui: &mut egui::Ui) {
        let view = self.reader.view();
        let active = view.status != Status::Idle;
        ui.horizontal(|ui| {
            let jump = active && self.moved;
            let label = if jump { "▶ Читать отсюда" } else { "▶ Читать" };
            if ui.add_enabled(self.book.is_some() && (!active || jump), egui::Button::new(label)).on_hover_text("С предложения, где стоит указатель · F5").clicked() {
                self.play();
            }
            let pause = if view.status == Status::Paused { "Продолжить" } else { "Пауза" };
            if ui.add_enabled(active, egui::Button::new(pause)).on_hover_text("Пробел или F6").clicked() {
                self.reader.toggle_pause();
            }
            if ui.add_enabled(active, egui::Button::new("Стоп")).on_hover_text("Shift+F5 или Esc. Место сохраняется.").clicked() {
                self.stop();
            }
            let ready = self.book.is_some() && !active;
            if ui.add_enabled(ready, egui::Button::new("Записать в MP3…")).on_disabled_hover_text("Сначала откройте книгу и остановите чтение").clicked() {
                let current = self.book.as_ref().map(|b| b.path.clone());
                let chapters = current.as_ref().and_then(|p| p.parent()).map(record::chapters).unwrap_or_default();
                self.ask = Some(Ask { folder: false, picked: current.into_iter().collect(), chapters, again: false });
            }
            ui.checkbox(&mut self.settings.next_file, "Потом следующая глава")
                .on_hover_text("Дочитав файл, открыть следующий по имени .txt той же папки");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let state = match view.status {
                    Status::Idle => return ui.label(&self.note),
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
                ui.label(egui::RichText::new("Откройте книгу: TXT или FB2.\n\nЩелчок ставит указатель, F5 читает с этого предложения.").color(INK).size(self.settings.font))
            });
            return;
        };
        let page = &mut self.page;
        let size = self.settings.font;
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
                let height = galley(ui, &book.lines[i], size, width, None).size().y;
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
                let galley = galley(ui, book.lines.get(line).map_or("", |l| l), size, width, None);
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
                    let galley = galley(ui, line, size, width, mark(i));
                    let origin = area.min + Vec2::new(MARGIN, y);
                    if let Some(position) = response.interact_pointer_pos().filter(|p| response.clicked() && (origin.y..origin.y + height).contains(&p.y)) {
                        clicked = Some((i, galley.cursor_from_pos(position - origin).ccursor.index));
                    }
                    let caret = (self.pointer.0 == i).then(|| at(&galley, self.pointer.1).translate(origin.to_vec2()));
                    ui.painter().galley(origin, galley, INK);
                    if let Some(caret) = caret {
                        ui.painter().vline(caret.left(), caret.y_range(), egui::Stroke::new(2.0_f32, Color32::WHITE));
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

    /// Куда писать: папка записей и в ней папка книги, из которой взяты главы.
    fn record_folder(&self) -> PathBuf {
        let base = self.records();
        let picked = self.ask.as_ref().filter(|a| !a.folder).and_then(|a| a.picked.first());
        let book = picked.or(self.book.as_ref().map(|b| &b.path)).and_then(|p| p.parent()?.file_name());
        // Книга одним файлом лежит прямо в output версии v.4: своя папка ей не нужна.
        match book {
            Some(name) if name != "output" => base.join(name),
            _ => base,
        }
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
            ui.add(egui::Label::new(format!("{left} · глава {index} из {total} · {}", progress.chapter)).truncate());
        });
    }

    fn record_windows(&mut self, ctx: &egui::Context) {
        if let Some(report) = self.reader.take_report() {
            let mut message = format!("{}\nЗаписано глав: {}.", if report.stopped { "Запись остановлена." } else { "Запись закончена." }, report.written);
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
        let folder = self.record_folder();
        let (Some(ask), Some(book)) = (&mut self.ask, &self.book) else { return };
        let (mut start, mut close, mut browse, mut pick) = (None, false, false, false);
        let modal = egui::Modal::new("record".into()).show(ctx, |ui| {
            ui.set_width(560.0);
            ui.heading("Записать в MP3");
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.radio_value(&mut ask.folder, false, format!("Выбранные файлы: {}", ask.picked.len()));
                pick = ui.button("Выбрать файлы…").on_hover_text("Один или несколько: Ctrl — по одному, Shift — подряд").clicked();
            });
            if !ask.folder {
                ui.indent("picked", |ui| {
                    egui::ScrollArea::vertical().max_height(150.0).auto_shrink([false, true]).show(ui, |ui| {
                        for path in &ask.picked {
                            ui.add(egui::Label::new(stem(path)).truncate());
                        }
                    });
                });
            }
            ui.radio_value(&mut ask.folder, true, format!("Все главы папки: {}", ask.chapters.len()));
            ui.add_space(6.0);
            ui.label(format!("Куда: {}", folder.display()));
            browse = ui.button("Другая папка…").clicked();
            ui.add_space(6.0);
            let mut files = if ask.folder { ask.chapters.clone() } else { ask.picked.clone() };
            let count = files.len();
            let missing: Vec<PathBuf> = files.iter().filter(|f| !record::target(&folder, f).exists()).cloned().collect();
            if missing.len() < count {
                ui.checkbox(&mut ask.again, format!("Записать заново уже готовые: {}", count - missing.len()));
                if !ask.again {
                    files = missing;
                }
            }
            let quality = if self.settings.fast { "быстрое" } else { "полное" };
            ui.label(format!("Качество: {quality}. Компьютер не уснёт, пока идёт запись."));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let label = if files.is_empty() { "Всё уже записано".into() } else { format!("Записать: {}", files.len()) };
                if ui.add_enabled(!files.is_empty(), egui::Button::new(label)).clicked() {
                    start = Some(files);
                }
                close = ui.button("Отмена").clicked();
            });
        });
        if pick {
            let near = ask.picked.first().unwrap_or(&book.path).parent().unwrap_or(&self.root);
            let dialog = rfd::FileDialog::new().set_title("Главы для записи").set_directory(near);
            if let Some(mut files) = dialog.add_filter("Подготовленный текст", &["txt"]).pick_files() {
                record::sort(&mut files);
                (ask.picked, ask.folder) = (files, false);
            }
        } else if browse {
            if let Some(path) = rfd::FileDialog::new().set_title("Папка для записей").set_directory(self.records()).pick_folder() {
                self.settings.records = Some(settings::store(&self.root, &path));
            }
        } else if let Some(files) = start {
            self.ask = None;
            match self.setup() {
                Some(setup) => {
                    (self.phrase, self.moved, self.recorded) = (None, false, Some(folder.clone()));
                    self.note.clear();
                    self.reader.record(setup, files, folder);
                }
                None => self.error = Some("Не выбран голос: положите образец в папку voices или выберите файл.".into()),
            }
        } else if close || modal.should_close() {
            self.ask = None;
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
        } else {
            ctx.request_repaint_after(Duration::from_secs(2));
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
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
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
        self.follow();
        self.keys(ctx);
        let recording = self.reader.recording().active;
        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.add_enabled_ui(!recording, |ui| self.top(ui));
            ui.add_space(4.0);
        });
        egui::TopBottomPanel::bottom("bottom").show(ctx, |ui| {
            ui.add_space(4.0);
            if recording { self.record_row(ui) } else { self.bottom(ui) }
            ui.add_space(4.0);
        });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(PAPER)).show(ctx, |ui| self.text(ui));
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
        self.record_windows(ctx);
        self.prepare_window(ctx);
        // Пробел не должен нажимать кнопку, по которой щёлкнули мышью.
        ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
        let title = self.book.as_ref().map_or(TITLE.into(), |b| {
            let folder = b.path.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy()).unwrap_or_default();
            format!("{} — {folder} — {TITLE}", stem(&b.path))
        });
        ctx.send_viewport_cmd_to_title(title);
        self.save_later(ctx);
        ctx.request_repaint_after(if self.reader.active() || recording || self.job.is_some() { Duration::from_millis(100) } else { Duration::from_secs(1) });
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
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
