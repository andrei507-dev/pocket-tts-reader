//! Текст книги из FB2 и FB2 в zip: абзац — строка с отступом, заголовки отдельными строками,
//! сноски собраны в конце. Файл книги только читается.
use std::collections::HashSet;
use std::io::Read;
use std::path::Path;

use anyhow::{Context, Result, bail};
use roxmltree::{Document, Node, ParsingOptions};

use crate::authors::Author;
use crate::prep::util::{group, rx, sub};

pub struct Fb2 {
    pub text: String,
    /// Заголовки глав и сносок по порядку, как они стоят в тексте.
    pub titles: Vec<String>,
    /// Подзаголовки: заменяют главы, если других заголовков нет.
    pub subtitles: Vec<String>,
    pub authors: Vec<Author>,
}

pub fn is_fb2(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("fb2") || e.eq_ignore_ascii_case("zip"))
}

/// Сколько книг FB2 в архиве.
pub fn books(path: &Path) -> usize {
    let archive = std::fs::File::open(path).ok().and_then(|f| zip::ZipArchive::new(f).ok());
    archive.map_or(0, |a| a.file_names().filter(|n| n.as_ref().is_ok_and(|n| n.to_lowercase().ends_with(".fb2"))).count())
}

/// Больше книга в архиве не бывает.
const LIMIT: u64 = 200 << 20;

pub fn read(path: &Path) -> Result<Fb2> {
    let open = || format!("Не открывается {}", path.display());
    let data = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
        let mut archive = zip::ZipArchive::new(std::fs::File::open(path).with_context(open)?).with_context(open)?;
        let names = archive.file_names().filter_map(|n| n.ok().map(|n| n.into_owned())).collect::<Vec<_>>();
        let name = names.into_iter().find(|n| n.to_lowercase().ends_with(".fb2")).context("В архиве нет файла .fb2.")?;
        let mut data = Vec::new();
        archive.by_name(&name)?.take(LIMIT + 1).read_to_end(&mut data).with_context(open)?;
        if data.len() as u64 > LIMIT {
            bail!("Файл в архиве слишком большой.");
        }
        data
    } else {
        std::fs::read(path).with_context(open)?
    };
    convert(&decode(&data))
}

