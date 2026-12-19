use super::*;
use crate::{football::feed::EventIcons, i18n::Language};
use egui::{Context, Event, FullOutput, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape};
use pixel_football::archive::{Event as Play, Kind, Player};

fn fixture() -> Viewer {
    let mut m = Match::default();
    m.game.home = "AZ".into();
    m.game.away = "FEY".into();
    m.players = (1..=34)
        .map(|n| Player {
            id: format!("904320{n:02}"),
            jersey: n.to_string(),
            name: format!("Player {n}"),
            away: n > 17,
            starter: (n - 1) % 17 < 11,
            position: "MF".into(),
            stats: vec![["Shots".into(), n.to_string()]],
            ..Default::default()
        })
        .collect();
    m.events.push(Play {
        kind: Kind::Yellow,
        clock: "45'".into(),
        player_id: m.players[0].id.clone(),
        ..Default::default()
    });
    m.events.push(Play {
        kind: Kind::Substitution,
        away: true,
        clock: "67'".into(),
        player_id: m.players[33].id.clone(),
        second_id: m.players[17].id.clone(),
        ..Default::default()
    });
    Viewer::new(m, &Default::default())
}

fn frame(viewer: &mut Viewer, ctx: &Context, events: Vec<Event>) -> FullOutput {
    let lang = I18n::new(Language::English);
    let bounds = Rect::from_min_size(Pos2::ZERO, egui::vec2(540., 400.));
    ctx.run_ui(
        RawInput {
            events,
            screen_rect: Some(bounds),
            ..Default::default()
        },
        |ui| {
            viewer.rows(ui, &lang, &EventIcons::default());
            assert!(ui.min_rect().width() <= bounds.width() + 1.);
        },
    )
}

fn find(frame: &FullOutput, label: &str) -> Option<Pos2> {
    frame.shapes.iter().find_map(|s| {
        if let Shape::Text(t) = &s.shape
            && t.galley.text().contains(label)
        {
            let at = t.pos + t.galley.size() * 0.5;
            if s.clip_rect.contains(at) {
                return Some(at);
            }
        }
        None
    })
}

fn click(viewer: &mut Viewer, ctx: &Context, pos: Pos2) {
    for pressed in [true, false] {
        frame(
            viewer,
            ctx,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    pressed,
                    button: PointerButton::Primary,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
    }
}

#[test]
fn renumbered_commentary_follows_content_and_clears_an_ambiguous_selection() {
    let mut viewer = fixture();
    viewer.options.mode = Mode::One;
    viewer.options.event = 1;
    viewer.data.events[1].id = "seq:1".into();
    let mut next = viewer.data.clone();
    let mut other = next.events[1].clone();
    other.second_id = "12345".into();
    next.events[1].id = "seq:2".into();
    next.events.insert(1, other);
    viewer.refresh(next, None);
    assert_eq!(viewer.options.event, 2);
    assert!(viewer.options.mode == Mode::One);
    let mut next = viewer.data.clone();
    next.events.push(next.events[2].clone());
    viewer.refresh(next, None);
    assert!(viewer.options.mode == Mode::Board);
}

#[test]
fn refresh_keeps_the_selected_player_or_play_after_reordering_and_drops_deleted_events() {
    let mut viewer = fixture();
    viewer.page = 1;
    viewer.options.mode = Mode::Player;
    viewer.options.player = 33;
    let mut updated = viewer.data.clone();
    updated.players.swap(33, 17);
    updated.events[1].id = "991".into();
    viewer.refresh(updated, Some("{}".to_owned().into()));
    assert_eq!(viewer.options.player, 17);
    assert!(viewer.clips[0].scene.name.contains("Player 34"));
    assert!(viewer.reveal_player);
    viewer.options.mode = Mode::One;
    viewer.options.event = 1;
    let mut next = viewer.data.clone();
    next.events.swap(0, 1);
    next.events[0].clock = "68'".into();
    viewer.refresh(next, None);
    assert!(viewer.json.is_none());
    assert_eq!(viewer.options.event, 0);
    assert!(viewer.options.mode == Mode::One);
    let mut removed = viewer.data.clone();
    removed.events.remove(0);
    viewer.refresh(removed, None);
    assert!(viewer.options.mode == Mode::Board);
    assert_eq!(viewer.clips.len(), 1);
}

#[test]
fn missing_lineups_respect_requested_team_and_roster_mode() {
    use super::facts::missing;
    let mut data = fixture().data;
    data.formations[0] = "4-3-3".into();
    data.players.retain(|p| p.away);
    assert_eq!(missing(&data, None, Roster::Complete), "AZ, FEY");
    assert_eq!(missing(&data, None, Roster::Formations), "FEY");
    assert_eq!(missing(&data, None, Roster::Starters), "AZ");
    assert_eq!(missing(&data, Some(true), Roster::Starters), "");
}

#[test]
fn filtered_double_click_reveals_the_selected_reserve_and_stats() {
    let ctx = Context::default();
    let mut viewer = fixture();
    viewer.search = "#34".into();
    let first = frame(&mut viewer, &ctx, vec![]);
    let at = find(&first, "In #34 Player 34").unwrap();
    assert!(find(&first, "Yellow").is_none());
    click(&mut viewer, &ctx, at);
    assert!(viewer.options.mode == Mode::One);
    assert_eq!(viewer.options.event, 1);
    click(&mut viewer, &ctx, at);
    assert_eq!(viewer.page, 1);
    assert!(viewer.search.is_empty());
    assert!(viewer.options.mode == Mode::Player);
    assert_eq!(viewer.options.player, 33);
    let mut last = frame(&mut viewer, &ctx, vec![]);
    for _ in 0..28 {
        last = frame(&mut viewer, &ctx, vec![]);
    }
    assert!(find(&last, "Shots 34").is_some());
    assert!(find(&last, "#34 Player 34    MF    Substitute").is_some());
    assert!(find(&last, "#1 Player 1    MF").is_none());
}

#[test]
fn keyboard_can_open_either_participant_after_selecting_a_substitution() {
    for (tabs, expected) in [(1, 33), (2, 17)] {
        let ctx = Context::default();
        let mut viewer = fixture();
        let first = frame(&mut viewer, &ctx, vec![]);
        click(&mut viewer, &ctx, find(&first, "In #34").unwrap());
        frame(&mut viewer, &ctx, vec![]);
        let mut press = |key| {
            for pressed in [true, false] {
                frame(
                    &mut viewer,
                    &ctx,
                    vec![Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    }],
                );
            }
        };
        for _ in 0..tabs {
            press(egui::Key::Tab);
        }
        press(egui::Key::Enter);
        assert_eq!(viewer.page, 1);
        assert_eq!(viewer.options.player, expected);
    }
}

#[test]
fn outgoing_player_link_opens_the_other_report() {
    let ctx = Context::default();
    let mut viewer = fixture();
    let first = frame(&mut viewer, &ctx, vec![]);
    let at = find(&first, "Out #18").unwrap();
    click(&mut viewer, &ctx, at);
    let buttons = frame(&mut viewer, &ctx, vec![]);
    let link = buttons
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text() == "#18 Player 18" => {
                Some(t.pos + t.galley.size() * 0.5)
            }
            _ => None,
        })
        .unwrap();
    assert!(link.y > at.y);
    click(&mut viewer, &ctx, link);
    assert_eq!(viewer.page, 1);
    assert_eq!(viewer.options.player, 17);
}
