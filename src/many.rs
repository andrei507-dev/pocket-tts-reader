//! «Записать несколько книг»: поиск книг в папке с подпапками и окошко со списком.
use crate::{
    app::duration,
    authors,
    book::Book,
    chapters, fb2,
    record::{self, Task},
    text,
};
use eframe::egui;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

/// Больше за один раз не показываем: столько не записать и за месяц.
const LIMIT: usize = 500;

/// Книга из списка.
struct Found {
    path: PathBuf,
    /// Путь внутри выбранной папки, как его видит человек.
    name: String,
    /// Папки будущих записей внутри общей и сколько глав там уже есть: обычная и с папкой автора.
    places: record::Places,
    /// Сколько в книге букв; None — ещё не посчитано.
    letters: Option<Result<usize, String>>,
    /// Книг в архиве: запишется только первая.
    inside: usize,
}

#[derive(Default)]
struct State {
    books: Vec<Found>,
    listed: bool,
    finished: bool,
    more: bool,
    free: Option<u64>,
}

pub struct Many {
    pub source: PathBuf,
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    off: HashSet<PathBuf>,
    last: usize,
}

pub enum Act {
    Start(Vec<Task>),
    Source,
    Target,
    Close,
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(|e| e.into_inner())
}

fn kind(path: &Path) -> Option<usize> {
    let ending = path.extension()?.to_string_lossy().to_lowercase();
    match ending.as_str() {
        "txt" | "fb2" => Some(1),
        "zip" => Some(fb2::books(path)).filter(|n| *n > 0),
        _ => None,
    }
}

/// Книги папки по порядку имён, затем подпапки. `skip` — папка записей. false — хватит искать.
fn walk(folder: &Path, skip: &Path, add: &mut dyn FnMut(PathBuf, usize) -> bool) -> bool {
    let mut entries: Vec<_> = std::fs::read_dir(folder).into_iter().flatten().flatten().collect();
    entries.sort_by_key(|e| e.file_name().to_string_lossy().to_lowercase());
    let is_folder = |e: &std::fs::DirEntry| e.file_type().is_ok_and(|t| t.is_dir()); // ссылки на папки не считаются: по ним можно ходить кругами
    for entry in entries.iter().filter(|e| !is_folder(e)) {
        let path = entry.path();
        if let Some(inside) = kind(&path)
            && !add(path, inside)
        {
            return false;
        }
    }
    entries.iter().filter(|e| is_folder(e)).all(|e| {
        let (path, name) = (e.path(), e.file_name());
        path == skip || name.to_string_lossy().starts_with('.') || name == crate::book::ORIGINALS || walk(&path, skip, add)
    })
}

/// Две книги не должны смешать главы в одной папке.
fn unique(folder: PathBuf, taken: &mut HashMap<PathBuf, usize>) -> PathBuf {
    let count = taken.entry(folder.to_string_lossy().to_lowercase().into()).or_default();
    *count += 1;
    if *count == 1 { folder } else { folder.with_file_name(format!("{} ({count})", folder.file_name().unwrap_or_default().to_string_lossy())) }
}

/// Папка записей книги: те же подпапки, что в библиотеке, и папка с именем книги.
fn target(inner: &Path, taken: &mut HashMap<PathBuf, usize>) -> PathBuf {
    unique(inner.with_file_name(chapters::safe_name(&chapters::title(inner), 70)), taken)
}

/// Сколько в книге букв и папка её автора.
fn measure(path: &Path) -> Result<(usize, Option<authors::Shelf>), String> {
    // Готовая глава своей папки не получает.
    let count = || Book::open(path).map(|b| (text::letters(&b.source()), b.author.filter(|_| !b.ready)));
    match std::panic::catch_unwind(count) {
        Ok(Ok((0, _))) => Err("нет текста".into()),
        Ok(Ok(known)) => Ok(known),
        Ok(Err(error)) => Err(format!("{error:#}")),
        Err(_) => Err("не читается".into()),
    }
}