rx!(ENCODING, r#"\A\s*<\?xml[^>]*encoding\s*=\s*["']([^"']+)"#);

/// Кодировка: метка в начале файла, затем то, что написано в самом XML.
fn decode(data: &[u8]) -> String {
    let head = String::from_utf8_lossy(&data[..data.len().min(200)]).into_owned();
    let named = ENCODING.captures(&head).ok().flatten().and_then(|m| encoding_rs::Encoding::for_label(group(&m, 1).as_bytes()));
    named.unwrap_or(encoding_rs::UTF_8).decode(data).0.into_owned()
}

rx!(ENTITY, r"&(?!(?:amp|lt|gt|quot|apos|#\d+|#x[0-9a-fA-F]+);)([A-Za-z][A-Za-z0-9]*;)?");

rx!(INLINE, r"</?(?:strong|emphasis|style|strikethrough|sub|sup|code)(?:\s[^<>]*)?/?>");
rx!(STRAY, r"<(?!/?(?:body|section|title|p|subtitle|empty-line|v|poem|stanza|epigraph|cite|text-author|date|annotation|a|image|table|tr|td|th)(?:\s[^<>]*)?/?>|!--)");

/// Книга с испорченной разметкой: картинки и начертание не нужны, а лишние «<» — это просто текст: «<...>».
fn rebuilt(text: &str) -> Option<String> {
    let start = text.find("<body")?;
    let end = text.rfind("</body>")? + "</body>".len();
    let body = sub(&INLINE, text.get(start..end)?, |_| String::new());
    Some(format!("{}{}</FictionBook>", &text[..start], sub(&STRAY, &body, |_| "&lt;".into())))
}

/// Частые ошибки книг из интернета: «&» без «amp;» и имена HTML вроде «&nbsp;».
fn repaired(text: &str) -> String {
    sub(&ENTITY, text, |m| {
        let known = match group(m, 1) {
            "nbsp;" => "\u{a0}", "mdash;" => "—", "ndash;" => "–", "laquo;" => "«", "raquo;" => "»", "hellip;" => "…",
            "ldquo;" => "“", "rdquo;" => "”", "bdquo;" => "„", "lsquo;" => "‘", "rsquo;" => "’", "shy;" => "\u{ad}",
            "copy;" => "©", "deg;" => "°", "eacute;" => "é", "egrave;" => "è", "ouml;" => "ö", "uuml;" => "ü", "auml;" => "ä",
            other => return format!("&amp;{other}"),
        };
        known.into()
    })
}

fn squeeze(text: &str) -> String {
    text.replace('\u{ad}', "").split([' ', '\t', '\r', '\n', '\u{a0}', '\u{2009}', '\u{202f}']).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

struct Writer {
    notes: HashSet<String>,
    lines: Vec<String>,
    titles: Vec<String>,
    subtitles: Vec<String>,
}

fn attribute<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes().find(|a| a.name() == name).map(|a| a.value())
}

fn named(node: Node, names: &[&str]) -> bool {
    node.is_element() && names.contains(&node.tag_name().name())
}

impl Writer {
    /// Ссылка на сноску — в тексте не нужна.
    fn is_note(&self, node: Node) -> bool {
        named(node, &["a"])
            && (attribute(node, "type") == Some("note")
                || attribute(node, "href").is_some_and(|h| self.notes.contains(h.trim_start_matches('#'))))
    }

    fn inline(&self, node: Node, out: &mut String) {
        for child in node.children() {
            if child.is_text() {
                out.push_str(child.text().unwrap_or(""));
            } else if child.is_element() && !self.is_note(child) && !named(child, &["image"]) {
                self.inline(child, out);
            }
        }
    }

    fn words(&self, node: Node) -> String {
        let mut out = String::new();
        self.inline(node, &mut out);
        squeeze(&out)
    }

    fn line(&mut self, text: &str) {
        if !text.is_empty() {
            self.lines.push(format!("    {text}"));
        }
    }

    fn blank(&mut self) {
        if self.lines.last().is_some_and(|l| !l.is_empty()) {
            self.lines.push(String::new());
        }
    }

    fn paragraph(&mut self, node: Node) {
        let text = self.words(node);
        if text.matches('*').count() >= 3 && text.chars().all(|c| c == '*' || c == ' ') {
            self.blank();
            self.line("* * *");
            self.blank();
        } else {
            self.line(&text);
        }
    }

    fn block(&mut self, node: Node) {
        match node.tag_name().name() {
            _ if !node.is_element() => {}
            "subtitle" => {
                self.subtitles.extend(Some(self.words(node)).filter(|t| t.contains(char::is_alphanumeric)));
                self.paragraph(node);
            }
            "p" | "text-author" | "v" | "date" => self.paragraph(node),
            "empty-line" => self.blank(),
            "title" => {
                self.blank();
                node.children().filter(|c| named(*c, &["p"])).for_each(|p| self.paragraph(p));
                self.blank();
            }
            kind @ ("section" | "epigraph" | "cite" | "poem" | "stanza" | "annotation") => {
                if kind == "section" {
                    self.blank();
                    let title = node.children().find(|c| named(*c, &["title"])).and_then(|t| t.children().find(|c| named(*c, &["p"])));
                    self.titles.extend(title.map(|p| self.words(p)).filter(|t| t.contains(char::is_alphanumeric)));
                }
                node.children().for_each(|c| self.block(c));
                if ["epigraph", "stanza", "poem"].contains(&kind) {
                    self.blank();
                }
            }
            "table" => {
                for row in node.children().filter(Node::is_element) {
                    let cells: Vec<String> = row.children().filter(Node::is_element).map(|c| self.words(c)).filter(|c| !c.is_empty()).collect();
                    self.line(&cells.join("; "));
                }
            }
            _ => {}
        }
    }

    fn footnote(&mut self, section: Node) {
        let label = section.children().find(|c| named(*c, &["title"]));
        let number = label.map(|l| l.children().filter(Node::is_element).map(|p| self.words(p)).collect::<Vec<_>>().join(" ")).unwrap_or_default();
        let inside_label = |n: Node| label.is_some_and(|l| n.parent() == Some(l));
        let mut texts: Vec<String> = section.descendants()
            .filter(|c| named(*c, &["p", "v"]) && !inside_label(*c))
            .map(|c| self.words(c))
            .filter(|t| !t.is_empty())
            .collect();
        if let Some(first) = texts.first_mut().filter(|_| !number.is_empty()) {
            *first = format!("{number}. {first}");
        }
        texts.iter().for_each(|t| self.line(t));
    }
}

/// Авторы книги, а не файла и не перевода.
fn authors(root: Node) -> Vec<Author> {
    fn inner<'a, 'b>(node: Node<'a, 'b>, name: &str) -> Option<Node<'a, 'b>> {
        node.children().find(|c| named(*c, &[name]))
    }
    let text = |node: Node, name: &str| inner(node, name).map(|n| squeeze(&n.descendants().filter(Node::is_text).filter_map(|t| t.text()).collect::<String>())).unwrap_or_default();
    let info = inner(root, "description").and_then(|d| inner(d, "title-info"));
    let found = info.into_iter().flat_map(|i| i.children().filter(|c| named(*c, &["author"])));
    found.map(|a| Author { first: text(a, "first-name"), last: text(a, "last-name"), nick: text(a, "nickname") }).collect()
}

fn convert(source: &str) -> Result<Fb2> {
    let options = || ParsingOptions { allow_dtd: true, ..Default::default() };
    let (fixed, plain);
    let document = match Document::parse_with_options(source, options()) {
        Ok(d) => d,
        Err(error) => {
            fixed = repaired(source);
            match Document::parse_with_options(&fixed, options()) {
                Ok(d) => d,
                Err(_) => {
                    plain = rebuilt(&fixed).unwrap_or_default();
                    match Document::parse_with_options(&plain, options()) {
                        Ok(d) => d,
                        Err(_) => bail!("Файл FB2 повреждён: {error}"),
                    }
                }
            }
        }
    };
    let bodies: Vec<Node> = document.root_element().children().filter(|c| named(*c, &["body"])).collect();
    if bodies.is_empty() {
        bail!("В файле нет текста книги.");
    }
    // Сноски узнаём по имени раздела, а без имени — по ссылкам на него из текста.
    let links: HashSet<&str> = bodies[0].descendants().filter(|n| named(*n, &["a"])).filter_map(|a| attribute(a, "href")?.strip_prefix('#')).collect();
    let is_notes = |b: Node| match attribute(b, "name").map(str::to_lowercase) {
        Some(name) if ["note", "comment", "примеч", "сноск"].iter().any(|n| name.contains(n)) => true,
        _ => {
            let ids: Vec<&str> = b.children().filter(|c| named(*c, &["section"])).filter_map(|s| attribute(s, "id")).collect();
            b != bodies[0] && !ids.is_empty() && ids.iter().filter(|id| links.contains(**id)).count() * 2 > ids.len()
        }
    };
    let (extra, main): (Vec<Node>, Vec<Node>) = bodies.iter().partition(|b| is_notes(**b));
    let notes = extra.iter().flat_map(|b| b.descendants()).filter_map(|e| attribute(e, "id").map(str::to_owned)).collect();
    let mut w = Writer { notes, lines: Vec::new(), titles: Vec::new(), subtitles: Vec::new() };
    for body in if main.is_empty() { &bodies[..1] } else { &main } {
        body.children().for_each(|c| w.block(c));
        w.blank();
    }
    for body in extra {
        w.blank();
        let title = body.children().find(|c| named(*c, &["title"]))
            .map(|t| t.children().filter(|c| named(*c, &["p"])).map(|p| w.words(p)).collect::<Vec<_>>().join(" "))
            .filter(|t| t.chars().any(|c| matches!(c, 'а'..='я' | 'А'..='Я' | 'ё' | 'Ё')))
            .unwrap_or_else(|| "Примечания".into());
        w.line(&title);
        w.blank();
        w.titles.push(title);
        body.children().filter(|c| named(*c, &["section"])).for_each(|s| w.footnote(s));
    }
    while w.lines.last().is_some_and(|l| l.is_empty()) {
        w.lines.pop();
    }
    if w.lines.is_empty() {
        bail!("В файле нет текста книги.");
    }
    Ok(Fb2 { text: w.lines.join("\n") + "\n", titles: w.titles, subtitles: w.subtitles, authors: authors(document.root_element()) })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOOK: &str = r##"<?xml version="1.0" encoding="utf-8"?>
<FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0" xmlns:l="http://www.w3.org/1999/xlink"><description><title-info><author><first-name> Анна </first-name><last-name>Литвинова</last-name></author><translator><last-name>Нет</last-name></translator></title-info><document-info><author><nickname>scan</nickname></author></document-info></description>
<body><section><title><p>Глава 1</p></title><p>Том&nbsp;& <emphasis>Джер</emphasis>ри<a l:href="#n1" type="note">[1]</a>.</p><p>***</p><p>Конец.</p></section></body>
<body name="notes"><title><p>Notes</p></title><section id="n1"><title><p>1</p></title><p>Мышь.</p></section></body></FictionBook>"##;

    #[test]
    fn broken_entities_scenes_and_notes() {
        let book = convert(BOOK).unwrap();
        assert_eq!(book.text, "    Глава 1\n\n    Том & Джерри.\n\n    * * *\n\n    Конец.\n\n    Примечания\n\n    1. Мышь.\n");
        assert_eq!(book.titles, ["Глава 1", "Примечания"]);
        assert_eq!(book.authors, [Author { first: "Анна".into(), last: "Литвинова".into(), nick: String::new() }]);
    }

    #[test]
    fn damaged_markup_and_unnamed_notes() {
        let book = convert(r##"<FictionBook xmlns:l="x"><body><section><title><p>Один</p></title><p><strong>Он <ИЗ МЫСЛЕЙ> <...></p></strong><p>Уж<? вот<a l:href="#n1">1</a>.</p></section></body><body><section id="n1"><title><p>1</p></title><p>Мышь.</p></section></body><binary id="a">мусор</b"##).unwrap();
        assert_eq!(book.text, "    Один\n\n    Он <ИЗ МЫСЛЕЙ> <...>\n    Уж<? вот.\n\n    Примечания\n\n    1. Мышь.\n");
        assert_eq!(book.titles, ["Один", "Примечания"]);
    }

    #[test]
    fn encoding_is_taken_from_the_file() {
        let (data, ..) = encoding_rs::WINDOWS_1251.encode("<?xml version=\"1.0\" encoding=\"windows-1251\"?><a>Ночь</a>");
        assert!(decode(&data).contains("Ночь"));
    }
}
