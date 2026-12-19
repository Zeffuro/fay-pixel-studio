use crate::{I18n, football::feed::EventIcons};
use eframe::egui::{
    self, Ui,
    text::{CCursor, CCursorRange},
};

mod format;
#[cfg(test)]
mod tests;
pub(crate) use format::Value;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Field<'a> {
    pub name: &'a str,
    pub raw: &'a str,
    spec: &'a str,
    as_string: bool,
}

impl<'a> Field<'a> {
    pub fn plain(self) -> bool {
        self.spec.is_empty() && !self.as_string
    }

    pub fn render(self, value: Value<'_>) -> Result<String, Issue<'a>> {
        value
            .formatted(self.spec, self.as_string)
            .ok_or(Issue::Format(self.raw))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Issue<'a> {
    Braces(&'a str),
    Unknown(&'a str),
    Format(&'a str),
    Icon(&'a str),
    Gap(&'a str),
    Limit,
    Empty,
}

impl<'a> Issue<'a> {
    pub fn raw(self) -> &'a str {
        match self {
            Self::Braces(s) | Self::Unknown(s) | Self::Format(s) | Self::Icon(s) | Self::Gap(s) => {
                s
            }
            Self::Limit | Self::Empty => "",
        }
    }

    fn label(self, lang: &I18n) -> String {
        let key = match self {
            Self::Braces(_) => "alert-braces",
            Self::Unknown(_) => "alert-unknown",
            Self::Format(_) => "alert-format",
            Self::Icon(_) => "alert-icon",
            Self::Gap(_) => "alert-gap",
            Self::Limit => "alert-limit",
            Self::Empty => "alert-empty",
        };
        format!(
            "{}  {}",
            lang.t(key),
            self.raw().chars().take(48).collect::<String>()
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Token<'a> {
    Text(&'a str),
    Field(Field<'a>),
    Icon(&'static str),
    Gap(u8),
}

fn parse(raw: &str) -> Result<Token<'_>, Issue<'_>> {
    let code = &raw[1..raw.len() - 1];
    let (key, spec) = code.split_once(':').unwrap_or((code, ""));
    let (name, as_string) = match key.split_once('!') {
        Some((k, "s")) => (k, true),
        Some(_) => return Err(Issue::Format(raw)),
        None => (key, false),
    };
    match name {
        "gap" | "leeg" => {
            let count = if spec.is_empty() {
                20
            } else {
                spec.parse::<u8>().map_err(|_| Issue::Gap(raw))?
            };
            if count > 80 {
                return Err(Issue::Gap(raw));
            }
            Ok(Token::Gap(count))
        }
        "icoon" | "icon" if code.contains(':') || name == "icoon" => EventIcons::icon_name(spec)
            .map(Token::Icon)
            .ok_or(Issue::Icon(raw)),
        _ => Ok(Token::Field(Field {
            raw,
            name,
            spec,
            as_string,
        })),
    }
}

pub(crate) fn tokens(mut rest: &str) -> impl Iterator<Item = Result<Token<'_>, Issue<'_>>> {
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let offset = rest.find(['{', '}']).unwrap_or(rest.len());
        if offset > 0 {
            let (literal, tail) = rest.split_at(offset);
            rest = tail;
            return Some(Ok(Token::Text(literal)));
        }
        let (brace, tail) = rest.split_at(1);
        if let Some(after) = tail.strip_prefix(brace) {
            rest = after;
            return Some(Ok(Token::Text(brace)));
        }
        if brace == "{"
            && let Some(n) = tail.find(['{', '}'])
            && tail.as_bytes()[n] == b'}'
        {
            let (raw, tail) = rest.split_at(n + 2);
            rest = tail;
            return Some(parse(raw));
        }
        rest = tail;
        Some(Err(Issue::Braces(brace)))
    })
}

#[derive(Clone, Default)]
struct Draft {
    saved: String,
    text: String,
}

pub(crate) fn discard(ui: &Ui, id: egui::Id) {
    ui.data_mut(|d| d.remove::<Draft>(id));
}

pub(crate) fn edit(
    ui: &mut Ui,
    id: egui::Id,
    lang: &I18n,
    saved: &mut String,
    validate: impl Fn(&str) -> Result<(), Issue<'_>>,
    show: impl FnOnce(&mut Ui, &mut String),
) {
    let mut text = ui
        .data_mut(|d| d.remove_temp::<Draft>(id))
        .filter(|draft| draft.saved == *saved)
        .map_or_else(|| saved.clone(), |d| d.text);
    show(ui, &mut text);
    if let Err(issue) = validate(&text) {
        ui.colored_label(ui.visuals().warn_fg_color, issue.label(lang));
        if text != *saved {
            ui.horizontal_wrapped(|ui| {
                ui.weak(lang.t("alert-draft"));
                if !ui.small_button(lang.t("alert-revert")).clicked() {
                    ui.data_mut(|d| {
                        d.insert_temp(
                            id,
                            Draft {
                                saved: saved.clone(),
                                text,
                            },
                        )
                    });
                }
            });
        }
    } else if text != *saved {
        *saved = text;
    }
}

pub(crate) struct Insertion {
    edit: egui::text_edit::TextEditOutput,
    range: std::ops::Range<usize>,
    pub room: usize,
}

impl Insertion {
    pub fn show(ui: &mut Ui, text: &mut String, hint: &str, limit: usize) -> Self {
        let edit = egui::TextEdit::singleline(text)
            .id_salt("alert-template-input")
            .hint_text(hint)
            .desired_width(f32::INFINITY)
            .char_limit(limit)
            .show(ui);
        let len = text.chars().count();
        let range = edit
            .state
            .cursor
            .char_range()
            .map(|r| r.as_sorted_char_range())
            .map(|r| r.start.0.min(len)..r.end.0.min(len))
            .unwrap_or(len..len);
        Self {
            edit,
            room: limit.saturating_sub(len - range.len()),
            range,
        }
    }

    pub fn insert(mut self, ui: &Ui, text: &mut String, token: &str) {
        let width = token.chars().count();
        if width > self.room {
            return;
        }
        let byte = |index| {
            text.char_indices()
                .nth(index)
                .map_or(text.len(), |(i, _)| i)
        };
        text.replace_range(byte(self.range.start)..byte(self.range.end), token);
        let cursor = CCursor::new(self.range.start + width);
        self.edit
            .state
            .cursor
            .set_char_range(Some(CCursorRange::one(cursor)));
        self.edit.state.store(ui.ctx(), self.edit.response.id);
        self.edit.response.request_focus();
    }
}
