//! Окошко «Вид»: цвета, размер шрифта и способ рисования окна.
use crate::settings::Settings;
use eframe::egui::{self, Color32};
use serde::{Deserialize, Serialize};

/// Цвета текста книги.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct Colors {
    pub paper: [u8; 3],
    pub ink: [u8; 3],
    /// Фраза, которая звучит.
    pub phrase: [u8; 3],
}

const THEMES: [(&str, Colors); 4] = [
    ("Обычная", Colors { paper: [0x23, 0x23, 0x2d], ink: [0xff, 0xff, 0x7f], phrase: [0x2c, 0x48, 0x76] }),
    ("Тёмная", Colors { paper: [0x1e, 0x1e, 0x1e], ink: [0xd0, 0xd0, 0xd0], phrase: [0x36, 0x4a, 0x63] }),
    ("Светлая", Colors { paper: [0xfd, 0xfd, 0xfb], ink: [0x1c, 0x1c, 0x1c], phrase: [0xc4, 0xdd, 0xff] }),
    ("Сепия", Colors { paper: [0xf4, 0xec, 0xd8], ink: [0x45, 0x37, 0x2a], phrase: [0xe8, 0xcd, 0x98] }),
];

impl Default for Colors {
    fn default() -> Self {
        THEMES[0].1
    }
}

pub fn color(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

impl Colors {
    /// Светлая бумага: кнопки и списки тоже светлые.
    pub fn light(&self) -> bool {
        let [r, g, b] = self.paper.map(u32::from);
        r * 299 + g * 587 + b * 114 > 140_000
    }

    /// Указатель должен быть виден на любой бумаге.
    pub fn caret(&self) -> Color32 {
        if self.light() { Color32::BLACK } else { Color32::WHITE }
    }
}

/// Не закрывает книгу: цвета видны сразу.
pub fn show(ctx: &egui::Context, settings: &mut Settings, open: &mut bool) {
    egui::Window::new("Вид").open(open).collapsible(false).resizable(false).anchor(egui::Align2::RIGHT_TOP, [-24.0, 70.0]).show(ctx, |ui| {
        ui.horizontal(|ui| {
            for (name, colors) in THEMES {
                ui.selectable_value(&mut settings.colors, colors, name);
            }
        });
        ui.add_space(6.0);
        egui::Grid::new("colors").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
            for (name, value) in [("Текст", &mut settings.colors.ink), ("Фон", &mut settings.colors.paper), ("Фраза, которая звучит", &mut settings.colors.phrase)] {
                ui.label(name);
                ui.color_edit_button_srgb(value);
                ui.end_row();
            }
            ui.label("Размер шрифта");
            ui.add(egui::Slider::new(&mut settings.font, 12.0..=48.0).step_by(1.0).fixed_decimals(0));
            ui.end_row();
        });
        ui.separator();
        ui.checkbox(&mut settings.cpu, "Рисовать окно без видеокарты")
            .on_hover_text("Для компьютеров, где окно не открывается или остаётся пустым.\nДействует после перезапуска программы.");
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_readable_in_every_theme() {
        let light = |c: [u8; 3]| {
            let l = |v: u8| { let v = f32::from(v) / 255.0; if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } };
            0.2126 * l(c[0]) + 0.7152 * l(c[1]) + 0.0722 * l(c[2])
        };
        for (name, c) in THEMES {
            for back in [c.paper, c.phrase] {
                let (a, b) = (light(c.ink), light(back));
                let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                assert!(contrast > 5.5, "{name}: {contrast}");
            }
        }
        assert!(!THEMES[0].1.light() && !THEMES[1].1.light() && THEMES[2].1.light() && THEMES[3].1.light());
    }
}
