use super::{
    EventIcons, I18n,
    rich::{Field, Formatted},
    rules::{key, provider},
};
use crate::alert_template::{self, Insertion, Issue, Token, Value};
use crate::football::feed::stage_label;
use eframe::egui::{self, Ui};
use pixel_stream::{Event, Kind, Provider};
use std::ops::Range;

const MAX_LEN: usize = 500;

#[cfg(test)]
mod tests;

fn padding(spans: &mut Vec<(Range<usize>, Field)>, range: Range<usize>) {
    for start in range.clone().step_by(80) {
        spans.push((start..(start + 80).min(range.end), Field::Gap));
    }
}

pub(super) fn format_alert<'a>(template: &'a str, event: &Event) -> Result<Formatted, Issue<'a>> {
    let mut text = String::new();
    let mut spans = Vec::new();
    for token in alert_template::tokens(template) {
        let start = text.len();
        match token? {
            Token::Text(s) => text.push_str(s),
            Token::Gap(0) => (),
            Token::Gap(n) => {
                text.extend(std::iter::repeat_n(' ', usize::from(n)));
                spans.push((start..text.len(), Field::Gap));
            }
            Token::Icon(key) => {
                text.push('*');
                spans.push((start..text.len(), Field::Icon(key)));
            }
            Token::Field(f) => {
                let name = matches!(f.name, "name" | "naam");
                let kind = if name || matches!(f.name, "message" | "bericht") {
                    let source = if name { &event.name } else { &event.message };
                    let plain: String = source
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(300)
                        .collect();
                    text.push_str(&f.render(Value::Text(&plain))?);
                    Some(if name { Field::Name } else { Field::Message })
                } else {
                    let value = match f.name {
                        "service" | "bron" => Value::Text(provider(event.provider)),
                        "kind" | "soort" => Value::Text(key(event.kind)),
                        "currency" | "valuta" => Value::Text(&event.currency),
                        "resub" => Value::Count(event.resub.into()),
                        "amount" | "bedrag"
                            if matches!(event.kind, Kind::Sub | Kind::Gift | Kind::Bits)
                                && event.amount.fract() == 0.
                                && (0.0..u64::MAX as f64).contains(&event.amount) =>
                        {
                            Value::Count(event.amount as u64)
                        }
                        "amount" | "bedrag" => Value::Amount(event.amount),
                        _ => return Err(Issue::Unknown(f.raw)),
                    };
                    text.push_str(&f.render(value)?);
                    None
                };
                let rendered = &text[start..];
                let end = text.len();
                let (left, right) = if f.plain() {
                    (start, end)
                } else {
                    let left = end - rendered.trim_start_matches(' ').len();
                    let right = left.max(start + rendered.trim_end_matches(' ').len());
                    (left, right)
                };
                padding(&mut spans, start..left);
                if let Some(kind) = kind
                    && left < right
                {
                    spans.push((left..right, kind));
                }
                padding(&mut spans, right..end);
            }
        }
        if text.len() > 1200
            && let Some((end, _)) = text.char_indices().nth(300)
        {
            text.truncate(end);
        }
    }
    if let Some((end, _)) = text.char_indices().nth(300) {
        text.truncate(end);
    }
    spans.retain(|(range, _)| range.start < text.len());
    Ok(Formatted { text, spans })
}

fn validate(text: &str, kind: Kind) -> Result<(), Issue<'_>> {
    let sample = pixel_stream::sample(Provider::Tipeee, kind);
    if format_alert(text, &sample)?.text.trim().is_empty() {
        return Err(Issue::Empty);
    }
    Ok(())
}

pub(super) fn editor(
    ui: &mut Ui,
    draft: egui::Id,
    lang: &I18n,
    icons: &EventIcons,
    template: &mut String,
    kind: Kind,
) {
    alert_template::edit(
        ui,
        draft,
        lang,
        template,
        |s| validate(s, kind),
        |ui, text| input(ui, lang, icons, text),
    );
}

fn input(ui: &mut Ui, lang: &I18n, icons: &EventIcons, template: &mut String) {
    let insertion = Insertion::show(ui, template, "", MAX_LEN);
    let room = insertion.room;
    let mut picked = None;
    ui.horizontal_wrapped(|ui| {
        ui.menu_button(lang.t("stream-insert-field"), |ui| {
            for token in [
                "{name}",
                "{message}",
                "{amount}",
                "{amount:.2f}",
                "{amount:,.2f}",
                "{name:.12}",
                "{currency}",
                "{service}",
                "{kind}",
                "{resub}",
            ] {
                if ui
                    .add_enabled(token.len() <= room, egui::Button::new(token))
                    .clicked()
                {
                    picked = Some(token.to_owned());
                    ui.close();
                }
            }
        });
        ui.menu_button(lang.t("stream-insert-icon"), |ui| {
            egui::ScrollArea::vertical()
                .max_height(240.)
                .show(ui, |ui| {
                    for name in EventIcons::icon_names() {
                        let token = format!("{{icon:{name}}}");
                        ui.horizontal(|ui| {
                            let (bits, [r, g, b]) = icons.artwork(name);
                            let (rect, _) =
                                ui.allocate_exact_size(egui::vec2(14., 14.), egui::Sense::hover());
                            for (row, bits) in bits.into_iter().enumerate() {
                                for col in 0..7 {
                                    if bits & (64 >> col) != 0 {
                                        let pos =
                                            rect.min + egui::vec2(col as f32, row as f32) * 2.;
                                        ui.painter().rect_filled(
                                            egui::Rect::from_min_size(pos, egui::vec2(2., 2.)),
                                            0.,
                                            egui::Color32::from_rgb(r, g, b),
                                        );
                                    }
                                }
                            }
                            let button = egui::Button::new(stage_label(lang, name));
                            if ui
                                .add_enabled(token.len() <= room, button)
                                .on_hover_text(&token)
                                .clicked()
                            {
                                picked = Some(token);
                                ui.close();
                            }
                        });
                    }
                });
        })
        .response
        .on_hover_text(lang.t("stream-icon-help"));
        ui.menu_button(lang.t("stream-insert-gap"), |ui| {
            for spaces in [5, 10, 20, 30] {
                let token = format!("{{gap:{spaces}}}");
                if ui
                    .add_enabled(token.len() <= room, egui::Button::new(&token))
                    .clicked()
                {
                    picked = Some(token);
                    ui.close();
                }
            }
        })
        .response
        .on_hover_text(lang.t("stream-gap-help"));
    });
    if let Some(token) = picked {
        insertion.insert(ui, template, &token);
    }
}
