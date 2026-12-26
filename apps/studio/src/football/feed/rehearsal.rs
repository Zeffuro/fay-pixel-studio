use super::{
    Interrupt, Options, State,
    commentary::KINDS,
    live::{MatchEvent, Notice},
};
use crate::football::score::{self, Scores};

#[derive(Default)]
pub(in crate::football) struct Rehearsal {
    state: State,
    scores: Scores,
}

impl Rehearsal {
    pub fn new(options: &Options, size: (u32, u32), filter: bool) -> Self {
        let mut options = options.clone();
        options.commentary.presentation.size = Some(size);
        if !filter {
            options.goals = true;
            options.club_only = false;
            options.kickoff = true;
            options.half = true;
            options.end = true;
            options.commentary.enabled.extend(KINDS.map(String::from));
        }
        Self {
            state: State {
                options,
                ..Default::default()
            },
            scores: Default::default(),
        }
    }

    pub fn cues(&mut self, notice: &Notice) -> Vec<Interrupt> {
        if notice.event == MatchEvent::Kickoff {
            self.scores = Scores::default();
        }
        let game = &notice.game;
        let palette = self.state.options.visuals.palette;
        self.scores.set_styled(Some(game), palette);
        self.scores.observe(notice);
        let (mut batch, _) = self.state.batch(notice, None);
        for cue in &mut batch {
            score::freeze(
                &mut cue.scene,
                notice,
                self.scores.events_for(game),
                palette,
            );
        }
        batch
    }
}
