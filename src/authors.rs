//! Имя папки автора: «Литвиновы Анна и Сергей», «Ильф Илья, Петров Евгений», «Сборники».
use std::path::{Component, Path};

#[derive(Default, Debug, Clone, PartialEq)]
pub struct Author {
    pub first: String,
    pub last: String,
    pub nick: String,
}

/// Папка автора и имена всех авторов книги.
#[derive(Debug, Clone, PartialEq)]
pub struct Shelf {
    pub name: String,
    people: Vec<String>,
}

const MANY: &str = "Сборники";

impl Author {
    fn name(&self) -> String {
        let name = format!("{} {}", self.last, self.first);
        let name = name.trim();
        if name.is_empty() { self.nick.trim().into() } else { name.into() }
    }
}

/// «Литвинова» → «литвинов»: так видно, что фамилия общая.
fn family(last: &str) -> String {
    let last = last.to_lowercase();
    for (ending, male) in [("ская", "ский"), ("цкая", "цкий"), ("ова", "ов"), ("ева", "ев"), ("ёва", "ёв"), ("ина", "ин"), ("ына", "ын")] {
        if let Some(start) = last.strip_suffix(ending).filter(|s| s.chars().count() > 1) {
            return format!("{start}{male}");
        }
    }
    last
}

/// Общая фамилия двоих: «Литвиновы», «Стругацкие», а «Дяченко» и «Кинг» не меняются.
fn plural(a: &str, b: &str) -> Option<String> {
    let male = family(a);
    if male.is_empty() || male != family(b) {
        return None;
    }
    // Буквы берём из настоящей фамилии: в ней верные заглавные.
    let same: String = a.chars().take(male.chars().count()).collect();
    if male.ends_with("ский") || male.ends_with("цкий") {
        return Some(same.chars().take(male.chars().count() - 2).chain("ие".chars()).collect());
    }
    // Короткие «Грин» и «Лин» чаще чужие.
    let ours = male.chars().count() > 4 && ["ов", "ев", "ёв", "ин", "ын"].iter().any(|e| male.ends_with(e));
    Some(if ours { same + "ы" } else { a.into() })
}

/// None — автор не указан.
pub fn shelf(authors: &[Author]) -> Option<Shelf> {
    let mut known: Vec<&Author> = Vec::new();
    for author in authors {
        let name = author.name().to_lowercase();
        if ["сборник", "коллектив", "антология", "разные авторы"].iter().any(|w| name.contains(w)) {
            return Some(Shelf { name: MANY.into(), people: Vec::new() });
        }
        let nobody = name.contains("неизвест") || ["автор", "без автора", "нет автора", "аноним", "unknown"].contains(&name.as_str());
        if name.chars().any(char::is_alphabetic) && !nobody && known.iter().all(|k| k.name().to_lowercase() != name) {
            known.push(author);
        }
    }
    let name = match known[..] {
        [] => return None,
        [one] => one.name(),
        [a, b] => match plural(&a.last, &b.last).filter(|_| !a.first.is_empty() && !b.first.is_empty()) {
            Some(last) => format!("{last} {} и {}", a.first, b.first),
            None => format!("{}, {}", a.name(), b.name()),
        },
        _ => MANY.into(),
    };
    Some(Shelf { name: crate::chapters::safe_name(&name, 70), people: known.iter().map(|a| a.name()).collect() })
}

fn words(name: &str) -> Vec<String> {
    let name = name.to_lowercase().replace('ё', "е");
    name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty() && *w != "и").map(str::to_owned).collect()
}

/// Книга уже лежит в папке этого автора или одного из них: «Сергей и Анна Литвиновы», «Акунин» для «Акунин Борис».
pub fn inside(folder: &Path, shelf: &Shelf) -> bool {
    let names: Vec<_> = [&shelf.name].into_iter().chain(&shelf.people).map(|n| words(n)).filter(|n| !n.is_empty()).collect();
    folder.components().filter_map(|c| if let Component::Normal(name) = c { Some(words(&name.to_string_lossy())) } else { None })
        .any(|folder| names.iter().any(|name| name.iter().all(|w| folder.contains(w)) || folder[..] == name[..1]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(names: &[(&str, &str)]) -> Option<String> {
        full(names).map(|s| s.name)
    }

    fn full(names: &[(&str, &str)]) -> Option<Shelf> {
        shelf(&names.iter().map(|(first, last)| Author { first: (*first).into(), last: (*last).into(), ..Default::default() }).collect::<Vec<_>>())
    }

    #[test]
    fn folder_names() {
        for (authors, name) in [
            (&[("Борис", "Акунин")][..], "Акунин Борис"),
            (&[("Анна", "Литвинова"), ("Сергей", "Литвинов")], "Литвиновы Анна и Сергей"),
            (&[("Анна и Сергей", "Литвиновы")], "Литвиновы Анна и Сергей"),
            (&[("Аркадий", "Стругацкий"), ("Борис", "Стругацкий")], "Стругацкие Аркадий и Борис"),
            (&[("Марина", "Дяченко"), ("Сергей", "Дяченко")], "Дяченко Марина и Сергей"),
            (&[("Илья", "Ильф"), ("Евгений", "Петров")], "Ильф Илья, Петров Евгений"),
            (&[("Борис", "Акунин"), ("Борис", "Акунин"), ("", "Неизвестный автор")], "Акунин Борис"),
            (&[("А", "Б"), ("В", "Г"), ("Д", "Е")], "Сборники"),
            (&[("", "Коллектив авторов")], "Сборники"),
            (&[("Дж.", "AC/DC:")], "AC DC Дж"),
        ] {
            assert_eq!(of(authors).as_deref(), Some(name));
        }
        assert_eq!((of(&[]), of(&[("", "Автор неизвестен")]), of(&[("", " - ")])), (None, None, None));
    }

    #[test]
    fn book_is_already_in_the_folder_of_the_author() {
        let pair = &full(&[("Анна", "Литвинова"), ("Сергей", "Литвинов")]).unwrap();
        let akunin = &full(&[("Борис", "Акунин")]).unwrap();
        let three = &full(&[("Гор", "Видал"), ("Артур", "Омре"), ("Джон", "Кейн")]).unwrap();
        assert!(three.name == "Сборники" && inside(Path::new("В/Видал Гор"), three) && !inside(Path::new("В"), three));
        assert!(inside(Path::new("Детективы/Литвиновы Анна и Сергей"), pair) && inside(Path::new("Анна и Сергей Литвиновы/Серия"), pair));
        assert!(inside(Path::new("Акунин"), akunin) && !inside(Path::new("Борис"), akunin));
        assert!(!inside(Path::new("Детективы"), pair) && !inside(Path::new(""), pair));
    }
}