fn search(source: &Path, base: &Path, state: &Mutex<State>, stop: &AtomicBool) {
    let stopped = || stop.load(Ordering::Relaxed);
    lock(state).free = record::free(base);
    let mut taken = HashMap::new();
    walk(source, base, &mut |path, inside| {
        let inner = path.strip_prefix(source).unwrap_or(&path).to_path_buf();
        let folder = target(&inner, &mut taken);
        let done = record::recorded(&base.join(&folder));
        let mut state = lock(state);
        if state.books.len() == LIMIT {
            state.more = true;
            return false;
        }
        state.books.push(Found { name: inner.to_string_lossy().into_owned(), path, places: [(folder.clone(), done), (folder, done)], letters: None, inside });
        !stopped()
    });
    let count = {
        let mut state = lock(state);
        state.listed = true;
        state.books.len()
    };
    for i in 0..count {
        if stopped() {
            return;
        }
        let (path, plain) = {
            let state = lock(state);
            (state.books[i].path.clone(), state.books[i].places[0].0.clone())
        };
        let known = measure(&path);
        let author = known.as_ref().ok().and_then(|k| k.1.as_ref());
        let folder = author.map(|a| record::with_author(base, &plain, a)).filter(|f| *f != plain).map(|f| unique(f, &mut taken));
        let place = folder.map(|f| (f.clone(), record::recorded(&base.join(&f))));
        let mut state = lock(state);
        let book = &mut state.books[i];
        book.places[1] = place.unwrap_or_else(|| book.places[0].clone());
        book.letters = Some(known.map(|k| k.0));
    }
    lock(state).finished = true;
}

fn bytes(count: f64) -> String {
    let gb = count / (1u64 << 30) as f64;
    if gb < 1.0 { format!("{:.0} МБ", gb * 1024.0) } else { format!("{gb:.1} ГБ").replace('.', ",") }
}

impl Many {
    pub fn new(source: PathBuf, base: &Path) -> Self {
        let (state, stop) = (Arc::<Mutex<State>>::default(), Arc::<AtomicBool>::default());
        let (from, base, mine, halt) = (source.clone(), base.to_path_buf(), state.clone(), stop.clone());
        std::thread::spawn(move || search(&from, &base, &mine, &halt));
        Self { source, state, stop, off: HashSet::new(), last: 0 }
    }

    /// Другая папка записей: снятые галочки остаются снятыми.
    pub fn retarget(mut self, base: &Path) -> Self {
        let mut other = Self::new(self.source.clone(), base);
        other.off = std::mem::take(&mut self.off);
        other
    }

