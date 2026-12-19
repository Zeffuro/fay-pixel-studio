use super::*;
use chrono::Offset;
use std::collections::BTreeSet;

pub(super) fn days(day: NaiveDate, zone: &impl TimeZone) -> Result<[NaiveDate; 2]> {
    let noon = day
        .and_hms_opt(12, 0, 0)
        .and_then(|time| time.and_local_timezone(zone.clone()).earliest())
        .context("Invalid local date")?;
    scoreboard_days(day, noon.offset().fix().local_minus_utc())
}

pub fn scoreboards(
    leagues: &[&str],
    first: NaiveDate,
    last: NaiveDate,
) -> Result<impl ExactSizeIterator<Item = Result<Vec<(Fixture, Value)>>>> {
    queries(leagues, first, last, Local, request)
}

fn queries(
    leagues: &[&str],
    first: NaiveDate,
    last: NaiveDate,
    zone: impl TimeZone,
    mut fetch: impl FnMut(&str, &str) -> Result<Value>,
) -> Result<impl ExactSizeIterator<Item = Result<Vec<(Fixture, Value)>>>> {
    let count = (last - first).num_days() + 1;
    ensure!((1..=93).contains(&count), "Choose up to 93 days");
    ensure!(
        first >= NaiveDate::from_ymd_opt(1, 1, 2).unwrap()
            && last <= NaiveDate::from_ymd_opt(9999, 12, 30).unwrap(),
        "Date out of range"
    );
    let mut dates = BTreeSet::new();
    for day in first.iter_days().take(count as usize) {
        dates.extend(days(day, &zone)?);
    }
    let leagues: BTreeSet<_> = leagues.iter().copied().collect();
    ensure!(
        !leagues.is_empty()
            && leagues
                .iter()
                .all(|l| LEAGUES.iter().any(|(code, _)| code == l)),
        "Unknown competition"
    );
    let mut schedule = Vec::new();
    for date in dates {
        schedule.extend(leagues.iter().map(|&league| (date, league)));
    }
    Ok(schedule.into_iter().map(move |(date, league)| {
        let data = fetch(
            league,
            &format!("scoreboard?dates={}&limit=200", date.format(DATE)),
        )
        .with_context(|| format!("Cannot load {league} on {date}"))?;
        let rows = data["events"].as_array().context("Missing ESPN fixtures")?;
        let games = fixture_rows(rows, first..=last, &zone)?;
        Ok(games
            .into_iter()
            .map(|(mut game, row)| {
                game.league = league.into();
                (game, row.clone())
            })
            .collect())
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;
    use serde_json::json;

    #[test]
    fn one_request_per_competition_and_scoreboard_day() -> Result<()> {
        let start = NaiveDate::from_ymd_opt(2026, 11, 18).unwrap();
        let end = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        let mut leagues: Vec<_> = LEAGUES.iter().map(|l| l.0).collect();
        leagues.push("ned.1");
        for (offset, edge) in [(3600, "20261117"), (-25200, "20261218")] {
            let zone = FixedOffset::east_opt(offset).unwrap();
            let mut seen = BTreeSet::new();
            let search = queries(&leagues, start, end, zone, |league, path| {
                assert!(seen.insert((league.to_string(), path.to_string())));
                Ok(json!({"events": []}))
            })?;
            assert_eq!(search.len(), 31 * LEAGUES.len());
            for page in search {
                assert!(page?.is_empty());
            }
            assert!(seen.contains(&("ned.1".into(), format!("scoreboard?dates={edge}&limit=200"))));
            assert_eq!(seen.len(), 31 * LEAGUES.len());
        }
        Ok(())
    }

    #[test]
    fn completed_results_without_status_names_include_unrelated_teams() -> Result<()> {
        let day = NaiveDate::from_ymd_opt(2025, 4, 4).unwrap();
        let mut row = super::super::tests::row();
        row["competitions"][0]["status"]["type"] = json!({"state": "post", "completed": true});
        let mut other = row.clone();
        other["id"] = "407".into();
        other["competitions"][0]["competitors"][0]["team"]["id"] = "100".into();
        other["competitions"][0]["competitors"][1]["team"]["id"] = "101".into();
        let mut search = queries(&["ned.cup"], day, day, Utc, |_, _| {
            Ok(json!({"events": [row, other, row]}))
        })?;
        let games = search.next().unwrap()?;
        assert_eq!(games.len(), 2);
        for (game, raw) in games {
            assert!(game.finished);
            assert_eq!(game.id, crate::archive::parse("ned.cup", &raw)?.game.id);
        }
        Ok(())
    }

    #[test]
    fn invalid_ranges_and_competitions_are_rejected_before_fetching() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        let next = day.succ_opt().unwrap();
        for (leagues, first, last) in [
            (vec!["ned.1"], next, day),
            (vec!["ned.1"], day, day + chrono::Days::new(93)),
            (vec!["not-listed"], day, day),
            (vec![], day, day),
        ] {
            assert!(queries(&leagues, first, last, Utc, |_, _| unreachable!()).is_err());
        }
    }

    #[test]
    fn partial_results_keep_local_midnight_and_stop_fetching_on_cancel() -> Result<()> {
        let day = NaiveDate::from_ymd_opt(2025, 4, 5).unwrap();
        let zone = FixedOffset::east_opt(7200).unwrap();
        let mut calls = 0;
        let mut search = queries(
            &["ned.1"],
            day,
            day.succ_opt().unwrap().succ_opt().unwrap(),
            zone,
            |_, _| {
                calls += 1;
                if calls == 1 {
                    anyhow::bail!("unavailable");
                }
                let mut outside = super::super::tests::row();
                outside["date"] = json!("2025-04-04T21:59Z");
                Ok(json!({"events": [outside, super::super::tests::row()]}))
            },
        )?;
        assert!(search.next().unwrap().is_err());
        let results = search.next().unwrap()?;
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].0.league, "ned.1");
        assert_eq!(results[0].0.kickoff, "00:30");
        drop(search);
        assert_eq!(calls, 2);
        Ok(())
    }
}
