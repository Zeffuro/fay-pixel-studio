use super::*;
use crate::{football::archive::history_fixture, i18n::Language, test_ui::visible};
use egui::{Context, Pos2, RawInput, Rect};

#[test]
fn history_resolves_namesakes_and_aliases_without_modifying_reports() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let path = folder.path().join("matches.sqlite3");
    let progress = Progress::default();
    assert!(
        Index::read(&path, &progress, BUDGET)
            .unwrap()
            .players
            .is_empty()
    );
    assert!(!path.exists());
    history_fixture(&path)?;
    let before = std::fs::read(&path)?;
    let index = Index::read(&path, &progress, BUDGET).unwrap();
    assert_eq!(progress.done.load(Ordering::Relaxed), 5);
    assert_eq!(index.failed, 2);
    assert_eq!(index.reports.len(), 2);
    assert_eq!(index.search(" alex ").len(), 2);
    let one = index.search("ÁLEX");
    assert_eq!(one.len(), 1);
    assert_eq!(one, index.search("7"));
    let rows = &index.players[one[0]].rows;
    let appearances: Vec<_> = rows
        .iter()
        .map(|&(m, p)| {
            let report = &index.reports[m];
            let row = &report.players[p];
            (
                report.game.id.as_str(),
                row.away,
                row.starter,
                row.stats[0][1].as_str(),
            )
        })
        .collect();
    assert_eq!(
        appearances,
        [("12", true, true, "3"), ("99", false, false, "1")]
    );
    let (other, alex) = index.latest(index.search("71")[0]);
    assert_eq!(other.game.id, "12");
    assert!(alex.stats.is_empty());
    assert_eq!(alex.id, "71");
    assert_eq!(std::fs::read(&path)?, before);
    Ok(())
}

#[test]
fn history_limits_and_cancellation_never_return_partial_results() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let path = folder.path().join("matches.sqlite3");
    history_fixture(&path)?;
    let progress = Progress::default();
    assert!(matches!(
        Index::read(&path, &progress, 1),
        Err("explorer-limit")
    ));
    progress.cancel.store(true, Ordering::Relaxed);
    assert!(matches!(
        Index::read(&path, &progress, BUDGET),
        Err("archive-stopped")
    ));
    std::fs::write(&path, b"not a database")?;
    assert!(matches!(
        Index::read(&path, &Progress::default(), BUDGET),
        Err("lineup-read-error")
    ));
    Ok(())
}

#[test]
fn history_opens_selected_player_in_saved_lineup_and_returns_to_search() -> anyhow::Result<()> {
    let folder = tempfile::tempdir()?;
    let path = folder.path().join("matches.sqlite3");
    history_fixture(&path)?;
    let index = Index::read(&path, &Progress::default(), BUDGET).unwrap();
    let mut explorer = Explorer {
        query: "Silva".into(),
        results: Some(Results::new(index, "Silva")),
        job: None,
        error: None,
    };
    let lang = I18n::new(Language::English);
    let ctx = Context::default();
    let mut photos = Thumbnails::default();
    let mut draw = |events| {
        ctx.run_ui(
            RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(280., 780.))),
                ..Default::default()
            },
            |ui| explorer.show(ui, &lang, &mut photos),
        )
    };
    let mut frame = draw(vec![]);
    for (button, expected) in [
        ("Show lineup", "Back to player history"),
        ("Back to player history", "Show lineup"),
    ] {
        assert!(visible(&frame, "Shots 3").is_some());
        let pos = visible(&frame, button).unwrap();
        for events in crate::test_ui::primary_click(pos) {
            draw(events);
        }
        frame = draw(vec![]);
        assert!(visible(&frame, expected).is_some());
    }
    assert!(visible(&frame, "Shots 1").is_some());
    assert_eq!(explorer.query, "Silva");
    Ok(())
}