    /// `pace` — букв в секунду при прошлых записях полного и быстрого качества, 0 — неизвестно.
    pub fn show(&mut self, ctx: &egui::Context, base: &Path, fast: &mut bool, by_author: &mut bool, pace: [f32; 2]) -> Option<Act> {
        let shared = self.state.clone();
        let state = lock(&shared);
        let books = &state.books;
        let mut act = None;
        let modal = egui::Modal::new("many".into()).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 80.0).clamp(300.0, 820.0));
            ui.heading("Записать несколько книг");
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("Другая папка…").clicked() {
                    act = Some(Act::Source);
                }
                ui.add(egui::Label::new(format!("Откуда: {}", self.source.display())).truncate());
            });
            let good = |b: &Found| !matches!(b.letters, Some(Err(_)));
            let on = |off: &HashSet<PathBuf>, b: &Found| good(b) && !off.contains(&b.path);
            ui.horizontal(|ui| {
                ui.label(format!("Отмечено книг: {} из {}", books.iter().filter(|b| on(&self.off, b)).count(), books.len()));
                if ui.button("Все").clicked() {
                    self.off.clear();
                }
                if ui.button("Ни одной").clicked() {
                    self.off = books.iter().map(|b| b.path.clone()).collect();
                }
                ui.weak(if state.finished { "Shift — подряд" } else if state.listed { "Считаю длину книг…" } else { "Ищу книги…" });
            });
            if state.more {
                ui.label(format!("Книг больше {LIMIT}, показаны первые. Выберите папку поменьше."));
            } else if state.listed && books.is_empty() {
                ui.label("Здесь нет книг TXT, FB2 или FB2 в zip.");
            }
            ui.add_space(4.0);
            let height = (ctx.content_rect().height() - 420.0).clamp(90.0, 460.0);
            let shift = ui.input(|i| i.modifiers.shift);
            let row = ui.spacing().interact_size.y.max(ui.text_style_height(&egui::TextStyle::Button) + 4.0);
            let mut touched = None;
            egui::ScrollArea::vertical().max_height(height).auto_shrink([false, true]).show_rows(ui, row, books.len(), |ui, rows| {
                for i in rows {
                    let book = &books[i];
                    let mut note = match &book.letters {
                        None => String::new(),
                        Some(Ok(letters)) => format!(" · {}", duration(record::sound(*letters))),
                        Some(Err(error)) => format!(" · не прочитана: {error}"),
                    };
                    let (folder, done) = record::place(&book.places, *by_author);
                    if *done > 0 {
                        note += &format!(" · записано глав: {done}");
                    }
                    if book.inside > 1 {
                        note += &format!(" · в архиве книг: {}, запишется первая", book.inside);
                    }
                    let mut chosen = on(&self.off, book);
                    ui.add_enabled_ui(good(book), |ui| {
                        // Высота задана явно: список рисует только видимые строки и считает их одинаковыми.
                        ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), row), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let mut line = egui::text::LayoutJob::default();
                            let font = egui::TextStyle::Button.resolve(ui.style());
                            for (part, color) in [(&book.name, ui.visuals().text_color()), (&note, ui.visuals().weak_text_color())] {
                                line.append(part, 0.0, egui::TextFormat { font_id: font.clone(), color, ..Default::default() });
                            }
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                            if ui.checkbox(&mut chosen, line).on_hover_text(format!("Запишется в {}", base.join(folder).display())).changed() {
                                touched = Some((i, chosen));
                            }
                        });
                    });
                }
            });
            if let Some((i, chosen)) = touched {
                let last = self.last.min(books.len() - 1);
                let range = if shift { i.min(last)..=i.max(last) } else { i..=i };
                for book in &books[range] {
                    if chosen { self.off.remove(&book.path); } else { self.off.insert(book.path.clone()); }
                }
                self.last = i;
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("Другая папка…").clicked() {
                    act = Some(Act::Target);
                }
                ui.add(egui::Label::new(format!("Куда: {}", base.display())).truncate());
            });
            ui.checkbox(by_author, "Раскладывать по авторам").on_hover_text(crate::app::BY_AUTHOR);
            ui.weak("Подпапки сохраняются, у каждой книги своя папка. Готовые главы пропускаются: начатое можно продолжить на следующую ночь.");
            ui.horizontal(|ui| {
                ui.label("Качество:");
                ui.selectable_value(fast, false, "Полное");
                ui.selectable_value(fast, true, "Быстрое");
                ui.weak("быстрое примерно вдвое быстрее");
            });
            let chosen: Vec<&Found> = books.iter().filter(|b| on(&self.off, b)).collect();
            let letters: usize = chosen.iter().filter_map(|b| b.letters.as_ref()?.as_ref().ok()).sum();
            let need = record::size(letters);
            let speed = pace[usize::from(*fast)];
            let time = if speed > 0.0 {
                format!("запись займёт ≈ {}", duration(Duration::from_secs_f32(letters as f32 / speed)))
            } else {
                "время записи станет видно через минуту после начала".into()
            };
            let free = state.free.map_or(String::new(), |f| format!(" (свободно {})", bytes(f as f64)));
            ui.label(format!("Звука ≈ {}, места ≈ {}{free}, {time}.", duration(record::sound(letters)), bytes((need as f64).max((1 << 20) as f64))));
            if state.free.is_some_and(|f| f < need) {
                ui.colored_label(ui.visuals().warn_fg_color, "Места может не хватить. Когда оно кончится, запись остановится, готовые главы останутся.");
            }
            if chosen.iter().any(|b| record::place(&b.places, *by_author).1 > 0) {
                ui.weak("Расчёт без учёта уже готовых глав: на самом деле нужно меньше.");
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let label = match chosen.len() {
                    0 => "Отметьте книги".into(),
                    n if state.finished => format!("Записать: {n}"),
                    _ => "Подождите…".into(),
                };
                if ui.add_enabled(!chosen.is_empty() && state.finished, egui::Button::new(label)).clicked() {
                    let task = |b: &&Found| Some(Task { path: b.path.clone(), name: b.name.clone(), folder: record::place(&b.places, *by_author).0.clone(), letters: *b.letters.as_ref()?.as_ref().ok()? });
                    act = Some(Act::Start(chosen.iter().filter_map(task).collect()));
                }
                if ui.button("Отмена").clicked() {
                    act = Some(Act::Close);
                }
                ui.weak("Компьютер не уснёт, пока идёт запись.");
            });
        });
        act.or_else(|| modal.should_close().then_some(Act::Close))
    }
}

