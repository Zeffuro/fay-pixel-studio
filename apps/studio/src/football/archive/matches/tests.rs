use super::*;
use crate::i18n::Language;
use egui::{Context, Event, FullOutput, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape};

fn fixtures() -> Vec<Row> {
    [
        ("1", "10", "20", "West", "City", "WST 1-0 CTY", "final"),
        ("2", "30", "10", "City", "West", "CTY 2-1 WST", "live"),
        (
            "3",
            "100",
            "20",
            "West United",
            "City",
            "WUN 1-1 CTY",
            "half",
        ),
    ]
    .map(|(id, home, away, a, b, title, phase)| Row {
        id: id.into(),
        clubs: [(home.into(), a.into()), (away.into(), b.into())],
        teams: format!("{a} {b} {home} {away}"),
        title: title.into(),
        phase,
        date: "2026-12-18 17:45".into(),
        league: "ned.1".into(),
    })
    .to_vec()
}

#[test]
fn previous_month_clamps_dates_and_crosses_the_year_boundary() {
    for (end, start) in [
        ("2026-01-15", "2025-12-16"),
        ("2024-03-31", "2024-03-01"),
        ("2026-03-29", "2026-03-01"),
    ] {
        assert_eq!(
            super::super::month_start(end.parse().unwrap()).to_string(),
            start
        );
    }
}

#[test]
fn exact_ids_include_both_sides_and_disambiguate_clubs_with_the_same_name() {
    let mut list = MatchList::default();
    list.replace(fixtures());
    assert_eq!(list.clubs.len(), 4);
    assert!(list.clubs.contains(&("20".into(), "City (#20)".into())));
    assert!(list.clubs.contains(&("30".into(), "City (#30)".into())));
    list.club = "10".into();
    list.refilter();
    assert_eq!(list.hits, [0, 1]);
    list.query = "2026-12 2-1 CITY".into();
    list.refilter();
    assert_eq!(list.hits, [1]);
    assert_eq!(list.position("1"), None);
    assert_eq!(list.position("2"), Some(0));
    list.replace(fixtures()[2..].to_vec());
    assert!(list.club.is_empty());
    assert!(list.hits.is_empty());
}

fn frame(
    ctx: &Context,
    list: &mut MatchList,
    events: Vec<Event>,
    selected: &str,
    ready: bool,
) -> (FullOutput, bool, Option<Task>) {
    let screen = Rect::from_min_size(Pos2::ZERO, egui::vec2(318., 440.));
    let lang = I18n::new(Language::English);
    let mut action = (false, None);
    let output = ctx.run_ui(
        RawInput {
            events,
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ui| {
            action = list.show(ui, &lang, Some(selected), ready);
            assert!(
                ui.min_rect().width() <= screen.width() + 1.,
                "{:?}",
                ui.min_rect()
            );
        },
    );
    (output, action.0, action.1)
}

fn find(frame: &FullOutput, label: &str) -> Option<Pos2> {
    frame.shapes.iter().find_map(|s| {
        if let Shape::Text(t) = &s.shape
            && t.galley.text() == label
        {
            return Some(t.pos + t.galley.size() * 0.5);
        }
        None
    })
}

fn click(ctx: &Context, list: &mut MatchList, pos: Pos2) {
    for pressed in [true, false] {
        frame(
            ctx,
            list,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    pressed,
                    button: PointerButton::Primary,
                    modifiers: Modifiers::NONE,
                },
            ],
            "2",
            true,
        );
    }
}

#[test]
fn narrow_picker_stays_open_while_searching_and_selects_the_right_club() {
    let ctx = Context::default();
    let mut list = MatchList::default();
    list.replace(fixtures());
    let first = frame(&ctx, &mut list, vec![], "2", true);
    assert!(first.1 && first.2.is_none());
    click(&ctx, &mut list, find(&first.0, "All clubs").unwrap());
    for _ in 0..3 {
        frame(&ctx, &mut list, vec![], "2", true);
    }
    let popup = frame(&ctx, &mut list, vec![], "2", true).0;
    click(&ctx, &mut list, find(&popup, "Filter…").unwrap());
    let filtered = frame(&ctx, &mut list, vec![Event::Text("West".into())], "2", true).0;
    assert_eq!(list.club_query, "West");
    assert!(find(&filtered, "City (#30)").is_none());
    click(&ctx, &mut list, find(&filtered, "West").unwrap());
    assert_eq!(list.club, "10");
    assert_eq!(list.hits, [0, 1]);
}

#[test]
fn hidden_match_is_never_actionable_and_selection_waits_for_the_worker() {
    let ctx = Context::default();
    let mut list = MatchList::default();
    list.replace(fixtures());
    list.club = "100".into();
    list.refilter();
    let (_, shown, task) = frame(&ctx, &mut list, vec![], "1", false);
    assert!(!shown && task.is_none());
    let (_, shown, task) = frame(&ctx, &mut list, vec![], "1", true);
    assert!(!shown && matches!(task, Some(Task::Load(id)) if id == "3"));
    let (_, shown, task) = frame(&ctx, &mut list, vec![], "1", true);
    assert!(!shown && task.is_none());
    let (_, shown, task) = frame(&ctx, &mut list, vec![], "3", true);
    assert!(shown && task.is_none());
    list.query = "no results".into();
    list.refilter();
    let (_, shown, task) = frame(&ctx, &mut list, vec![], "3", true);
    assert!(!shown && task.is_none());
}
