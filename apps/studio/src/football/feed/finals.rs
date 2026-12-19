use super::{
    Fixture, Instant, Interrupt, MatchEvent, State, live, plan::Secondary, visuals::Visual,
};
use pixel_football::archive;

fn verified(game: &Fixture, summary: &live::Summary) -> Option<archive::Match> {
    let matches = |f: &Fixture| {
        f.finished
            && !f.live
            && game.id == f.id
            && game.home_id == f.home_id
            && game.away_id == f.away_id
            && game.home_score == f.home_score
            && game.away_score == f.away_score
            && (game.league == "all" || game.league == f.league)
    };
    if !matches(&summary.game) {
        return None;
    }
    let mut payload = serde_json::from_str(summary.json.as_deref()?).ok()?;
    archive::record_final_clock(&mut payload, game);
    let data = archive::parse(&game.league, &payload).ok()?;
    matches(&data.game).then_some(data)
}

impl State {
    pub(super) fn final_report(
        &self,
        notice: &live::Notice,
        now: Instant,
    ) -> Option<Vec<Interrupt>> {
        let game = &notice.game;
        if !self.options.enabled
            || !self.options.final_report
            || !self.options.end
            || self.muted
            || notice.suppressed
            || notice.event != MatchEvent::Final
            || !game.finished
            || game.live
            || self.secondary(game) != Secondary::Full
            || !self.options.plan.default_end()
            || self.options.visuals.end != Visual::Studio
        {
            return None;
        }
        let data = verified(game, self.summary.fresh(game, now)?)?;
        let report = crate::football::archive::final_report(&data, &self.options);
        (report.len() > 1).then_some(report)
    }
}

#[cfg(test)]
mod tests;