impl Drop for Many {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn books_of_all_subfolders() {
        let root = std::env::temp_dir().join(format!("reader-many-{}", std::process::id()));
        let write = |name: &str, text: &str| {
            let path = root.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write("Б.txt", "Текст книги.");
        write("Детективы/Ночь.fb2", "<FictionBook><body><section><p>Текст.</p></section></body></FictionBook>");
        write("Детективы/Ночь.txt", "Другая книга.");
        let pair = |title: &str| format!("<FictionBook><description><title-info><author><first-name>Илья</first-name><last-name>Ильф</last-name></author></title-info></description><body><section><p>{title}</p></section></body></FictionBook>");
        write("Юмор/Стулья.fb2", &pair("Стулья."));
        write("Юмор/Телёнок.fb2", &pair("Телёнок."));
        write("Юмор/Ильф Илья/Стулья.fb2", &pair("Стулья."));
        write("записи/Юмор/Телёнок/001 - Глава.mp3", "");
        write("Детективы/обложка.jpg", "");
        write("Детективы/не книга.zip", "мусор");
        write("Пусто/пусто.txt", "");
        write("записи/старое.txt", "Не книга.");
        write("записи/Детективы/Ночь/001 - Глава.mp3", "");
        let state = Mutex::<State>::default();
        search(&root, &root.join("записи"), &state, &AtomicBool::new(false));
        let state = state.into_inner().unwrap();
        let rows: Vec<(String, String, bool, usize)> = state.books.iter()
            .map(|b| (b.name.replace('\\', "/"), b.places[0].0.to_string_lossy().replace('\\', "/"), matches!(b.letters, Some(Ok(_))), b.places[0].1)).collect();
        let row = |a: &str, b: &str, c, d| (a.to_owned(), b.to_owned(), c, d);
        assert_eq!(rows, [
            row("Б.txt", "Б", true, 0),
            row("Детективы/Ночь.fb2", "Детективы/Ночь", true, 1),
            row("Детективы/Ночь.txt", "Детективы/Ночь (2)", true, 0),
            row("Пусто/пусто.txt", "Пусто/пусто", false, 0),
            row("Юмор/Стулья.fb2", "Юмор/Стулья", true, 0),
            row("Юмор/Телёнок.fb2", "Юмор/Телёнок", true, 1),
            row("Юмор/Ильф Илья/Стулья.fb2", "Юмор/Ильф Илья/Стулья", true, 0),
        ]);
        let by_author: Vec<String> = state.books[4..].iter().map(|b| record::place(&b.places, true).0.to_string_lossy().replace('\\', "/")).collect();
        // Одинаковые книги не смешиваются, начатая продолжается на прежнем месте.
        assert_eq!(by_author, ["Юмор/Ильф Илья/Стулья (2)", "Юмор/Телёнок", "Юмор/Ильф Илья/Стулья"]);
        assert!(state.books[..4].iter().all(|b| b.places[0].0 == b.places[1].0));
        assert!(state.finished && state.free.is_some());
        std::fs::remove_dir_all(root).unwrap();
    }
}
