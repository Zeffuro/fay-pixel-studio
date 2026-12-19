use chrono::{
    DateTime, Datelike, FixedOffset,
    format::{Fixed, Item, StrftimeItems},
};
use std::fmt::Write;

pub(crate) const LANGUAGES: &[(&str, &str)] = &[
    ("en", "sources-clock-english"),
    ("nl", "sources-clock-dutch"),
    ("de", "sources-clock-german"),
    ("es", "sources-clock-spanish"),
    ("fr", "sources-clock-french"),
    ("it", "sources-clock-italian"),
    ("pl", "sources-clock-polish"),
    ("pt-BR", "sources-clock-portuguese"),
    ("ru", "sources-clock-russian"),
    ("ja", "sources-clock-japanese"),
    ("ko", "sources-clock-korean"),
    ("zh-CN", "sources-clock-simplified-chinese"),
    ("zh-TW", "sources-clock-traditional-chinese"),
];

pub(crate) fn language(code: &str) -> Option<&'static str> {
    let code = if code == "pt" { "pt-BR" } else { code };
    LANGUAGES
        .iter()
        .find_map(|&(id, _)| (code == id).then_some(id))
}

pub(crate) fn selected(settings: &serde_json::Value) -> &'static str {
    settings["language"]
        .as_str()
        .and_then(language)
        .unwrap_or("en")
}

