use super::*;
use crate::{football::Page, i18n::Language, test_ui::visible};
use egui::{Context, Pos2, RawInput, Rect};

#[test]
fn players_can_be_opened_in_narrow_and_wide_football_docks() {
    let lang = I18n::new(Language::English);
    for width in [280., 1100.] {
        let ctx = Context::default();
        let mut page = Page::Live;
        let mut draw = |events| {
            ctx.run_ui(
                RawInput {
                    events,
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(width, 120.))),
                    ..Default::default()
                },
                |ui| page.navigation(ui, &lang),
            )
        };
        let frame = draw(vec![]);
        let pos = visible(&frame, "Players").unwrap();
        assert!(visible(&frame, "Match archive").is_some());
        for events in crate::test_ui::primary_click(pos) {
            draw(events);
        }
        assert_eq!(page, Page::Players);
    }
}

#[test]
fn match_day_opens_the_live_player_and_discards_an_old_archive_filter() {
    let mut browser = Browser {
        saved: true,
        search: "previous".into(),
        history: Some(Default::default()),
        ..Default::default()
    };
    let mut data = Match::default();
    data.game.id = "current".into();
    let player = Starter {
        id: "7".into(),
        name: "Lee".into(),
        number: "9".into(),
    };
    data.players = [false, true].map(|away| starter(&player, away)).into();
    data.players[1].stats = vec![["Shots".into(), "8".into()]];
    browser.open_starter(&data.game, &player, true);
    assert!(!browser.saved && browser.history.is_none() && browser.search.is_empty());
    let ctx = Context::default();
    let lang = I18n::new(Language::English);
    let frame = ctx.run_ui(RawInput::default(), |ui| {
        browser.show(ui, &lang, Roster::saved(&data));
    });
    assert!(visible(&frame, "Shots 8").is_some());
    assert!(!browser.reveal);
}

#[test]
fn lineup_only_reports_keep_shirt_numbers_and_sides() {
    let mut lineups = [Lineup::default(), Lineup::default()];
    lineups[1].starters.push(Starter {
        id: "7".into(),
        name: "Mika".into(),
        number: "12".into(),
    });
    let rows = starters(&lineups);
    assert_eq!(rows.len(), 1);
    assert!(rows[0].starter && rows[0].away);
    assert_eq!(player_name(&rows[0]), "#12 Mika");
}

#[test]
fn filters_and_stats_keep_the_right_player_through_refresh() {
    let mut data = Match::default();
    data.game.home_name = "Rotterdam".into();
    data.players = vec![
        Player {
            id: "1".into(),
            name: "Ravi".into(),
            starter: true,
            jersey: "10".into(),
            position: "MF".into(),
            stats: vec![["Shots".into(), "4".into()]],
            ..Default::default()
        },
        Player {
            id: "2".into(),
            name: "Lee".into(),
            away: true,
            ..Default::default()
        },
    ];
    let ctx = Context::default();
    let lang = I18n::new(Language::English);
    let mut browser = Browser::default();
    let draw = |browser: &mut Browser, data: &Match| {
        ctx.run_ui(RawInput::default(), |ui| {
            browser.show(ui, &lang, Roster::saved(data));
        })
    };
    let first = draw(&mut browser, &data);
    assert!(visible(&first, "Lee").is_some());
    for term in ["ROTTERDAM", "10", "Ravi", "MF"] {
        browser.search = term.into();
        let frame = draw(&mut browser, &data);
        assert!(visible(&frame, "Ravi").is_some());
        assert!(visible(&frame, "Lee").is_none());
    }
    browser.selected = Some(data.players[0].clone());
    data.players.swap(0, 1);
    data.players[1].stats[0][1] = "5".into();
    assert!(visible(&draw(&mut browser, &data), "Shots 5").is_some());
    data.game.id = "next".into();
    let next = draw(&mut browser, &data);
    assert!(visible(&next, "Shots 5").is_none());
    assert!(visible(&next, "Lee").is_some());
    assert!(browser.selected.is_none());
}