struct Names {
    days: [&'static str; 7],
    short_days: [&'static str; 7],
    months: [&'static str; 12],
    short_months: [&'static str; 12],
}

fn names(language: &str) -> Option<&'static Names> {
    const MONTHS: [&str; 12] = [
        "1月", "2月", "3月", "4月", "5月", "6月", "7月", "8月", "9月", "10月", "11月", "12月",
    ];
    const KOREAN_MONTHS: [&str; 12] = [
        "1월", "2월", "3월", "4월", "5월", "6월", "7월", "8월", "9월", "10월", "11월", "12월",
    ];
    const ZH_CN: Names = Names {
        days: [
            "星期一",
            "星期二",
            "星期三",
            "星期四",
            "星期五",
            "星期六",
            "星期日",
        ],
        short_days: ["周一", "周二", "周三", "周四", "周五", "周六", "周日"],
        months: [
            "一月",
            "二月",
            "三月",
            "四月",
            "五月",
            "六月",
            "七月",
            "八月",
            "九月",
            "十月",
            "十一月",
            "十二月",
        ],
        short_months: MONTHS,
    };
    const ZH_TW: Names = Names {
        short_days: ["週一", "週二", "週三", "週四", "週五", "週六", "週日"],
        ..ZH_CN
    };
    Some(match language {
        "ru" => &Names {
            days: [
                "понедельник",
                "вторник",
                "среда",
                "четверг",
                "пятница",
                "суббота",
                "воскресенье",
            ],
            short_days: ["пн", "вт", "ср", "чт", "пт", "сб", "вс"],
            months: [
                "января",
                "февраля",
                "марта",
                "апреля",
                "мая",
                "июня",
                "июля",
                "августа",
                "сентября",
                "октября",
                "ноября",
                "декабря",
            ],
            short_months: [
                "янв", "фев", "мар", "апр", "май", "июн", "июл", "авг", "сен", "окт", "ноя", "дек",
            ],
        },
        "ja" => &Names {
            days: [
                "月曜日",
                "火曜日",
                "水曜日",
                "木曜日",
                "金曜日",
                "土曜日",
                "日曜日",
            ],
            short_days: ["月", "火", "水", "木", "金", "土", "日"],
            months: MONTHS,
            short_months: MONTHS,
        },
        "ko" => &Names {
            days: [
                "월요일",
                "화요일",
                "수요일",
                "목요일",
                "금요일",
                "토요일",
                "일요일",
            ],
            short_days: ["월", "화", "수", "목", "금", "토", "일"],
            months: KOREAN_MONTHS,
            short_months: KOREAN_MONTHS,
        },
        "zh-CN" => &ZH_CN,
        "zh-TW" => &ZH_TW,
        "nl" => &Names {
            days: [
                "maandag",
                "dinsdag",
                "woensdag",
                "donderdag",
                "vrijdag",
                "zaterdag",
                "zondag",
            ],
            short_days: ["ma", "di", "wo", "do", "vr", "za", "zo"],
            months: [
                "januari",
                "februari",
                "maart",
                "april",
                "mei",
                "juni",
                "juli",
                "augustus",
                "september",
                "oktober",
                "november",
                "december",
            ],
            short_months: [
                "jan", "feb", "mrt", "apr", "mei", "jun", "jul", "aug", "sep", "okt", "nov", "dec",
            ],
        },
        "de" => &Names {
            days: [
                "Montag",
                "Dienstag",
                "Mittwoch",
                "Donnerstag",
                "Freitag",
                "Samstag",
                "Sonntag",
            ],
            short_days: ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"],
            months: [
                "Januar",
                "Februar",
                "März",
                "April",
                "Mai",
                "Juni",
                "Juli",
                "August",
                "September",
                "Oktober",
                "November",
                "Dezember",
            ],
            short_months: [
                "Jan", "Feb", "Mär", "Apr", "Mai", "Jun", "Jul", "Aug", "Sep", "Okt", "Nov", "Dez",
            ],
        },
        "es" => &Names {
            days: [
                "lunes",
                "martes",
                "miércoles",
                "jueves",
                "viernes",
                "sábado",
                "domingo",
            ],
            short_days: ["lun", "mar", "mié", "jue", "vie", "sáb", "dom"],
            months: [
                "enero",
                "febrero",
                "marzo",
                "abril",
                "mayo",
                "junio",
                "julio",
                "agosto",
                "septiembre",
                "octubre",
                "noviembre",
                "diciembre",
            ],
            short_months: [
                "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic",
            ],
        },
        "fr" => &Names {
            days: [
                "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche",
            ],
            short_days: ["lun", "mar", "mer", "jeu", "ven", "sam", "dim"],
            months: [
                "janvier",
                "février",
                "mars",
                "avril",
                "mai",
                "juin",
                "juillet",
                "août",
                "septembre",
                "octobre",
                "novembre",
                "décembre",
            ],
            short_months: [
                "jan", "fév", "mar", "avr", "mai", "juin", "juil", "août", "sep", "oct", "nov",
                "déc",
            ],
        },
        "it" => &Names {
            days: [
                "lunedì",
                "martedì",
                "mercoledì",
                "giovedì",
                "venerdì",
                "sabato",
                "domenica",
            ],
            short_days: ["lun", "mar", "mer", "gio", "ven", "sab", "dom"],
            months: [
                "gennaio",
                "febbraio",
                "marzo",
                "aprile",
                "maggio",
                "giugno",
                "luglio",
                "agosto",
                "settembre",
                "ottobre",
                "novembre",
                "dicembre",
            ],
            short_months: [
                "gen", "feb", "mar", "apr", "mag", "giu", "lug", "ago", "set", "ott", "nov", "dic",
            ],
        },
        "pl" => &Names {
            days: [
                "poniedziałek",
                "wtorek",
                "środa",
                "czwartek",
                "piątek",
                "sobota",
                "niedziela",
            ],
            short_days: ["pon", "wt", "śr", "czw", "pt", "sob", "niedz"],
            months: [
                "styczeń",
                "luty",
                "marzec",
                "kwiecień",
                "maj",
                "czerwiec",
                "lipiec",
                "sierpień",
                "wrzesień",
                "październik",
                "listopad",
                "grudzień",
            ],
            short_months: [
                "sty", "lut", "mar", "kwi", "maj", "cze", "lip", "sie", "wrz", "paź", "lis", "gru",
            ],
        },
        "pt-BR" => &Names {
            days: [
                "segunda-feira",
                "terça-feira",
                "quarta-feira",
                "quinta-feira",
                "sexta-feira",
                "sábado",
                "domingo",
            ],
            short_days: ["seg", "ter", "qua", "qui", "sex", "sáb", "dom"],
            months: [
                "janeiro",
                "fevereiro",
                "março",
                "abril",
                "maio",
                "junho",
                "julho",
                "agosto",
                "setembro",
                "outubro",
                "novembro",
                "dezembro",
            ],
            short_months: [
                "jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez",
            ],
        },
        _ => return None,
    })
}

pub(crate) fn clock_pattern(now: DateTime<FixedOffset>, pattern: &str, language: &str) -> String {
    let names = names(language);
    let day = now.weekday().num_days_from_monday() as usize;
    let month = now.month0() as usize;
    let items = StrftimeItems::new(pattern).map(|item| match (names, item) {
        (Some(n), Item::Fixed(Fixed::LongWeekdayName)) => Item::Literal(n.days[day]),
        (Some(n), Item::Fixed(Fixed::ShortWeekdayName)) => Item::Literal(n.short_days[day]),
        (Some(n), Item::Fixed(Fixed::LongMonthName)) => Item::Literal(n.months[month]),
        (Some(n), Item::Fixed(Fixed::ShortMonthName)) => Item::Literal(n.short_months[month]),
        (_, item) => item,
    });
    let mut output = String::new();
    if write!(output, "{}", now.format_with_items(items)).is_err() {
        return pattern.to_owned();
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn localized_calendar_patterns_have_display_glyphs() {
        let date = DateTime::parse_from_rfc3339("2026-12-19T13:45:00+01:00").unwrap();
        for (locale, expected) in [
            ("ru", "сб суббота дек декабря"),
            ("ja", "土 土曜日 12月 12月"),
            ("ko", "토 토요일 12월 12월"),
            ("zh-CN", "周六 星期六 12月 十二月"),
            ("zh-TW", "週六 星期六 12月 十二月"),
        ] {
            assert_eq!(clock_pattern(date, "%a %A %b %B", locale), expected);
            for ch in expected.chars() {
                assert!(
                    crate::text::fallback_font(ch).has_glyph(ch),
                    "{locale}: {ch}"
                );
            }
        }
    }
}
